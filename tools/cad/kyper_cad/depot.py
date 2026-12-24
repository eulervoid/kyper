"""The canister depot (PLAN §6.4) and its collector drones.

The depot's collider is a 1.0 × 5.2 m rectangle (`DepotConfig::body`) with +Y pointing away
from the rock: a pylon that stands on the rock on braced legs. Four cradles cross it, each with
a clamp at either end that holds a canister lying outwards (`BERTHS_Y`, the sim's
`DepotConfig::berth_pose`), with winch drums between them that draw the canisters in. Running
lamps (`lamp.chase.<n>`) lead down the pylon from the tip to the rock, which the client lights
while a collector is out; the lamps on the cradles (`lamp.lens`) burn while it works. The
collectors wait side by side off the tip.

A collector is a tug like the scavengers', but clean and teal, with a cradle for a canister's
end in front and a lift fan on either side.
"""

from build123d import Axis, Box, Compound, Cylinder, Pos, Rot, chamfer

from . import style
from .common import MIN_Z, block, cylinder_x, cylinder_y, disc, hazard_strip, paint, pipes, ring, rod, rounded_box, slab

HALF_WIDTH, HALF_LENGTH = 500, 2600
# The sim's `first_berth` and `berth_spacing`.
BERTHS_Y = [-1100 + 1050 * n for n in range(4)]
SPINE_BOTTOM, SPINE_TOP = -160, 180


def depot():
    pieces = []
    # The spine: a box girder between two rails.
    pieces.append(block(0, 150, SPINE_BOTTOM, 420, 4500, SPINE_TOP - SPINE_BOTTOM, style.PANEL, "spine", 40))
    for x in (-270, 270):
        pieces.append(paint(rod((x, -2080, 60), (x, 2420, 60), 62), style.HULL, "rail"))
    pieces += _legs()
    for y in BERTHS_Y:
        pieces += _cradle(y)
    for low, high in zip(BERTHS_Y, BERTHS_Y[1:]):
        pieces += _winch((low + high) / 2)
    pieces += _running_lamps()
    pieces += _tip()
    return Compound(children=pieces, label="depot")


def _legs():
    """Clamp legs biting into the rock, and the plant between them."""
    pieces = [block(0, -1980, SPINE_BOTTOM - 20, 760, 420, 420, style.HULL, "plinth", 50)]
    pieces += hazard_strip(0, -2150, 382, 640, 60, 10)
    pieces.append(disc(-190, -1920, 380, 120, 60, style.DARK, "vent", 12))
    pieces.append(disc(190, -1920, 380, 120, 60, style.DARK, "vent", 12))
    for side in (-1, 1):
        for x in (side * 170, side * 400):
            pieces.append(paint(rod((x * 0.8, -2100, 60), (x, -2520, -60), 50), style.HULL, "leg"))
            foot = Pos(x, -2550, -200) * Box(170, 90, 260, align=MIN_Z)
            pieces.append(paint(chamfer(foot.edges().filter_by(Axis.Z), 20), style.DARK, "foot"))
        pieces.append(paint(rod((side * 270, -1800, 120), (side * 430, -2440, -40), 28), style.DARK, "leg_brace"))
    return pieces


def _cradle(y):
    """A beam across the pylon with a pair of clamp jaws and a lamp at either end."""
    pieces = [block(0, y, SPINE_TOP - 40, 840, 300, 150, style.PLATE, "cradle", 30)]
    top = SPINE_TOP + 110
    pieces.append(block(0, y, top, 300, 200, 26, style.TEAL, "cradle_plate", 8))
    for side in (-1, 1):
        # The pad a canister's foot rests against.
        pieces.append(block(side * 455, y, -150, 70, 420, 420, style.DARK, "pad", 14))
        for end in (-1, 1):
            jaw = [(side * 330, y + end * 130), (side * 495, y + end * 330), (side * 495, y + end * 420), (side * 400, y + end * 420), (side * 250, y + end * 210)]
            pieces.append(paint(slab(jaw, 60, 200, 20), style.PEACH, "jaw"))
            pieces.append(disc(side * 330, y + end * 190, 200, 38, 20, style.DARK, "jaw_pivot"))
        pieces.append(disc(side * 330, y, top - 4, 66, 20, style.DARK, "lamp_base"))
        pieces.append(disc(side * 330, y, top + 14, 48, 26, style.LENS, "lamp"))
    return pieces


