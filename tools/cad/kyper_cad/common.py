"""Helpers shared by hulls and parts.

Conventions (millimetres; exported as metres):

- Ship space: +Y forward, +Z up, z = 0 is the plane the ship flies in.
- A part is built standing on its mount at the origin and grows along +Z. Its `mount`
  joint is the identity at the origin.
- A hull socket is a joint whose +Z points out of the hull. Its +X runs along the hull
  (forward on top and sides; ship-right on the rear), so a part's +X lies along the hull.
"""

from build123d import (
    Align,
    Axis,
    Box,
    Compound,
    Cylinder,
    Location,
    Plane,
    Polygon,
    Pos,
    RigidJoint,
    Rot,
    Sphere,
    Vector,
    chamfer,
    extrude,
    fillet,
)

from . import style

MIN_Z = (Align.CENTER, Align.CENTER, Align.MIN)


def paint(shape, material, label):
    shape.color = material.color
    shape.label = label
    return shape


def assemble(label, pieces, sockets=None):
    """A part: coloured pieces plus a `mount` joint at the origin and optional sockets."""
    part = Compound(children=pieces, label=label)
    RigidJoint("mount", part, Location())
    for name, location in (sockets or {}).items():
        RigidJoint(name, part, location)
    return part


def socket(origin, outward, along):
    """A socket location at `origin` with +Z `outward` and +X `along` the hull."""
    return Location(Plane(origin=origin, x_dir=along, z_dir=outward))


def side_profile(points_yz, half_width, x=0.0):
    """Extrude a side profile (y, z points) symmetrically across x."""
    face = Plane.YZ * Polygon(*points_yz, align=None)
    return Pos(x, 0, 0) * extrude(face, amount=half_width, both=True)


def plan_profile(points_xy, z0, z1):
    """Extrude a plan outline (x, y points) from z0 to z1."""
    return Pos(0, 0, z0) * extrude(Polygon(*points_xy, align=None), amount=z1 - z0)


def rounded_box(length, width, height, radius, top_chamfer=0.0):
    """A box on the XY plane with rounded vertical edges and an optional top chamfer."""
    box = Box(length, width, height, align=MIN_Z)
    box = fillet(box.edges().filter_by(Axis.Z), radius)
    if top_chamfer:
        box = chamfer(box.faces().sort_by(Axis.Z)[-1].edges(), top_chamfer)
    return box


def bolt_circle(radius, count, head_radius, head_height, z):
    return [Pos(0, 0, z) * Rot(0, 0, i * 360 / count) * Pos(radius, 0, 0) * Cylinder(head_radius, head_height, align=MIN_Z) for i in range(count)]


def bolts_at(points, head_radius, head_height, z):
    return [Pos(x, y, z) * Cylinder(head_radius, head_height, align=MIN_Z) for x, y in points]


def along_x(shape):
    """Turn a shape built along +Z to lie along +X."""
    return Rot(0, 90, 0) * shape


def along_y(shape):
    """Turn a shape built along +Z to lie along +Y."""
    return Rot(-90, 0, 0) * shape


def rod(start, end, radius):
    """A cylinder from `start` to `end`: struts, pipes, bracing."""
    start, end = Vector(start), Vector(end)
    direction = end - start
    return Location(Plane(origin=start, z_dir=direction)) * Cylinder(radius, direction.length, align=MIN_Z)


def pipe_run(points, radius):
    """A pipe through `points`, with a ball joint at each bend."""
    pieces = [rod(a, b, radius) for a, b in zip(points, points[1:])]
    pieces += [Pos(*point) * Sphere(radius * 1.25) for point in points[1:-1]]
    return pieces


def place(part, origin, outward, along):
    """Move an assembled part so its mount sits at `origin`, growing along `outward`."""
    part.location = socket(origin, outward, along)
    return part


def face_frame(origin, normal, along):
    """Location for building something flat on a face: +Z out of the face."""
    return Location(Plane(origin=origin, x_dir=along, z_dir=normal))


def ring(outer, inner, height, z=0.0):
    """A flat annulus on the XY plane: target markings, bands, rims."""
    return Pos(0, 0, z) * (Cylinder(outer, height, align=MIN_Z) - Cylinder(inner, height, align=MIN_Z))


def truss(y0, y1, half_width, z_bottom, z_top, chord, bays):
    """An open box truss along Y: four chords, cross frames and zigzag diagonals."""
    pieces = []
    corners = [(-half_width, z_bottom), (half_width, z_bottom), (half_width, z_top), (-half_width, z_top)]
    for x, z in corners:
        pieces.append(rod((x, y0, z), (x, y1, z), chord))
    step = (y1 - y0) / bays
    for i in range(bays + 1):
        y = y0 + i * step
        for (ax, az), (bx, bz) in zip(corners, corners[1:] + corners[:1]):
            pieces.append(rod((ax, y, az), (bx, y, bz), chord * 0.7))
        if i < bays:
            flip = 1 if i % 2 == 0 else -1
            for z in (z_bottom, z_top):
                pieces.append(rod((-half_width * flip, y, z), (half_width * flip, y + step, z), chord * 0.6))
            for x in (-half_width, half_width):
                pieces.append(rod((x, y, z_bottom if flip > 0 else z_top), (x, y + step, z_top if flip > 0 else z_bottom), chord * 0.6))
    return pieces


def beacon(position, material, radius=80):
    """A navigation light: a glowing dome on a dark base, round from above."""
    x, y, z = position
    base = Pos(x, y, z) * Cylinder(radius * 1.4, radius * 0.4, align=MIN_Z)
    dome = Pos(x, y, z + radius * 0.4) * (Sphere(radius) & Box(radius * 2, radius * 2, radius, align=MIN_Z))
    return [paint(base, style.DARK, "beacon_base"), paint(dome, material, "beacon")]
