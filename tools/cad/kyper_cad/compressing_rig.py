"""The compressing rig (PLAN §6.4): a drill welded onto a rock that presses the common crystals
it gets into condensed ones.

Its collider is a 2.8 × 2.4 m rectangle (`RigConfig::compressing`) with +Y pointing away from
the rock. A press takes up its back half, lying down so it is seen from above: two hydraulic
cylinders in a heavy frame that push a jaw each from the sides onto a glowing bed
(`lamp.press`). The jaws are a model of their own, which the client moves. The front half has
the gearbox over the bit's guide with the beacon's seat on it, the motor on the left, and on the
right the store, whose rim glows (`lamp.hopper`) round a fill strip (`cargo.0`), beside the port
(+X) the full canisters come out of. The bit and the beacon are the mining rig's (`rig.py`),
as are the floodlights' and running lamps' materials.
"""

from build123d import Axis, Box, Compound, Cylinder, Pos, Rot, chamfer

from . import style
from .common import MIN_Z, block, bolts, cylinder_x, disc, grille, hazard_strip, paint, pipes, rod, rounded_box, ticks

DECK_BOTTOM, DECK_TOP = -220, 60
# Where the bit leaves the guide, on the rock side.
BIT_SEAT = -1100
# Where the beacon turns, on the gearbox.
BEACON_SEAT = (0, -520, 560)
# The jaws press along X onto the middle of the bed, here.
PRESS_Y = 440
PRESS_Z = 300
JAW_LENGTH = 560


def base():
    pieces = []
    deck = Pos(0, 50, DECK_BOTTOM) * rounded_box(2400, 1820, DECK_TOP - DECK_BOTTOM, 130, top_chamfer=45)
    pieces.append(paint(deck, style.PANEL, "deck"))
    pieces += hazard_strip(0, -790, DECK_TOP, 2150, 70, 30)
    pieces += _press()
    pieces += _gearbox()
    pieces += _motor()
    pieces += _store()
    pieces += _legs()
    pieces += _floodlights()
    pieces += _running_lamps()
    # The guide tube the bit runs in, down to the rock.
    pieces.append(paint(rod((0, -500, 0), (0, BIT_SEAT, 0), 240), style.DARK, "guide"))
    pieces.append(paint(rod((0, BIT_SEAT + 60, 0), (0, BIT_SEAT, 0), 290), style.HULL, "guide_collar"))
    return Compound(children=pieces, label="compressing_rig_base")


def _press():
    """The frame: a cylinder and an end block on each side, tied together past the bed."""
    pieces = []
    # The bed, glowing where the crystals are pressed.
    pieces.append(block(0, PRESS_Y, DECK_TOP, 900, 700, 50, style.DARK, "bed", 14))
    pieces.append(block(0, PRESS_Y, DECK_TOP + 50, 520, 480, 24, style.PRESS, "bed_glow"))
    for side in (-1, 1):
        end = Pos(side * 950, PRESS_Y, DECK_TOP) * Box(180, 900, 520, align=MIN_Z)
        end = chamfer(end.edges().filter_by(Axis.Z), 40)
        pieces.append(paint(end, style.PLATE, "end_block"))
        pieces += hazard_strip(side * 950, PRESS_Y, DECK_TOP + 520, 110, 820, 10, along_y=True)
        pieces.append(cylinder_x(side * 560, side * 870, PRESS_Y, PRESS_Z, 215, style.HULL, "press_cylinder"))
        pieces.append(cylinder_x(side * 540, side * 590, PRESS_Y, PRESS_Z, 245, style.DARK, "press_gland"))
        pieces += pipes([(side * 720, PRESS_Y - 200, 380), (side * 720, 60, 300), (side * 420, -60, 160)], 28)
    # Tie rods that take the load of the press.
    for y in (PRESS_Y - 385, PRESS_Y + 385):
        pieces.append(cylinder_x(-950, 950, y, PRESS_Z + 60, 52, style.PEACH, "tie_rod"))
        for side in (-1, 1):
            pieces.append(cylinder_x(side * 820, side * 862, y, PRESS_Z + 60, 84, style.DARK, "tie_nut"))
    return pieces