def _winch(y):
    """A drum across the spine with its cable leading out either side."""
    pieces = [cylinder_x(-200, 200, y, SPINE_TOP + 60, 105, style.DARK, "drum")]
    for x in (-210, -70, 70, 210):
        pieces.append(cylinder_x(x - 14, x + 14, y, SPINE_TOP + 60, 135, style.HULL, "flange"))
    pieces += pipes([(-270, y + 170, 130), (0, y + 170, SPINE_TOP + 20), (270, y + 170, 130)], 20, style.COPPER)
    return pieces


def _running_lamps():
    """Down the left rail and the right, numbered from the tip."""
    pieces = []
    for x in (-270, 270):
        for index, material in enumerate(style.CHASE):
            y = 1850 - index * 700
            pieces.append(paint(Pos(x, y, 115) * Cylinder(62, 22, align=MIN_Z), style.DARK, "chase_base"))
            pieces.append(paint(Pos(x, y, 137) * Cylinder(48, 30, align=MIN_Z), material, "chase_lamp"))
    return pieces


def _tip():
    """The head the collectors wait at: a data mast between charging arms."""
    pieces = [paint(Pos(0, 2440, -140) * rounded_box(700, 280, 300, 60, top_chamfer=30), style.HULL, "head")]
    pieces += hazard_strip(0, 2500, 160, 600, 60, 10)
    for x in (-380, 0, 380):
        pieces.append(cylinder_y(x, 2460, 2590, 0, 55, style.COPPER, "charger"))
    pieces.append(paint(rod((0, 2400, 160), (0, 2400, 620), 26), style.PLATE, "mast"))
    pieces.append(paint(Pos(0, 2400, 560) * ring(130, 96, 30), style.DARK, "aerial"))
    return pieces


COLLECTOR_RADIUS = 500


def collector():
    r = COLLECTOR_RADIUS
    hull = [(-r * 0.4, -r * 0.8), (r * 0.4, -r * 0.8), (r * 0.52, -r * 0.3), (r * 0.4, r * 0.42), (-r * 0.4, r * 0.42), (-r * 0.52, -r * 0.3)]
    pieces = [paint(slab(hull, -r * 0.36, r * 0.36, 50), style.TEAL, "hull")]
    pieces.append(block(0, -r * 0.3, r * 0.34, r * 0.42, r * 0.6, 70, style.PLATE, "back", 20))
    pieces.append(block(0, -r * 0.3, r * 0.34 + 66, r * 0.1, r * 0.5, 12, style.MARK, "stripe"))
    pieces.append(paint(Pos(0, r * 0.5, 0) * ring(r * 0.34, r * 0.26, 60, r * 0.34), style.DARK, "emitter_ring"))
    for side in (-1, 1):
        x = side * r * 0.72
        # A fan in its duct.
        pieces.append(paint(Pos(x, -r * 0.2, -70) * ring(r * 0.3, r * 0.23, 150), style.HULL, "duct"))
        pieces.append(disc(x, -r * 0.2, -40, r * 0.08, 90, style.DARK, "hub"))
        for blade in range(4):
            pieces.append(paint(Pos(x, -r * 0.2, 10) * Rot(0, 0, blade * 45) * Box(r * 0.44, 22, 12), style.DARK, "blade"))
        # The cradle: two arms that take a canister's end between them.
        arm = [(side * r * 0.34, r * 0.3), (side * r * 0.56, r * 0.42), (side * r * 0.86, r * 0.86), (side * r * 0.8, r * 1.12), (side * r * 0.66, r * 1.08), (side * r * 0.64, r * 0.84), (side * r * 0.36, r * 0.54)]
        pieces.append(paint(slab(arm, -70, 70, 16), style.PEACH, "arm"))
        pieces.append(cylinder_y(side * r * 0.22, -r * 0.94, -r * 0.7, 0, r * 0.14, style.DARK, "motor"))
        pieces.append(cylinder_y(side * r * 0.22, -r * 0.97, -r * 0.92, 0, r * 0.1, style.GLOW, "motor_glow"))
    return Compound(children=pieces, label="collector")
