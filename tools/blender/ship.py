"""Builds the player ship model and exports it as glTF.

Run headless:

    /Applications/Blender.app/Contents/MacOS/Blender -b --factory-startup \
        --python tools/blender/ship.py -- \
        --glb crates/kyper_client/assets/ships/ship.glb [--renders /some/dir] [--blend ship.blend]

Conventions (as for asteroid models): Z up, forward +Y, metres, z = 0 is the plane the
ship flies in. The export has two nodes:

- `Hull`: everything fixed to the body, origin at the body's centre.
- `Turret`: the optional gun mount, origin at its pivot, aiming along +Y. Ships start
  without it; the hull has a bare hardpoint plate where it sits.

Material names (`Hull`, `Panel`, `Accent`, `Glass`, `Engine`) are stable, so the client
can recolour `Accent` per team.
"""

import argparse
import math
import sys

import bmesh
import bpy
from mathutils import Vector

# Bevel on every block: small chamfers catch the light and read as machined edges.
BEVEL_WIDTH = 0.012

# Where the turret turns; the hardpoint plate sits right below it.
TURRET_PIVOT = Vector((0.0, -0.12, 0.17))


def parse_args():
    argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else []
    parser = argparse.ArgumentParser()
    parser.add_argument("--glb", required=True)
    parser.add_argument("--renders", help="Directory for preview renders")
    parser.add_argument("--blend", help="Also save the scene as a .blend file, to inspect in Blender")
    return parser.parse_args(argv)


def reset_scene():
    bpy.ops.wm.read_factory_settings(use_empty=True)


def material(name, color, emission=None, metallic=0.6, roughness=0.45):
    mat = bpy.data.materials.new(name)
    mat.use_nodes = True
    bsdf = mat.node_tree.nodes["Principled BSDF"]
    bsdf.inputs["Base Color"].default_value = (*color, 1.0)
    bsdf.inputs["Metallic"].default_value = metallic
    bsdf.inputs["Roughness"].default_value = roughness
    if emission:
        bsdf.inputs["Emission Color"].default_value = (*emission[0], 1.0)
        bsdf.inputs["Emission Strength"].default_value = emission[1]
    return mat


def block(name, mat, y0, y1, z0, rear, front=None, x=0.0):
    """A hexahedron between y0 (rear) and y1 (front), from z0 up.

    `rear` and `front` are (half_width, top_z) at each end, so blocks can taper and
    slope towards the nose. Centred on `x`.
    """
    front = front or rear
    mesh = bpy.data.meshes.new(name)
    bm = bmesh.new()
    verts = []
    for y, (half, top) in ((y0, rear), (y1, front)):
        for vx, vz in ((-half, z0), (half, z0), (half, top), (-half, top)):
            verts.append(bm.verts.new((x + vx, y, vz)))
    r, f = verts[:4], verts[4:]
    for face in (
        (r[0], r[3], r[2], r[1]),  # rear
        (f[0], f[1], f[2], f[3]),  # front
        (r[0], r[1], f[1], f[0]),  # bottom
        (r[3], f[3], f[2], r[2]),  # top
        (r[0], f[0], f[3], r[3]),  # left
        (r[1], r[2], f[2], f[1]),  # right
    ):
        bm.faces.new(face)
    bm.normal_update()
    bm.to_mesh(mesh)
    bm.free()
    obj = bpy.data.objects.new(name, mesh)
    obj.data.materials.append(mat)
    bpy.context.collection.objects.link(obj)
    return obj


def plate(name, mat, outline, z0, z1):
    """A flat plate: a convex outline in the XY plane (counter-clockwise), from z0 to z1."""
    mesh = bpy.data.meshes.new(name)
    bm = bmesh.new()
    bottom = [bm.verts.new((x, y, z0)) for x, y in outline]
    top = [bm.verts.new((x, y, z1)) for x, y in outline]
    bm.faces.new(list(reversed(bottom)))
    bm.faces.new(top)
    count = len(outline)
    for i in range(count):
        j = (i + 1) % count
        bm.faces.new((bottom[i], bottom[j], top[j], top[i]))
    bm.normal_update()
    bm.to_mesh(mesh)
    bm.free()
    obj = bpy.data.objects.new(name, mesh)
    obj.data.materials.append(mat)
    bpy.context.collection.objects.link(obj)
    return obj


def mirrored_plate(name, mat, outline, z0, z1):
    """A plate given for the right side, and its mirror image on the left."""
    left = [(-x, y) for x, y in reversed(outline)]
    return [plate(f"{name}.L", mat, left, z0, z1), plate(f"{name}.R", mat, outline, z0, z1)]


def mirrored(name, mat, y0, y1, z0, rear, front=None, x=0.0):
    """The same block on both sides of the centre line."""
    return [block(f"{name}.L", mat, y0, y1, z0, rear, front, -x), block(f"{name}.R", mat, y0, y1, z0, rear, front, x)]