def _gearbox():
    x, y, _ = BEACON_SEAT
    pieces = [paint(Pos(x, y, DECK_TOP) * rounded_box(560, 520, 340, 80, top_chamfer=50), style.HULL, "gearbox")]
    pieces.append(disc(x, y, DECK_TOP + 340, 190, 160, style.PANEL, "beacon_seat", 30))
    pieces += bolts([(x + sx * 210, y + sy * 190) for sx in (-1, 1) for sy in (-1, 1)], DECK_TOP + 340, 26, 16)
    return pieces


def _motor():
    pieces = [paint(Pos(-690, -400, DECK_TOP) * rounded_box(560, 580, 300, 70, top_chamfer=50), style.HULL, "motor_housing")]
    pieces += grille(-690, -400, DECK_TOP + 300, 380, 420, 9)
    pieces.append(paint(rod((-420, -500, 200), (-250, -520, 200), 80), style.DARK, "drive_shaft"))
    return pieces


def _store():
    """The store of condensed crystal, its window over it, and the port beside it."""
    x, y = 690, -400
    pieces = [paint(Pos(x, y, DECK_TOP) * rounded_box(560, 580, 260, 60, top_chamfer=40), style.PANEL, "store")]
    top = DECK_TOP + 260
    pieces.append(block(x, y, top - 8, 440, 470, 22, style.HOPPER, "store_rim"))
    pieces.append(block(x, y, top, 360, 390, 22, style.GLASS, "store_window"))
    pieces.append(block(x, y, top + 18, 140, 350, 8, style.CARGO[0], "cargo_fill_0"))
    pieces += ticks(x + 90, y - 175, y + 175, top + 22, 10, side=1, length=28)
    pieces.append(block(1290, y + 100, -220, 180, 700, 440, style.HULL, "port"))
    pieces.append(block(1385, y + 100, -170, 20, 560, 340, style.DARK, "port_hatch"))
    return pieces


def _legs():
    """Clamp legs biting into the rock, each braced back to the deck."""
    pieces = []
    for side in (-1, 1):
        for x in (side * 700, side * 1180):
            pieces.append(paint(rod((x * 0.92, -720, -130), (x, -1150, -130), 65), style.HULL, "leg"))
            pieces.append(paint(rod((x * 0.92, -300, -170), (x, -1130, -150), 34), style.DARK, "leg_brace"))
            foot = Pos(x, -1140, -280) * Box(210, 110, 280, align=MIN_Z)
            pieces.append(paint(chamfer(foot.edges().filter_by(Axis.Z), 24), style.DARK, "foot"))
    return pieces


def _floodlights():
    """Work lights on the rock round the bit, on posts along the deck's front."""
    pieces = []
    for x in (-1000, -400, 400, 1000):
        y, z = -860, 380
        pieces.append(paint(rod((x, y + 90, DECK_TOP), (x, y + 60, z), 30), style.DARK, "flood_post"))
        turned = Pos(x, y, z) * Rot(-25, 0, 0)
        pieces.append(paint(turned * Box(240, 120, 150), style.DARK, "flood_head"))
        pieces.append(paint(turned * Pos(0, -62, 0) * Box(200, 12, 110), style.LENS, "flood_lens"))
    return pieces


def _running_lamps():
    """Two rows along the deck's sides, numbered from the back, so they chase to the rock."""
    pieces = []
    for x in (-1120, 1120):
        for index, material in enumerate(style.CHASE):
            y = 860 - index * 290
            pieces.append(disc(x, y, DECK_TOP, 52, 20, style.DARK, "chase_base"))
            pieces.append(disc(x, y, DECK_TOP + 20, 40, 30, material, "chase_lamp"))
    return pieces


def jaw():
    """The jaw that presses from the right: its face at x = 0, its ram running out along +X into
    the cylinder. The left one is the same, turned about Z."""
    head = Pos(130, 0, PRESS_Z) * Box(260, JAW_LENGTH, 300)
    head = chamfer(head.faces().sort_by(Axis.Z)[-1].edges(), 30)
    pieces = [paint(head, style.CLAMP, "jaw")]
    pieces.append(paint(Pos(-6, 0, PRESS_Z) * Box(20, JAW_LENGTH - 40, 260), style.DARK, "jaw_face"))
    pieces += hazard_strip(150, 0, PRESS_Z + 150, 120, JAW_LENGTH - 90, 8, along_y=True)
    pieces.append(paint(rod((250, 0, PRESS_Z), (640, 0, PRESS_Z), 120), style.PLATE, "ram"))
    return Compound(children=pieces, label="compressing_rig_jaw")
