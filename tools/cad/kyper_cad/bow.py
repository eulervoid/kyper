"""Bow modules: the front of a ship's spine (`Bow` in `kyper_sim/src/fitting.rs`).

Built round the module's centre, nose along +Y, on the plane, to the footprint of its
`ModuleSpec` (`kyper_sim/src/ship_stats.rs`): the client places it where the sim lays out
the bow (`kyper_client/src/ship_model.rs`), scaled to the spec's size if that is edited.

The ram bow: a blunt, broad wedge (`RAM_WIDTH` × `RAM_LENGTH`, its nose `RAM_NOSE` wide)
clad in armour: a thick plate across the nose with its top edge bevelled into a prow, cheek
plates along the slanted flanks, a raised keel down the middle, and team-paint chevrons on
the deck pointing forwards. Retros sit in the nose's corners and side jets on the cheeks,
where the sim's thrust comes from (`thruster_layout` in the client). Shock absorbers brace
the plate against the deck, so it reads as a ram and not as a cargo ramp.

The scanner bow: a wedge (`SCANNER_WIDTH`, its nose `SCANNER_NOSE` wide) under a big round dish,
pale with a dark feed in its middle, and a whip antenna out to each corner of the nose: from
the game's zoom a white disc with a black dot.

The salvage bow: a pair of cutting jaws (`SALVAGE_WIDTH`, `SALVAGE_NOSE` across their tips), open
to the front, striped yellow and dark, with their hydraulics behind them: from the game's zoom
an open claw.
"""

import math

from build123d import Axis, Box, Compound, Cylinder, Polygon, Pos, Rot, chamfer, extrude

from . import style
from .common import MIN_Z, block, bolts, bolts_at, cylinder_y, disc, grille, hazard_strip, mirrored, paint, pipes, plan_profile, ring, rod, side_profile, slab

RAM_WIDTH = 1200.0
RAM_LENGTH = 900.0
RAM_NOSE = 840.0
RAM_HEIGHT = 170.0

FRONT = RAM_LENGTH / 2
BACK = -RAM_LENGTH / 2
PLATE_DEPTH = 90.0


def _flank_x(y):
    """Half the width of the wedge at `y`."""
    share = (y - BACK) / RAM_LENGTH
    return RAM_WIDTH / 2 + (RAM_NOSE - RAM_WIDTH) / 2 * share


def _body():
    outline = [(-RAM_WIDTH / 2, BACK), (RAM_WIDTH / 2, BACK), (RAM_NOSE / 2, FRONT), (-RAM_NOSE / 2, FRONT)]
    body = plan_profile(outline, 0, RAM_HEIGHT)
    body = chamfer(body.faces().sort_by(Axis.Z)[-1].edges(), 18)
    # Panel lines across the deck.
    for y in (-250, -60):
        body -= Pos(0, y, RAM_HEIGHT) * Box(RAM_WIDTH, 5, 6)
    return paint(body, style.HULL, "ram_body")


def _nose_plate():
    """The plate across the nose, standing proud of the deck, its top bevelled forwards."""
    back = FRONT - PLATE_DEPTH
    outline = [(-_flank_x(back) - 12, back), (_flank_x(back) + 12, back), (RAM_NOSE / 2 + 12, FRONT), (-RAM_NOSE / 2 - 12, FRONT)]
    plate = plan_profile(outline, -10, RAM_HEIGHT + 45)
    front_top = plate.edges().filter_by(Axis.X).sort_by(Axis.Z)[-1:].sort_by(Axis.Y)[-1:]
    plate = chamfer(front_top, 60, 40)
    # Grooves across its face, like stacked armour.
    for z in (40, 100):
        plate -= Pos(0, FRONT, z) * Box(RAM_NOSE + 40, 12, 8)
    bolts = bolts_at([(x, back + 25) for x in range(-330, 331, 110)], 9, 6, RAM_HEIGHT + 45)
    return [paint(plate, style.PLATE, "ram_plate"), *[paint(bolt, style.DARK, "ram_bolt") for bolt in bolts]]


def _cheek_plates():
    """Armour along the slanted flanks, from the plate back to near the rear."""
    pieces = []
    y0, y1 = BACK + 70, FRONT - PLATE_DEPTH
    for side in (-1, 1):
        outer = [(side * (_flank_x(y0) + 22), y0), (side * (_flank_x(y1) + 22), y1)]
        inner = [(side * (_flank_x(y1) - 4), y1), (side * (_flank_x(y0) - 4), y0)]
        # Counter-clockwise, so it extrudes upwards.
        points = outer + inner
        if side < 0:
            points.reverse()
        cheek = plan_profile(points, 15, RAM_HEIGHT + 40)
        cheek = chamfer(cheek.edges().filter_by(Axis.Z, reverse=True).sort_by(Axis.Z)[-4:], 8)
        pieces.append(paint(cheek, style.PLATE, "ram_cheek"))
        # A sponson at the middle for the side jets, out to the module's flank.
        sponson = [(side * 480, 150), (side * 596, 100), (side * 596, -100), (side * 480, -150)]
        pieces.append(paint(slab(sponson, 26, 176, 18), style.HULL, "sponson"))
    return pieces