def join(name, parts, origin):
    """Join parts into one object with its origin at `origin`, then bevel it."""
    bpy.ops.object.select_all(action="DESELECT")
    for part in parts:
        part.select_set(True)
    bpy.context.view_layer.objects.active = parts[0]
    bpy.ops.object.join()
    obj = bpy.context.active_object
    obj.name = name
    obj.data.name = name
    bpy.context.scene.cursor.location = origin
    bpy.ops.object.origin_set(type="ORIGIN_CURSOR")
    bevel = obj.modifiers.new("Bevel", "BEVEL")
    bevel.width = BEVEL_WIDTH
    bevel.segments = 1
    bevel.limit_method = "ANGLE"
    bevel.angle_limit = math.radians(30)
    bevel.harden_normals = True
    return obj


def build_hull(m):
    parts = []
    # Spine: the long central body, tapering and sloping down to a flat nose.
    parts.append(block("Spine", m["Hull"], -0.64, 0.82, -0.12, rear=(0.22, 0.14), front=(0.13, 0.03)))
    # Belly keel, a darker slab underneath for some depth in silhouette.
    parts.append(block("Keel", m["Panel"], -0.5, 0.55, -0.16, rear=(0.16, -0.11), front=(0.09, -0.11)))
    # Cockpit and sensor block on the spine, glazed at the front.
    parts.append(block("Cockpit", m["Panel"], 0.12, 0.5, 0.08, rear=(0.12, 0.2), front=(0.1, 0.12)))
    parts.append(block("Canopy", m["Glass"], 0.36, 0.53, 0.07, rear=(0.085, 0.16), front=(0.075, 0.1)))
    # Hardpoint plate where the turret mounts; bare until the ship gets a gun.
    parts.append(block("Hardpoint", m["Panel"], TURRET_PIVOT.y - 0.13, TURRET_PIVOT.y + 0.13, 0.12, rear=(0.13, TURRET_PIVOT.z - 0.01)))
    parts.extend(mirrored("HardpointBolt", m["Accent"], TURRET_PIVOT.y - 0.1, TURRET_PIVOT.y - 0.06, 0.15, rear=(0.02, TURRET_PIVOT.z + 0.005), x=0.09))
    parts.extend(mirrored("HardpointBolt.Front", m["Accent"], TURRET_PIVOT.y + 0.06, TURRET_PIVOT.y + 0.1, 0.15, rear=(0.02, TURRET_PIVOT.z + 0.005), x=0.09))

    # Engine pods on both flanks, sloped at the front.
    parts.extend(mirrored("Pod", m["Hull"], -0.82, 0.08, -0.1, rear=(0.14, 0.11), front=(0.1, 0.0), x=0.47))
    # Accent stripes along the pods' tops.
    parts.extend(mirrored("PodStripe", m["Accent"], -0.55, -0.12, 0.1, rear=(0.025, 0.118), front=(0.025, 0.085), x=0.5))
    # Vents: a row of small dark slabs on each pod.
    for i in range(3):
        y = -0.7 + i * 0.07
        parts.extend(mirrored(f"Vent{i}", m["Panel"], y, y + 0.045, 0.09, rear=(0.06, 0.12), x=0.44))
    # Swept wings joining the pods to the spine: they give the top-down silhouette its
    # arrowhead, so the heading reads at a glance.
    parts.extend(mirrored_plate("Wing", m["Hull"], [(0.18, -0.6), (0.4, -0.66), (0.4, 0.0), (0.18, 0.42)], -0.035, 0.03))
    parts.extend(mirrored_plate("WingPanel", m["Panel"], [(0.21, -0.5), (0.37, -0.54), (0.37, -0.08), (0.21, 0.2)], 0.03, 0.045))

    # Square nozzles behind the pods and the spine, each with a glowing core.
    for name, x, half in (("Nozzle.L", -0.47, 0.11), ("Nozzle.R", 0.47, 0.11), ("Nozzle.C", 0.0, 0.14)):
        y0 = -0.9 if x else -0.72
        parts.append(block(name, m["Panel"], y0, y0 + 0.1, -0.08, rear=(half, 0.08), front=(half * 0.85, 0.07), x=x))
        parts.append(block(name + ".Glow", m["Engine"], y0 - 0.005, y0 + 0.02, -0.05, rear=(half * 0.7, 0.05), x=x))

    # Thruster blocks for strafing and turning, at the front and rear of each pod.
    parts.extend(mirrored("Rcs.Front", m["Panel"], -0.08, 0.02, -0.04, rear=(0.035, 0.05), x=0.585))
    parts.extend(mirrored("Rcs.Rear", m["Panel"], -0.72, -0.6, -0.04, rear=(0.035, 0.06), x=0.64))
    # Retro thrusters either side of the nose.
    parts.extend(mirrored("Retro", m["Panel"], 0.74, 0.84, -0.06, rear=(0.04, 0.02), x=0.1))
    # A dorsal fin and a sensor box at the spine's tail.
    parts.append(block("Fin", m["Panel"], -0.62, -0.38, 0.1, rear=(0.012, 0.27), front=(0.012, 0.15), x=0.12))
    parts.append(block("Sensor", m["Panel"], -0.62, -0.42, 0.1, rear=(0.05, 0.19), x=-0.1))

    return join("Hull", parts, Vector((0.0, 0.0, 0.0)))


