"""The mining rig (PLAN §6.4): a drill welded onto an asteroid's vein.

Its collider is a 1.2 × 1.0 m rectangle (`RigConfig::half_size`) with +Y pointing away from
the rock. The base stands on the rock on clamp legs: a squat motor housing with hazard
stripes, a hopper window over the store, the port at its side (+X) it pushes full
canisters out of, and a signal lamp the client blinks while it drills. The bit is its own
model, an auger along -Y that the client spins and plunges into the rock from `BIT_SEAT`;
ships drilling show it too, smaller.
"""

from build123d import Axis, Box, Compound, Cone, Cylinder, Pos, Rot, chamfer

from . import style
from .common import MIN_Z, beacon, paint, rod, rounded_box

BASE_BOTTOM, BASE_TOP = -260, 170
# Where the bit leaves the guide, on the rock side (the client's `RIG_BIT_SEAT`).
BIT_SEAT = -430
BIT_LENGTH = 900
BIT_RADIUS = 120


def base():
    pieces = []
    # The motor housing, set back from the rock.
    housing = Pos(0, 70, BASE_BOTTOM) * rounded_box(820, 700, BASE_TOP - BASE_BOTTOM, 90, top_chamfer=50)
    pieces.append(paint(housing, style.PANEL, "housing"))
    # Hazard stripes across its rock side.
    for i in range(-3, 4):
        stripe = Pos(i * 100, -200, BASE_TOP - 4) * Rot(0, 0, 35) * Box(42, 150, 10, align=MIN_Z)
        pieces.append(paint(stripe, style.PEACH if i % 2 else style.DARK, "hazard"))
    # The hopper window over the store, in the crystals' glow.
    pieces.append(paint(Pos(-120, 150, BASE_TOP - 10) * Box(300, 260, 24, align=MIN_Z), style.GLASS, "hopper"))
    pieces.append(paint(Pos(-120, 150, BASE_TOP + 10) * Box(240, 200, 8, align=MIN_Z), style.CARGO[0], "cargo_fill_0"))
    # The motor drum on top, driving the bit's guide.
    pieces.append(paint(Pos(170, 120, BASE_TOP) * Cylinder(150, 70, align=MIN_Z), style.HULL, "motor"))
    for angle in range(0, 360, 45):
        fin = Pos(170, 120, BASE_TOP + 70) * Rot(0, 0, angle) * Pos(110, 0, 0) * Box(70, 22, 30, align=MIN_Z)
        pieces.append(paint(fin, style.DARK, "motor_fin"))
    # The guide tube the bit runs in, down to the rock.
    pieces.append(paint(rod((0, -250, 0), (0, BIT_SEAT, 0), 170), style.DARK, "guide"))
    pieces.append(paint(rod((0, BIT_SEAT + 30, 0), (0, BIT_SEAT, 0), 200), style.HULL, "guide_collar"))
    # Clamp legs biting into the rock at the corners.
    for x in (-500, 500):
        leg = rod((x * 0.75, -150, -60), (x, -480, -60), 45)
        pieces.append(paint(leg, style.HULL, "leg"))
        foot = Pos(x, -470, -170) * Box(140, 70, 220, align=MIN_Z)
        pieces.append(paint(chamfer(foot.edges().filter_by(Axis.Z), 18), style.DARK, "foot"))
    # The canister port on the right, where full canisters come out.
    pieces.append(paint(Pos(470, 80, -150) * Box(120, 420, 300, align=MIN_Z), style.HULL, "port"))
    pieces.append(paint(Pos(535, 80, -110) * Box(20, 320, 220, align=MIN_Z), style.DARK, "port_hatch"))
    # Signal lamp, blinking while it drills.
    pieces += beacon((-280, -110, BASE_TOP), style.SIGNAL, 55)
    return Compound(children=pieces, label="rig_base")


def bit():
    """Spins about its axis, Y; its origin is where it leaves the guide, the tip at -Y."""
    pieces = []
    shaft_end = -BIT_LENGTH + 200
    pieces.append(paint(rod((0, 0, 0), (0, shaft_end, 0), BIT_RADIUS * 0.45), style.DARK, "shaft"))
    # The auger's flights: tilted blades round the shaft, so it reads as turning from above.
    for index in range(16):
        y = -50 - index * 40
        blade = Pos(0, y, 0) * Rot(0, index * 32, 0) * Rot(20, 0, 0) * Box(BIT_RADIUS * 2, 18, 80)
        pieces.append(paint(blade, style.HULL, "flight"))
    # The cutting head.
    head = Pos(0, shaft_end, 0) * Rot(90, 0, 0) * Cone(BIT_RADIUS, 20, 200, align=MIN_Z)
    pieces.append(paint(head, style.PEACH, "head"))
    return Compound(children=pieces, label="rig_bit")