def _keel():
    """A raised keel down the middle of the deck, rising towards the nose plate."""
    profile = [(BACK + 40, RAM_HEIGHT - 2), (FRONT - PLATE_DEPTH, RAM_HEIGHT - 2), (FRONT - PLATE_DEPTH, RAM_HEIGHT + 40), (BACK + 40, RAM_HEIGHT + 18)]
    keel = side_profile(profile, 55)
    keel = chamfer(keel.edges().filter_by(Axis.Y), 10)
    return paint(keel, style.PANEL, "ram_keel")


def _chevrons():
    """Team-paint chevrons on the deck either side of the keel, pointing forwards."""
    pieces = []
    for y in (-300, -100):
        for side in (-1, 1):
            points = [(side * 60, y + 90), (side * 60, y + 180), (side * 400, y), (side * 400, y - 90)]
            # Counter-clockwise, so it extrudes upwards.
            if side > 0:
                points.reverse()
            chevron = Pos(0, 0, RAM_HEIGHT - 2) * extrude(Polygon(*points, align=None), 5)
            pieces.append(paint(chevron, style.TEAM, "ram_chevron"))
    return pieces


def _retros():
    """Retro nozzles in the nose's corners, pushing forwards."""
    pieces = []
    for side in (-1, 1):
        x = side * (RAM_NOSE / 2 - 50)
        nozzle = Pos(x, FRONT - 4, 150) * Rot(-90, 0, 0) * Cylinder(16, 14, align=MIN_Z)
        pieces.append(paint(nozzle, style.DARK, "retro"))
    return pieces


def _absorbers():
    """Two shock absorbers a side between the plate and the deck, and a hazard band along
    the plate's back edge."""
    pieces = hazard_strip(0, FRONT - PLATE_DEPTH - 34, RAM_HEIGHT, 700, 40, 14)
    for x in (-330, -150, 150, 330):
        pieces.append(cylinder_y(x, 90, FRONT - PLATE_DEPTH, RAM_HEIGHT + 14, 17, style.PLATE, "absorber_rod"))
        pieces.append(cylinder_y(x, 60, 220, RAM_HEIGHT + 14, 29, style.DARK, "absorber"))
        pieces.append(cylinder_y(x, 196, 214, RAM_HEIGHT + 14, 34, style.PEACH, "absorber_collar"))
    # Three cameras in an armoured housing on the keel, a grille either side aft of it.
    pieces.append(block(0, 170, RAM_HEIGHT + 20, 190, 84, 24, style.DARK, "camera_housing", 8))
    for x in (-60, 0, 60):
        pieces.append(disc(x, 170, RAM_HEIGHT + 40, 24, 12, style.GLASS, "camera_lens", 4))
    for side in (-1, 1):
        pieces += grille(side * 470, -250, RAM_HEIGHT - 2, 110, 260, 7)
        pieces.append(disc(side * 250, -395, RAM_HEIGHT, 26, 16, style.DARK, "tie_down", 4))
    pieces.append(block(0, BACK + 18, 14, 840, 36, RAM_HEIGHT - 24, style.DARK, "collar"))
    return pieces


def ram_bow():
    pieces = [_body(), *_nose_plate(), *_cheek_plates(), _keel(), *_chevrons(), *_absorbers(), *_retros()]
    return Compound(children=pieces, label="ram_bow")


SCANNER_WIDTH = 1100.0
SCANNER_NOSE = 550.0
SALVAGE_WIDTH = 1100.0
SALVAGE_NOSE = 825.0


def _jet_sponsons(half_width):
    """A block on each flank for the side jets, out to the module's edge."""
    pieces = []
    for side in (-1, 1):
        inner, outer = side * (half_width - 170), side * (half_width - 4)
        outline = [(inner, 130), (outer, 80), (outer, -100), (inner, -150)]
        pieces.append(paint(slab(outline, 26, 164, 16), style.HULL, "sponson"))
    return pieces


def _nose_retros(half_nose):
    pieces = []
    for side in (-1, 1):
        x = side * (half_nose - 50)
        pieces.append(block(x, FRONT - 72, 40, 84, 110, 84, style.DARK, "retro_block", 10))
        pieces.append(cylinder_y(x, FRONT - 30, FRONT, 84, 26, style.PANEL, "retro"))
    return pieces