def build_turret(m):
    parts = []
    z = TURRET_PIVOT.z
    # Turning ring: a square plate rotated 45° reads as a separate, movable part.
    ring = block("Ring", m["Panel"], -0.11, 0.11, z, rear=(0.11, z + 0.03))
    ring.rotation_euler.z = math.radians(45)
    parts.append(ring)
    # Housing, with the barrels sticking out in front.
    parts.append(block("Housing", m["Hull"], -0.1, 0.12, z + 0.02, rear=(0.09, z + 0.11), front=(0.07, z + 0.08)))
    parts.extend(mirrored("Barrel", m["Panel"], 0.08, 0.5, z + 0.04, rear=(0.018, z + 0.075), x=0.035))
    parts.extend(mirrored("Muzzle", m["Accent"], 0.46, 0.52, z + 0.035, rear=(0.024, z + 0.08), x=0.035))
    parts.append(block("TurretStripe", m["Accent"], -0.08, 0.0, z + 0.105, rear=(0.04, z + 0.115)))
    for part in parts:
        part.location = (TURRET_PIVOT.x, TURRET_PIVOT.y, 0.0)
    bpy.context.view_layer.update()
    for part in parts:
        bpy.context.view_layer.objects.active = part
        part.select_set(True)
    bpy.ops.object.select_all(action="DESELECT")
    for part in parts:
        part.select_set(True)
    bpy.context.view_layer.objects.active = parts[0]
    bpy.ops.object.transform_apply(location=True, rotation=True, scale=True)
    return join("Turret", parts, TURRET_PIVOT)


def export(path):
    bpy.ops.object.select_all(action="DESELECT")
    bpy.ops.export_scene.gltf(filepath=path, export_format="GLB", export_apply=True, use_selection=False, export_cameras=False, export_lights=False)


def render_previews(directory, turret):
    scene = bpy.context.scene
    scene.render.engine = "BLENDER_EEVEE"
    scene.render.resolution_x = 960
    scene.render.resolution_y = 720
    scene.render.film_transparent = False
    world = bpy.data.worlds.new("World")
    world.use_nodes = True
    world.node_tree.nodes["Background"].inputs["Color"].default_value = (0.02, 0.022, 0.03, 1.0)
    scene.world = world
    # Low star, like the game's 20° elevation, plus a soft fill.
    sun = bpy.data.objects.new("Sun", bpy.data.lights.new("Sun", "SUN"))
    sun.data.energy = 4.0
    sun.rotation_euler = (math.radians(70), 0.0, math.radians(-40))
    fill = bpy.data.objects.new("Fill", bpy.data.lights.new("Fill", "SUN"))
    fill.data.energy = 0.6
    fill.rotation_euler = (math.radians(-30), 0.0, math.radians(150))
    for light in (sun, fill):
        scene.collection.objects.link(light)

    camera = bpy.data.objects.new("Camera", bpy.data.cameras.new("Camera"))
    scene.collection.objects.link(camera)
    scene.camera = camera

    def shoot(name, location, ortho=None):
        camera.location = location
        direction = Vector((0.0, -0.05, 0.0)) - Vector(location)
        camera.rotation_euler = direction.to_track_quat("-Z", "Y").to_euler()
        if ortho:
            camera.data.type = "ORTHO"
            camera.data.ortho_scale = ortho
        else:
            camera.data.type = "PERSP"
            camera.data.lens = 50
        scene.render.filepath = f"{directory}/{name}.png"
        bpy.ops.render.render(write_still=True)

    for with_turret in (True, False):
        turret.hide_render = not with_turret
        suffix = "turret" if with_turret else "bare"
        shoot(f"top_{suffix}", (0.0, -0.05, 6.0), ortho=2.6)
        shoot(f"three_quarter_{suffix}", (2.4, -2.6, 2.2))
    shoot("side_bare", (3.5, 0.0, 0.4))


def main():
    args = parse_args()
    reset_scene()
    m = {
        "Hull": material("Hull", (0.55, 0.57, 0.6)),
        "Panel": material("Panel", (0.12, 0.13, 0.15), metallic=0.4, roughness=0.6),
        "Accent": material("Accent", (0.95, 0.45, 0.08), metallic=0.2, roughness=0.5),
        "Glass": material("Glass", (0.02, 0.05, 0.08), emission=((0.2, 0.7, 1.0), 1.5), metallic=0.0, roughness=0.1),
        "Engine": material("Engine", (1.0, 1.0, 1.0), emission=((0.6, 0.85, 1.0), 8.0), metallic=0.0),
    }
    build_hull(m)
    turret = build_turret(m)
    export(args.glb)
    if args.blend:
        bpy.ops.wm.save_as_mainfile(filepath=args.blend)
    if args.renders:
        render_previews(args.renders, turret)


main()
