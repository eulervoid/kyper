"""The sentry: a gun turret welded onto an asteroid (PLAN §9).

Its collider is a 1.2 × 1.0 m rectangle (`SentryConfig::half_size`) with +Y pointing away
from the rock. The base is fixed: an armoured block clamped to the rock with hazard
stripes and a red warning beacon. The head is its own model: it turns on the sentry's
centre, mounted at `HEAD_SEAT`, aiming along +Y, and carries the gun and the
searchlight.
"""

from build123d import Axis, Box, Compound, Cylinder, Polygon, Pos, Rot, chamfer, extrude

from . import style
from .common import MIN_Z, beacon, paint, rod, rounded_box

BASE_BOTTOM, BASE_TOP = -300, 150
# Height of the head's mount above the plane (the client's `SENTRY_HEAD_Z`).
HEAD_SEAT = 170


def _prism(points, z0, z1):
    return Pos(0, 0, z0) * extrude(Polygon(*points, align=None), z1 - z0, dir=(0, 0, 1))


def base():
    pieces = []
    # Wide at the rock (-Y), narrowing outward.
    outline = [(-580, -480), (580, -480), (520, 200), (330, 470), (-330, 470), (-520, 200)]
    block = _prism(outline, BASE_BOTTOM, BASE_TOP)
    block = chamfer(block.faces().sort_by(Axis.Z)[-1].edges(), 50)
    pieces.append(paint(block, style.PANEL, "base"))
    # Clamps biting into the rock.
    for x in (-430, -150, 150, 430):
        clamp = Pos(x, -460, BASE_BOTTOM) * Box(110, 80, 330, align=MIN_Z)
        pieces.append(paint(chamfer(clamp.edges().filter_by(Axis.Z), 15), style.DARK, "clamp"))
        pieces.append(paint(Pos(x, -380, BASE_TOP - 20) * Cylinder(30, 30, align=MIN_Z), style.DARK, "bolt"))
    # Hazard stripes across the rock side of the top.
    for i in range(-4, 5):
        stripe = Pos(i * 110, -300, BASE_TOP - 4) * Rot(0, 0, 35) * Box(45, 200, 10, align=MIN_Z)
        pieces.append(paint(stripe, style.PEACH if i % 2 else style.DARK, "hazard"))
    # Ammunition feed and armour plates at the sides.
    for side in (-1, 1):
        plate = Pos(side * 430, 80, BASE_TOP - 10) * Rot(0, 0, side * -18) * Box(120, 380, 20, align=MIN_Z)
        pieces.append(paint(plate, style.HULL, "armour"))
    pieces.append(paint(rod((380, -200, BASE_TOP + 20), (150, -60, BASE_TOP + 30), 35), style.PEACH, "feed"))
    # Head ring.
    pieces.append(paint(Pos(0, 0, BASE_TOP) * Cylinder(280, HEAD_SEAT - BASE_TOP, align=MIN_Z), style.DARK, "head_ring"))
    # Warning beacon, blinking red while it works.
    pieces += beacon((-420, -240, BASE_TOP), style.NAV_RED, 65)
    return Compound(children=pieces, label="sentry_base")


def head():
    """Turns on the sentry's centre; its origin is the mount, the gun along +Y."""
    pieces = []
    housing = Pos(0, -40, 0) * rounded_box(520, 440, 230, 90, top_chamfer=45)
    pieces.append(paint(housing, style.HULL, "head"))
    pieces.append(paint(Pos(0, -170, 230) * Box(300, 60, 8, align=MIN_Z), style.PEACH, "head_stripe"))
    # Gun on the right: a heavy shroud and a long barrel.
    gun_x, gun_z = 140, 120
    pieces.append(paint(rod((gun_x, 120, gun_z), (gun_x, 520, gun_z), 70), style.PANEL, "gun_shroud"))
    pieces.append(paint(rod((gun_x, 120, gun_z), (gun_x, 980, gun_z), 40), style.DARK, "barrel"))
    pieces.append(paint(Pos(gun_x, 950, gun_z) * Box(110, 80, 100), style.DARK, "muzzle_brake"))
    for y in (300, 440):
        pieces.append(paint(rod((gun_x, y, gun_z), (gun_x, y + 40, gun_z), 78), style.DARK, "shroud_ring"))
    # Searchlight drum on the left, its lens facing +Y.
    light_x, light_z = -150, 120
    pieces.append(paint(rod((light_x, 60, light_z), (light_x, 300, light_z), 150), style.PANEL, "searchlight"))
    pieces.append(paint(rod((light_x, 300, light_z), (light_x, 315, light_z), 162), style.DARK, "searchlight_rim"))
    pieces.append(paint(rod((light_x, 300, light_z), (light_x, 318, light_z), 125), style.LENS, "searchlight_lens"))
    # Sensor block on top.
    pieces.append(paint(Pos(0, -40, 230) * rounded_box(140, 120, 70, 20), style.DARK, "sensor"))
    return Compound(children=pieces, label="sentry_head")
