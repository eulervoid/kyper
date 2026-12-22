"""The sentry: a gun turret welded onto an asteroid (PLAN §9).

Its collider is a 1.2 × 1.0 m rectangle (`SentryConfig::half_size`) with +Y pointing away
from the rock. The base is fixed: an armoured block clamped to the rock with hazard
stripes and a red warning beacon. The head is its own model: it turns on the sentry's
centre, mounted at `HEAD_SEAT`, aiming along +Y, and carries the gun and the
searchlight.
"""

from build123d import Axis, Box, Compound, Cylinder, Polygon, Pos, Rot, chamfer, extrude

from . import style
from .common import MIN_Z, beacon, block, bolts, cylinder_x, cylinder_y, disc, grille, hazard_strip, mirrored, paint, pipes, ring, rod, rounded_box, slab, ticks

BASE_BOTTOM, BASE_TOP = -300, 150
# Height of the head's mount above the plane (the client's `SENTRY_HEAD_Z`).
HEAD_SEAT = 170


def _prism(points, z0, z1):
    return Pos(0, 0, z0) * extrude(Polygon(*points, align=None), z1 - z0, dir=(0, 0, 1))


def base():
    pieces = []
    # Wide at the rock (-Y), narrowing outward.
    outline = [(-580, -480), (580, -480), (520, 200), (330, 470), (-330, 470), (-520, 200)]
    body = _prism(outline, BASE_BOTTOM, BASE_TOP)
    body = chamfer(body.faces().sort_by(Axis.Z)[-1].edges(), 50)
    pieces.append(paint(body, style.PANEL, "base"))
    # Clamps biting into the rock.
    for x in (-430, -150, 150, 430):
        clamp = Pos(x, -460, BASE_BOTTOM) * Box(110, 80, 330, align=MIN_Z)
        pieces.append(paint(chamfer(clamp.edges().filter_by(Axis.Z), 15), style.DARK, "clamp"))
        pieces.append(paint(Pos(x, -380, BASE_TOP - 20) * Cylinder(30, 30, align=MIN_Z), style.DARK, "bolt"))
    # A hazard band across the rock side of the top.
    pieces += hazard_strip(0, -372, BASE_TOP, 860, 44, 18)
    # Ammunition feed and armour plates at the sides.
    for side in (-1, 1):
        # Stacked plates sloping down either side, over a dark gap.
        lower = [(side * 540, -290), (side * 480, 190), (side * 330, 400), (side * 300, 330), (side * 390, 150), (side * 410, -290)]
        pieces.append(paint(slab(lower, BASE_TOP - 20, BASE_TOP + 26, 12), style.HULL, "armour"))
        upper = [(side * 500, -200), (side * 455, 150), (side * 400, 230), (side * 380, 120), (side * 400, -200)]
        pieces.append(paint(slab(upper, BASE_TOP + 20, BASE_TOP + 56, 12), style.PLATE, "armour"))
        pieces += bolts([(side * 470, y) for y in (-150, -20, 110)], BASE_TOP + 50, 13)
        pieces.append(paint(rod((side * 250, -440, BASE_BOTTOM + 150), (side * 470, -120, BASE_TOP), 30), style.DARK, "brace"))
    pieces.append(paint(rod((380, -200, BASE_TOP + 20), (150, -60, BASE_TOP + 30), 35), style.PEACH, "feed"))
    pieces += grille(0, 392, BASE_TOP, 420, 90, 9, along_y=True)
    pieces.append(block(190, -262, BASE_TOP - 4, 190, 120, 70, style.PANEL, "magazine", 14))
    pieces.append(disc(-200, -270, BASE_TOP - 4, 62, 54, style.HULL, "capacitor", 12))
    pieces += pipes([(-200, -270, BASE_TOP + 44), (-120, -180, BASE_TOP + 30), (-90, -80, BASE_TOP + 10)], 18)
    pieces.append(paint(ring(318, 270, 16, BASE_TOP), style.PLATE, "race"))
    for i in range(24):
        tick = Rot(0, 0, i * 15) * Pos(304, 0, BASE_TOP + 16) * Box(30 if i % 6 == 0 else 16, 7, 4, align=MIN_Z)
        pieces.append(paint(tick, style.DARK, "graduation"))
    # Head ring.
    pieces.append(paint(Pos(0, 0, BASE_TOP) * Cylinder(280, HEAD_SEAT - BASE_TOP, align=MIN_Z), style.DARK, "head_ring"))
    # Warning beacon, blinking red while it works.
    pieces += beacon((-420, -240, BASE_TOP), style.NAV_RED, 65)
    return Compound(children=pieces, label="sentry_base")


