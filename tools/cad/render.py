"""Preview renders of exported models. Runs inside Blender:

    Blender -b --factory-startup --python tools/cad/render.py -- <out_dir> <model.glb>...

Each model gets `<name>_top.png` (orthographic, as the game camera sees it) and
`<name>_34.png` (three-quarter view). A transport's breached containers (`breach.*`) are
hidden in those, as in the game until they are shot open, and shown in
`<name>_breached_top.png`. Materials are recognised by name (see
`kyper_cad/style.py`): lamps emit light, the rest get a finish.
"""

import math
import pathlib
import re
import sys

import bpy
from mathutils import Vector

# Emission strength per lamp material.
EMISSION = {"lamp.glow": 12.0, "lamp.nav_red": 8.0, "lamp.nav_green": 8.0, "lamp.signal": 8.0, "lamp.lens": 6.0, "lamp.beacon": 10.0, "lamp.hopper": 6.0}
EMISSION.update({f"lamp.chase.{n}": 8.0 for n in range(6)})


def finish_materials():
    for material in bpy.data.materials:
        if not material.use_nodes:
            continue
        bsdf = material.node_tree.nodes.get("Principled BSDF")
        if not bsdf:
            continue
        # Blender numbers a second model's materials: `lamp.glow.001`.
        name = re.sub(r"\.\d{3}$", "", material.name)
        color = bsdf.inputs["Base Color"].default_value
        bsdf.inputs["Metallic"].default_value = 0.0
        bsdf.inputs["Roughness"].default_value = 0.55
        if name in EMISSION:
            bsdf.inputs["Emission Color"].default_value = color
            bsdf.inputs["Emission Strength"].default_value = EMISSION[name]
        elif name == "glass":
            bsdf.inputs["Roughness"].default_value = 0.08
            bsdf.inputs["Specular IOR Level"].default_value = 0.9


def setup_scene():
    scene = bpy.context.scene
    scene.render.engine = "BLENDER_EEVEE"
    scene.render.resolution_x = 960
    scene.render.resolution_y = 720
    world = bpy.data.worlds.new("World")
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs["Color"].default_value = (0.035, 0.037, 0.045, 1.0)
    world.node_tree.nodes["Background"].inputs["Strength"].default_value = 1.0
    scene.world = world
    for name, energy, rotation in (("Key", 4.5, (55, 0, -35)), ("Fill", 0.8, (-40, 0, 140)), ("Rim", 1.5, (110, 0, 180))):
        light = bpy.data.objects.new(name, bpy.data.lights.new(name, "SUN"))
        light.data.energy = energy
        light.data.angle = math.radians(3)
        light.rotation_euler = tuple(math.radians(a) for a in rotation)
        scene.collection.objects.link(light)
    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    scene.collection.objects.link(camera)
    scene.camera = camera
    return scene, camera


def bounds(objects):
    corners = [o.matrix_world @ Vector(c) for o in objects if o.type == "MESH" for c in o.bound_box]
    low = Vector((min(c.x for c in corners), min(c.y for c in corners), min(c.z for c in corners)))
    high = Vector((max(c.x for c in corners), max(c.y for c in corners), max(c.z for c in corners)))
    return low, high


def shoot(scene, camera, path, target, location, ortho=None):
    camera.location = location
    camera.rotation_euler = (target - Vector(location)).to_track_quat("-Z", "Y").to_euler()
    if ortho:
        camera.data.type = "ORTHO"
        camera.data.ortho_scale = ortho
    else:
        camera.data.type = "PERSP"
        camera.data.lens = 60
    scene.render.filepath = str(path)
    bpy.ops.render.render(write_still=True)


def main():
    args = sys.argv[sys.argv.index("--") + 1 :]
    out_dir = pathlib.Path(args[0])
    bpy.ops.wm.read_factory_settings(use_empty=True)
    scene, camera = setup_scene()
    for model in map(pathlib.Path, args[1:]):
        before = set(bpy.data.objects)
        bpy.ops.import_scene.gltf(filepath=str(model))
        imported = [o for o in bpy.data.objects if o not in before]
        finish_materials()
        low, high = bounds(imported)
        center = (low + high) / 2
        size = max(high.x - low.x, high.y - low.y, high.z - low.z)
        # The orthographic scale spans the image width; the ship's length runs up the image.
        aspect = scene.render.resolution_x / scene.render.resolution_y
        ortho = max(high.x - low.x, (high.y - low.y) * aspect) * 1.15
        breaches = [o for o in imported if any(slot.material and slot.material.name.startswith("breach.") for slot in o.material_slots)]
        for o in breaches:
            o.hide_render = True
        shoot(scene, camera, out_dir / f"{model.stem}_top.png", center, center + Vector((0, 0, 10)), ortho=ortho)
        distance = size * 2.2
        shoot(scene, camera, out_dir / f"{model.stem}_34.png", center, center + Vector((distance * 0.62, -distance * 0.72, distance * 0.6)))
        if breaches:
            for o in breaches:
                o.hide_render = False
            shoot(scene, camera, out_dir / f"{model.stem}_breached_top.png", center, center + Vector((0, 0, 10)), ortho=ortho)
        for o in imported:
            bpy.data.objects.remove(o, do_unlink=True)


main()
