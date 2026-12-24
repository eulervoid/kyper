"""The synthesizer (PLAN §6.4): a station that makes fused crystal, and the rotor of its core.

Its collider is a 3.2 × 6.0 m rectangle (`SynthesizerConfig::body`) with +Y pointing from its
foot, which stands on a rock if there is one, to its tip, where its collectors wait. Canisters
go in on the left flank and come out on the right, each at a cradle with clamp jaws (`BERTHS_Y`,
the sim's `Moorings::berth_pose`). Seen from above, from the foot up:

- two tanks lie along the middle, whose windows fill (`cargo.0` common, `cargo.1` rare),
- the core, a round chamber whose glass (`lamp.core`) glows while it works, under the rotor,
- the tip with its chargers and mast.

Running lamps (`lamp.chase.<n>`) lead from the intake into the core.
"""

from build123d import Axis, Box, Compound, Cylinder, Pos, Rot, chamfer

from . import style
from .common import MIN_Z, block, cylinder_x, cylinder_y, disc, hazard_strip, paint, pipes, ring, rod, rounded_box, slab

HALF_WIDTH, HALF_LENGTH = 1600, 3000
# The sim's `first_berth` and `berth_spacing`.
BERTHS_Y = [-1700 + 1150 * n for n in range(4)]
DECK_BOTTOM, DECK_TOP = -300, 160
CORE_Y = 1050
# The client's `SYNTHESIZER_CORE_AT` and `SYNTHESIZER_ROTOR_Z`.
ROTOR_Z = 470


def base():
    outline = [(-1000, -2700), (1000, -2700), (1280, -2350), (1280, 2150), (850, 2700), (-850, 2700), (-1280, 2150), (-1280, -2350)]
    pieces = [paint(slab(outline, DECK_BOTTOM, DECK_TOP, 70), style.PANEL, "deck")]
    for side in (-1, 1):
        pieces.append(block(side * 1180, -100, DECK_TOP - 20, 170, 4300, 90, style.HULL, "rail", 20))
    pieces += _legs()
    for y in BERTHS_Y:
        pieces += _cradle(y)
    pieces += _tank(-430, style.CARGO[0])
    pieces += _tank(430, style.CARGO[1])
    pieces += _core()
    pieces += _running_lamps()
    pieces += _tip()
    return Compound(children=pieces, label="synthesizer")


def _legs():
    pieces = [block(0, -2620, DECK_BOTTOM + 20, 1700, 300, 420, style.HULL, "plinth", 50)]
    pieces += hazard_strip(0, -2620, 142, 1500, 90, 16)
    for side in (-1, 1):
        for x in (side * 480, side * 1150):
            pieces.append(paint(rod((x * 0.9, -2500, 40), (x, -2920, -60), 75), style.HULL, "leg"))
            foot = Pos(x, -2920, -240) * Box(300, 150, 340, align=MIN_Z)
            pieces.append(paint(chamfer(foot.edges().filter_by(Axis.Z), 30), style.DARK, "foot"))
    return pieces


def _cradle(y):
    """A pair of clamp jaws and a lamp at either end: the intake's plates are orange, the
    output's teal."""
    pieces = []
    for side, plate in ((-1, style.PEACH), (1, style.TEAL)):
        pieces.append(block(side * 1330, y, -60, 360, 620, 330, style.PLATE, "cradle", 40))
        pieces.append(block(side * 1300, y, 268, 240, 360, 30, plate, "cradle_plate", 8))
        # The pad a canister's foot rests against.
        pieces.append(block(side * 1545, y, -170, 80, 420, 440, style.DARK, "pad", 14))
        for end in (-1, 1):
            jaw = [(side * 1380, y + end * 190), (side * 1590, y + end * 340), (side * 1590, y + end * 440), (side * 1460, y + end * 440), (side * 1300, y + end * 290)]
            pieces.append(paint(slab(jaw, 60, 220, 20), style.CLAMP, "jaw"))
        pieces.append(disc(side * 1430, y, 266, 70, 24, style.DARK, "lamp_base"))
        pieces.append(disc(side * 1430, y, 286, 50, 28, style.LENS, "lamp"))
        # The line from the cradle to the rail.
        pieces += pipes([(side * 1160, y - 220, 200), (side * 1000, y - 220, 250), (side * 860, y - 220, 200)], 42, style.COPPER)
    return pieces


