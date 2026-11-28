"""Preview renders of exported models. Runs inside Blender:

    Blender -b --factory-startup --python tools/cad/render.py -- <out_dir> <model.glb>...

Each model gets `<name>_top.png` (orthographic, as the game camera sees it) and
`<name>_34.png` (three-quarter view). Materials are recognised by colour (see
`kyper_cad/style.py`): glow and lens colours emit light, the rest get a finish.
"""

import math
import pathlib
import sys

import bpy
from mathutils import Vector

GLOW = (0xC8, 0xEC, 0xFF)
LENS = (0xFF, 0xF1, 0xD0)
GLASS = (0x1C, 0x34, 0x42)
NAV_RED = (0xFF, 0x4A, 0x3D)
NAV_GREEN = (0x4D, 0xFF, 0x88)


def srgb_to_linear(channel):
    c = channel / 255
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def matches(color, srgb):
    return all(abs(color[i] - srgb_to_linear(srgb[i])) < 0.02 for i in range(3))


def finish_materials():
    for material in bpy.data.materials:
        if not material.use_nodes:
            continue
        bsdf = material.node_tree.nodes.get("Principled BSDF")
        if not bsdf:
            continue
        color = bsdf.inputs["Base Color"].default_value
        bsdf.inputs["Metallic"].default_value = 0.0
        bsdf.inputs["Roughness"].default_value = 0.55
        if matches(color, GLOW):
            bsdf.inputs["Emission Color"].default_value = color
            bsdf.inputs["Emission Strength"].default_value = 12.0
        elif matches(color, NAV_RED) or matches(color, NAV_GREEN):
            bsdf.inputs["Emission Color"].default_value = color
            bsdf.inputs["Emission Strength"].default_value = 8.0
        elif matches(color, LENS):
            bsdf.inputs["Emission Color"].default_value = color
            bsdf.inputs["Emission Strength"].default_value = 6.0
        elif matches(color, GLASS):
            bsdf.inputs["Roughness"].default_value = 0.08
            bsdf.inputs["Specular IOR Level"].default_value = 0.9


def setup_scene():
    scene = bpy.context.scene
    scene.render.engine = "BLENDER_EEVEE"
    scene.render.resolution_x = 1280
    scene.render.resolution_y = 960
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
        shoot(scene, camera, out_dir / f"{model.stem}_top.png", center, center + Vector((0, 0, 10)), ortho=ortho)
        distance = size * 2.2
        shoot(scene, camera, out_dir / f"{model.stem}_34.png", center, center + Vector((distance * 0.62, -distance * 0.72, distance * 0.6)))
        for o in imported:
            bpy.data.objects.remove(o, do_unlink=True)


main()