def scanner_bow():
    half, nose = SCANNER_WIDTH / 2, SCANNER_NOSE / 2
    keel = [(-nose, FRONT), (nose, FRONT), (half - 90, 60), (half, BACK + 60), (half - 40, BACK), (-half + 40, BACK), (-half, BACK + 60), (-half + 90, 60)]
    pieces = [paint(slab(keel, 0, 120, 24), style.PANEL, "keel")]
    # Cheeks in team paint outside the dish, a dark deck under it that sets it off.
    cheek = [(nose - 16, FRONT - 60), (half - 120, 60), (half - 30, BACK + 70), (half - 60, BACK + 24), (360, BACK + 24), (400, 0), (190, FRONT - 60)]
    for outline in (cheek, mirrored(cheek)):
        pieces.append(paint(slab(outline, 90, 168, 12), style.TEAM, "cheek"))
    pieces.append(disc(0, -70, 100, 368, 62, style.DARK, "dish_well"))
    # The dish: stepped rings rising to its rim, the feed on three legs over its middle.
    for outer, inner, height in ((334, 268, 74), (270, 188, 56), (190, 60, 40)):
        pieces.append(paint(Pos(0, -70, 160) * ring(outer, inner, height), style.PLATE if outer != 270 else style.HULL, "dish"))
    pieces.append(paint(Pos(0, -70, 232) * ring(334, 318, 10), style.TEAL, "dish_rim"))
    pieces.append(disc(0, -70, 160, 62, 50, style.DARK, "feed_base"))
    for angle in (90, 210, 330):
        leg = math.radians(angle)
        foot = (300 * math.cos(leg), -70 + 300 * math.sin(leg), 230)
        pieces.append(paint(rod(foot, (0, -70, 300), 11), style.DARK, "feed_leg"))
    pieces.append(disc(0, -70, 268, 84, 40, style.DARK, "feed", 10))
    pieces.append(disc(0, -70, 308, 46, 8, style.GLASS, "feed_lens"))
    # Whip antennas from the dish's edge to the corners of the nose, and an eye between them.
    for side in (-1, 1):
        pieces.append(paint(rod((side * 180, 262, 176), (side * (nose - 40), FRONT - 10, 176), 12), style.PLATE, "whip"))
        pieces.append(disc(side * 180, 262, 120, 30, 70, style.COPPER, "whip_coil", 5))
        pieces.append(block(side * 300, BACK + 80, 120, 150, 90, 60, style.HULL, "receiver", 10))
    pieces.append(block(0, 350, 118, 180, 110, 56, style.HULL, "nose_deck", 12))
    pieces.append(disc(0, 352, 172, 38, 12, style.GLASS, "camera_lens", 4))
    pieces += grille(0, BACK + 34, 118, 260, 50, 5)
    pieces += _jet_sponsons(half)
    pieces += _nose_retros(nose)
    return Compound(children=pieces, label="scanner_bow")


def salvage_bow():
    half, nose = SALVAGE_WIDTH / 2, SALVAGE_NOSE / 2
    # The body across the back, which the jaws hang from.
    body = [(-half + 40, BACK), (half - 40, BACK), (half, BACK + 60), (half - 50, -70), (170, -20), (-170, -20), (-half + 50, -70), (-half, BACK + 60)]
    pieces = [paint(slab(body, 0, 176, 22), style.HULL, "body")]
    pieces.append(block(0, -236, 170, 420, 250, 26, style.TEAM, "deck_plate", 10))
    pieces += grille(0, -236, 194, 240, 130, 5)
    pieces += bolts([(sx * x, y) for sx in (-1, 1) for x, y in ((180, -340), (180, -132), (430, -380))], 176, 9, 28)
    # The throat between the jaws: dark, with a cutter in it.
    pieces.append(block(0, 40, 10, 330, 130, 90, style.DARK, "throat", 10))
    pieces.append(cylinder_y(0, 80, 128, 60, 34, style.PEACH, "cutter"))
    jaw = [(half - 60, -110), (half - 40, 60), (nose, FRONT - 70), (nose - 70, FRONT), (190, FRONT), (262, 250), (232, 120), (170, 20), (190, -110)]
    # Along the jaw's middle, front to back, where the stripes lie.
    for side in (-1, 1):
        outline = jaw if side > 0 else mirrored(jaw)
        pieces.append(paint(slab(outline, 30, 204, 20), style.PLATE, "jaw"))
        for i, (x, y) in enumerate(((330, 372), (352, 300), (370, 228), (384, 156), (392, 84))):
            pieces.append(block(side * x, y, 202, 190 - i * 4, 40, 8, style.HAZARD if i % 2 == 0 else style.DARK, "jaw_stripe"))
        # Teeth along the inner edge.
        for x, y in ((214, 400), (232, 330), (246, 262), (232, 190), (212, 122)):
            tooth = [(side * (x + 46), y - 30), (side * (x - 34), y), (side * (x + 46), y + 30)]
            pieces.append(paint(slab(tooth, 80, 150), style.DARK, "tooth"))
        # The hinge, and the ram that works the jaw.
        pieces.append(disc(side * 330, -40, 176, 78, 56, style.DARK, "hinge", 8))
        pieces.append(disc(side * 330, -40, 232, 34, 10, style.PEACH, "hinge_pin", 3))
        pieces.append(cylinder_y(side * 452, -360, -110, 196, 40, style.DARK, "ram_cylinder"))
        pieces.append(cylinder_y(side * 452, -110, 30, 196, 22, style.PLATE, "ram_rod"))
        pieces += pipes([(side * 452, -340, 210), (side * 330, -300, 214), (side * 220, -300, 190)], 13)
    pieces += _jet_sponsons(half)
    pieces += _nose_retros(nose - 20)
    return Compound(children=pieces, label="salvage_bow")
