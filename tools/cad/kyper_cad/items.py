"""What ships carry and drop (`ItemKind`, `Valuable` and `MaterialKind` in `kyper_sim`), and the
bracket every pickup hangs in.

Each item is some 0.5 m across, round the origin, its long axis along Y. `team` is the
band the client lights in the item's own colour, as on its icon. A probe, mine, decoy or
mining rig is shown by its own model instead, smaller.
"""

from build123d import Box, Compound, Cone, Pos, RegularPolygon, Rot, Sphere, extrude

from . import style
from .common import MIN_Z, block, cylinder_y, disc, paint, ring, rod, slab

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


def relic():
    """An orrery from a crewed ship: tarnished rings, tilted into each other, round a lit
    globe. Nothing else a ship carries is round and open."""
    outer = Rot(0, 0, 25) * ring(300, 262, 34, -17)
    middle = Rot(38, 0, 0) * Rot(0, 0, -20) * ring(236, 206, 28, -14)
    inner = Rot(0, -48, 0) * ring(182, 158, 24, -12)
    pieces = [paint(outer, style.FOIL, "ring"), paint(middle, style.COPPER, "ring"), paint(inner, style.BLEACHED_COPPER, "ring")]
    pieces.append(paint(Sphere(96), style.TEAM, "globe"))
    pieces.append(cylinder_y(0, -300, -90, 0, 13, style.FOIL, "axis"))
    pieces.append(cylinder_y(0, 90, 300, 0, 13, style.FOIL, "axis"))
    for i in range(12):
        pieces.append(paint(Rot(0, 0, i * 30) * Pos(281, 0, 17) * Box(26, 8, 8, align=MIN_Z), style.DARK, "mark"))
    return Compound(children=pieces, label="item_relic")


def data_core():
    """A hexagonal memory block in an armoured cradle, `team` its lit tracks."""
    hexagon = lambda radius, z, height: Pos(0, 0, z) * extrude(RegularPolygon(radius, 6), height)
    pieces = [paint(hexagon(250, -100, 150), style.PANEL, "block"), paint(hexagon(196, 50, 22), style.DARK, "lid")]
    pieces.append(paint(hexagon(96, 72, 26), style.TEAM, "die"))
    for i in range(6):
        turn = Rot(0, 0, i * 60)
        pieces.append(paint(turn * Pos(138, 0, 72) * Box(76, 16, 10, align=MIN_Z), style.TEAM, "track"))
        pieces.append(paint(turn * Rot(0, 0, 30) * Pos(226, 0, -112) * Box(52, 120, 196, align=MIN_Z), style.PLATE, "guard"))
    return Compound(children=pieces, label="item_data_core")


def warp_beacon():
    """A lit core held between two heavy half rings that don't meet: the ring of a transport's
    warp drive, small enough to carry."""
    pieces = [paint(Sphere(92), style.TEAM, "core")]
    pieces.append(disc(0, 0, -96, 128, 60, style.DARK, "socket", 14))
    gap = Pos(0, 0, 0) * Box(130, 700, 300)
    pieces.append(paint(ring(290, 214, 84, -42) - gap, style.PLATE, "drive_ring"))
    pieces.append(paint(ring(262, 240, 12, 42) - gap, style.TEAM, "coil"))
    for side in (-1, 1):
        pieces.append(block(side * 170, 0, -34, 100, 64, 68, style.HULL, "strut", 10))
        for angle in (-42, 42):
            clamp = Rot(0, 0, angle + (180 if side < 0 else 0)) * Pos(252, 0, -58) * Box(96, 54, 116, align=MIN_Z)
            pieces.append(paint(clamp, style.DARK, "clamp"))
    return Compound(children=pieces, label="item_warp_beacon")


def scrap():
    """A strapped bundle of torn plating and a bent strut: no two pieces lie square."""
    pieces = []
    plates = [
        ([(-230, -170), (150, -220), (240, 60), (60, 190), (-210, 130)], 12, -96, style.PANEL),
        ([(-190, -200), (210, -140), (170, 200), (-60, 150), (-240, 40)], -17, -34, style.HULL),
        ([(-150, -130), (190, -180), (220, 110), (-20, 210), (-200, 90)], 31, 28, style.PLATE),
    ]
    for outline, turn, z, material in plates:
        pieces.append(paint(Rot(0, 0, turn) * Pos(0, 0, z) * slab(outline, 0, 34), material, "plate"))
    pieces.append(paint(rod((-250, 150, 80), (40, 20, 104), 24), style.COPPER, "strut"))
    pieces.append(paint(rod((40, 20, 104), (250, -120, 70), 24), style.COPPER, "strut"))
    for y in (-90, 80):
        pieces.append(block(0, y, 118, 400, 46, 22, style.TEAM, "strap"))
        pieces += [block(side * 200, y, -110, 22, 46, 250, style.TEAM, "strap") for side in (-1, 1)]
    return Compound(children=pieces, label="item_scrap")


def electronics():
    """A pulled circuit board: chips and lit tracks, a row of contacts along one edge."""
    pieces = [block(0, 20, -40, 430, 400, 30, style.TEAL, "board", 0)]
    pieces.append(block(-50, 50, -10, 170, 170, 46, style.DARK, "processor"))
    pieces.append(block(-50, 50, 36, 96, 96, 14, style.TEAM, "die"))
    pieces += [block(140, y, -10, 74, 84, 34, style.PANEL, "chip") for y in (-50, 60, 170)]
    pieces += [block(70, y, -10, 66, 14, 12, style.TEAM, "track") for y in (0, 50, 100)]
    pieces += [block(-50 + x, -90, -10, 14, 110, 12, style.TEAM, "track") for x in (-50, 0, 50)]
    pieces += [block(x, -205, -40, 30, 70, 40, style.COPPER, "contact") for x in range(-175, 176, 50)]
    pieces += [Pos(-170, y, -10) * disc(0, 0, 0, 26, 74, style.PLATE, "capacitor", 0) for y in (130, 190)]
    return Compound(children=pieces, label="item_electronics")


def drone_core():
    """What a machine thinks with: an armoured ball, its lit eye looking up, on a cut-off
    collar of cables."""
    pieces = [paint(Sphere(190), style.PANEL, "shell")]
    pieces.append(paint(ring(214, 176, 60, -30), style.ALERT, "belt"))
    pieces.append(disc(0, 0, 150, 104, 44, style.DARK, "socket", 0))
    pieces.append(paint(Pos(0, 0, 166) * Sphere(70), style.TEAM, "eye"))
    for i in range(4):
        turn = Rot(0, 0, 45 + i * 90)
        pieces.append(paint(turn * Pos(205, 0, -52) * Box(70, 110, 104, align=MIN_Z), style.PLATE, "lug"))
    pieces += [cylinder_y(x, -300, -170, z, 22, style.COPPER, "cable") for x, z in ((-60, 0), (0, 36), (0, -36), (60, 0))]
    pieces.append(cylinder_y(0, -230, -170, 0, 96, style.DARK, "collar"))
    return Compound(children=pieces, label="item_drone_core")