def _tank(x, window):
    """A lying tank with a long window over its store."""
    y0, y1 = -2280, -30
    pieces = [cylinder_y(x, y0, y1, 170, 330, style.PLATE, "tank")]
    for y in (y0 + 120, (y0 + y1) / 2, y1 - 120):
        pieces.append(cylinder_y(x, y - 45, y + 45, 170, 356, style.DARK, "tank_band"))
    for y in (y0 - 50, y1 - 20):
        pieces.append(cylinder_y(x, y, y + 70, 170, 250, style.HULL, "tank_cap"))
    pieces.append(block(x, (y0 + y1) / 2, 440, 330, y1 - y0 - 380, 100, style.HULL, "window_frame", 20))
    pieces.append(block(x, (y0 + y1) / 2, 520, 240, y1 - y0 - 480, 30, style.GLASS, "window"))
    pieces.append(block(x, (y0 + y1) / 2, 546, 190, y1 - y0 - 540, 16, window, "store"))
    return pieces


def _core():
    pieces = [
        disc(0, CORE_Y, DECK_TOP - 20, 960, 150, style.HULL, "core_base", 30),
        paint(Pos(0, CORE_Y, DECK_TOP + 120) * ring(930, 720, 140), style.PLATE, "core_wall"),
        disc(0, CORE_Y, DECK_TOP + 110, 720, 40, style.GLASS, "core_glass"),
        disc(0, CORE_Y, DECK_TOP + 146, 660, 20, style.CORE, "core_glow"),
        disc(0, CORE_Y, DECK_TOP + 160, 130, 130, style.DARK, "spindle"),
    ]
    for index in range(12):
        turn = Pos(0, CORE_Y, 0) * Rot(0, 0, index * 30 + 15)
        pieces.append(paint(turn * Pos(825, 0, DECK_TOP + 250) * Box(150, 90, 46, align=MIN_Z), style.COPPER, "coil"))
    # What the tanks feed it through.
    for x in (-430, 430):
        pieces += pipes([(x, -60, 260), (x, 120, 300), (x * 0.8, 300, 260)], 80, style.COPPER)
    return pieces


def _running_lamps():
    """Along both rails, numbered from the foot to the core."""
    pieces = []
    for x in (-1000, 1000):
        for index, material in enumerate(style.CHASE):
            y = -1900 + index * 480
            pieces.append(paint(Pos(x, y, DECK_TOP - 6) * Cylinder(66, 26, align=MIN_Z), style.DARK, "chase_base"))
            pieces.append(paint(Pos(x, y, DECK_TOP + 18) * Cylinder(50, 30, align=MIN_Z), material, "chase_lamp"))
    return pieces


def _tip():
    pieces = [paint(Pos(0, 2560, -170) * rounded_box(1300, 420, 380, 80, top_chamfer=40), style.HULL, "head")]
    pieces += hazard_strip(0, 2640, 206, 1100, 80, 14)
    for x in (-420, 0, 420):
        pieces.append(cylinder_y(x, 2740, 2980, 0, 70, style.COPPER, "charger"))
    pieces.append(paint(rod((0, 2440, 180), (0, 2440, 900), 34), style.PLATE, "mast"))
    pieces.append(paint(Pos(0, 2440, 820) * ring(190, 145, 36), style.DARK, "aerial"))
    pieces.append(cylinder_x(-560, 560, 2360, 260, 90, style.PANEL, "radiator"))
    return pieces


def rotor():
    """Turns over the core's glass while it works: three arms from the hub to a ring."""
    pieces = [disc(0, 0, 0, 170, 70, style.HULL, "hub", 14), paint(Pos(0, 0, 10) * ring(600, 520, 50), style.CLAMP, "rotor_ring")]
    for index in range(3):
        turn = Rot(0, 0, index * 120)
        pieces.append(paint(turn * Pos(335, 0, 15) * Box(400, 90, 40, align=MIN_Z), style.CLAMP, "arm"))
        pieces.append(paint(turn * Pos(560, 0, 30) * Cylinder(95, 70, align=MIN_Z), style.COPPER, "magnet"))
    return Compound(children=pieces, label="synthesizer_rotor")
