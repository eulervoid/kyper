"""What ships carry and drop (`ItemKind` in `kyper_sim`), and the bracket every pickup
hangs in.

Each item is some 0.5 m across, round the origin, its long axis along Y. `team` is the
band the client lights in the item's own colour, as on its icon. A probe, mine, decoy or
mining rig is shown by its own model instead, smaller.
"""

import math

from build123d import Box, Compound, Cone, Cylinder, Pos, Rot, Sphere

from . import style
from .common import MIN_Z, block, cylinder_x, cylinder_y, disc, paint, ring, rod, slab

# Half the side of the square bracket a pickup hangs in.
BRACKET_HALF = 420


def pickup_bracket():
    """Four corner marks, like a drawing's registration marks, joined by a fine dark frame:
    lit in the pickup's colour, they say "take me" from afar whatever is inside."""
    h, arm, thickness = BRACKET_HALF, 190, 46
    pieces = []
    for sx in (-1, 1):
        for sy in (-1, 1):
            outer, inner = h, h - thickness
            corner = [(outer, outer), (outer - arm, outer), (outer - arm, inner), (inner, inner), (inner, outer - arm), (outer, outer - arm)]
            pieces.append(paint(slab([(sx * x, sy * y) for x, y in corner], -30, 30), style.TEAM, "bracket"))
    for side in (-1, 1):
        pieces.append(block(side * (h - thickness / 2), 0, -8, 14, 2 * (h - arm), 16, style.PANEL, "frame"))
        pieces.append(block(0, side * (h - thickness / 2), -8, 2 * (h - arm), 14, 16, style.PANEL, "frame"))
    return Compound(children=pieces, label="pickup_bracket")


def shield_charge():
    """A flat capacitor cell: a glowing ring between three terminals."""
    pieces = [disc(0, 0, -90, 210, 160, style.PANEL, "cell", 22), paint(ring(176, 116, 24, 66), style.TEAM, "charge_ring")]
    pieces.append(disc(0, 0, 66, 84, 44, style.PLATE, "terminal", 14))
    for i in range(3):
        clamp = Rot(0, 0, 90 + i * 120) * Pos(190, 0, -100) * Box(110, 90, 210, align=MIN_Z)
        pieces.append(paint(clamp, style.DARK, "clamp"))
    return Compound(children=pieces, label="item_shield_charge")


def repair_kit():
    """A ribbed tool case, its lid marked with a cross."""
    pieces = [block(0, 0, -110, 440, 330, 190, style.HULL, "case", 26)]
    for x in (-170, 170):
        pieces.append(block(x, 0, -114, 40, 346, 204, style.DARK, "strap"))
    pieces.append(block(0, 0, 78, 210, 70, 18, style.TEAM, "cross"))
    pieces.append(block(0, 0, 78, 70, 210, 18, style.TEAM, "cross"))
    pieces += [block(x, 182, -40, 60, 34, 60, style.PLATE, "latch") for x in (-90, 90)]
    return Compound(children=pieces, label="item_repair_kit")


def flare():
    """A stubby stick with a ribbed grip and a lit head."""
    pieces = [cylinder_y(0, -290, 130, 0, 66, style.HULL, "stick")]
    pieces += [cylinder_y(0, y, y + 26, 0, 76, style.DARK, "grip") for y in (-250, -190, -130)]
    pieces.append(cylinder_y(0, 130, 280, 0, 82, style.TEAM, "head"))
    pieces.append(cylinder_y(0, 120, 146, 0, 92, style.PLATE, "collar"))
    pieces.append(cylinder_y(0, 280, 310, 0, 50, style.DARK, "striker"))
    return Compound(children=pieces, label="item_flare")


def smoke():
    """A vented canister with a lever."""
    pieces = [cylinder_y(0, -230, 170, 0, 128, style.PANEL, "canister")]
    pieces += [cylinder_y(0, y, y + 34, 0, 136, style.TEAM, "band") for y in (-150, 60)]
    for i in range(8):
        turn = Rot(0, i * 45, 0) * Pos(0, -30, 128) * Box(34, 110, 14)
        pieces.append(paint(turn, style.DARK, "vent"))
    pieces += [cylinder_y(0, 170, 240, 0, 70, style.PLATE, "valve"), cylinder_y(0, -250, -230, 0, 100, style.DARK, "foot")]
    pieces.append(paint(rod((0, 220, 60), (0, -60, 170), 16), style.HULL, "lever"))
    return Compound(children=pieces, label="item_smoke")


def rocket():
    """The rocket, in flight too: a finned body, `team` its lit bands. The nozzle's flame
    is `lamp.glow`."""
    pieces = [cylinder_y(0, -330, 260, 0, 84, style.HULL, "body")]
    pieces.append(paint(Pos(0, 260, 0) * Rot(-90, 0, 0) * Cone(84, 14, 210, align=MIN_Z), style.PLATE, "nose"))
    pieces += [cylinder_y(0, y, y + 40, 0, 90, style.TEAM, "band") for y in (-140, 190)]
    for i in range(4):
        fin = [(60, -120), (210, -300), (210, -390), (60, -330)]
        pieces.append(paint(Rot(0, 45 + i * 90, 0) * Pos(0, 0, -9) * slab(fin, 0, 18), style.PANEL, "fin"))
    pieces.append(paint(Pos(0, -330, 0) * Rot(90, 0, 0) * Cone(56, 78, 70, align=MIN_Z), style.DARK, "nozzle"))
    pieces.append(cylinder_y(0, -412, -396, 0, 60, style.GLOW, "motor"))
    return Compound(children=pieces, label="item_rocket")