def head():
    """Turns on the sentry's centre; its origin is the mount, the gun along +Y."""
    pieces = []
    # A faceted hood split down the middle: the gun's side pale, the searchlight's dark.
    hood = [(-40, -270), (180, -270), (268, -160), (268, 60), (190, 190), (-40, 190)]
    pieces.append(paint(slab(hood, 0, 226, 46), style.HULL, "head"))
    pieces.append(paint(slab([(-52, -250), (-200, -250), (-262, -150), (-262, 150), (-52, 150)], 0, 206, 40), style.PANEL, "head"))
    pieces += hazard_strip(120, -190, 226, 190, 40, 6)
    pieces += grille(-150, -140, 206, 150, 130, 5)
    pieces.append(block(292, -60, 40, 60, 230, 120, style.DARK, "ammo_feed", 14))
    for y in (-130, -60, 10):
        pieces.append(block(292, y, 154, 44, 20, 14, style.PEACH, "round"))
    # Gun on the right: a heavy shroud and a long barrel.
    gun_x, gun_z = 140, 120
    pieces.append(paint(rod((gun_x, 120, gun_z), (gun_x, 520, gun_z), 70), style.PANEL, "gun_shroud"))
    pieces.append(paint(rod((gun_x, 120, gun_z), (gun_x, 980, gun_z), 40), style.DARK, "barrel"))
    pieces.append(paint(Pos(gun_x, 950, gun_z) * Box(110, 80, 100), style.DARK, "muzzle_brake"))
    for y in range(200, 500, 60):
        pieces.append(cylinder_y(gun_x, y, y + 24, gun_z, 80, style.DARK, "shroud_ring"))
    for x in (-64, 64):
        pieces.append(cylinder_y(gun_x + x, 160, 620, gun_z, 18, style.PLATE, "recoil_rod"))
    pieces.append(block(gun_x, 620, gun_z - 50, 170, 34, 100, style.PANEL, "barrel_yoke", 10))
    for y in (916, 972):
        pieces.append(block(gun_x, y, gun_z - 56, 164, 26, 112, style.PANEL, "muzzle_baffle", 8))
    # Searchlight drum on the left, its lens facing +Y.
    light_x, light_z = -150, 120
    pieces.append(paint(rod((light_x, 60, light_z), (light_x, 300, light_z), 150), style.PANEL, "searchlight"))
    pieces.append(paint(rod((light_x, 300, light_z), (light_x, 315, light_z), 162), style.DARK, "searchlight_rim"))
    pieces.append(paint(rod((light_x, 300, light_z), (light_x, 318, light_z), 125), style.LENS, "searchlight_lens"))
    for angle in (45, 135):
        guard = Pos(light_x, 322, light_z) * Rot(0, angle, 0) * Box(300, 12, 14)
        pieces.append(paint(guard, style.DARK, "searchlight_guard"))
    for y in (110, 170, 230):
        pieces.append(cylinder_y(light_x, y, y + 20, light_z, 159, style.DARK, "searchlight_fin"))
    # A rangefinder bar across the top: an eye at each end.
    pieces.append(cylinder_x(-120, 210, 40, 250, 34, style.DARK, "rangefinder"))
    for x in (-120, 210):
        pieces.append(block(x, 40, 214, 60, 90, 74, style.PANEL, "rangefinder_eye", 10))
        pieces.append(block(x, 90, 230, 36, 10, 36, style.GLASS, "rangefinder_lens"))
    return Compound(children=pieces, label="sentry_head")
