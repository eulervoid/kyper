"""The mining rig (PLAN §6.4): a drill welded onto an asteroid's vein.

Its collider is a 2.4 × 2.0 m rectangle (`RigConfig::half_size`) with +Y pointing away from
the rock. A deck stands on the rock on braced legs, with a derrick tower over the bit's
guide, a big motor housing behind it, a hopper over the store whose rim glows in the vein's
colour (`lamp.hopper`) around a fill strip (`cargo.0`) that grows with the store, the port
at its side (+X) it pushes full canisters out of, floodlights (`lamp.lens`) on the rock
round the bit, and two rows of running lamps (`lamp.chase.<n>`, lit in turn from the back
towards the rock) along its sides. The client lights it all while it drills.

The beacon is its own model, which the client turns on top of the derrick at
`BEACON_SEAT`: an amber lamp half shrouded, so from above it reads as turning. The bit is
its own model too, an auger along -Y that the client spins and plunges into the rock from
`BIT_SEAT` (scaled up, `RIG_BIT_SCALE`); ships drilling show it too, smaller.
"""

from build123d import Align, Axis, Box, Compound, Cone, Cylinder, Pos, Rot, chamfer

from . import style
from .common import MIN_Z, block, bolts, cylinder_x, cylinder_y, disc, grille, hazard_strip, paint, pipes, ring, rod, rounded_box, ticks

DECK_BOTTOM, DECK_TOP = -200, 60
# Where the bit leaves the guide, on the rock side (the client's `RIG_BIT_SEAT`).
BIT_SEAT = -900
BIT_LENGTH = 900
BIT_RADIUS = 120
# The derrick stands over the guide, its crown at this height.
DERRICK_Y = -480
CROWN_TOP = 1150
# Where the beacon turns, on the crown (the client's `RIG_BEACON_SEAT`).
BEACON_SEAT = (0, DERRICK_Y, CROWN_TOP)
# Running lamps per row, lit in turn (the client's `RIG_CHASE_LAMPS`).
CHASE_LAMPS = len(style.CHASE)


def base():
    pieces = []
    # The deck everything stands on.
    deck = Pos(0, 50, DECK_BOTTOM) * rounded_box(2000, 1500, DECK_TOP - DECK_BOTTOM, 110, top_chamfer=40)
    pieces.append(paint(deck, style.PANEL, "deck"))
    # A hazard band along its rock edge.
    pieces += hazard_strip(0, -632, DECK_TOP, 1820, 70, 26)
    pieces += _plant()
    pieces += _motor()
    pieces += _hopper()
    pieces += _derrick()
    pieces += _legs()
    pieces += _floodlights()
    pieces += _running_lamps()
    # The guide tube the bit runs in, down to the rock.
    pieces.append(paint(rod((0, -300, 0), (0, BIT_SEAT, 0), 230), style.DARK, "guide"))
    pieces.append(paint(rod((0, BIT_SEAT + 50, 0), (0, BIT_SEAT, 0), 280), style.HULL, "guide_collar"))
    # The canister port on the right, where full canisters come out.
    pieces.append(paint(Pos(1090, 200, -220) * Box(180, 700, 440, align=MIN_Z), style.HULL, "port"))
    pieces.append(paint(Pos(1185, 200, -170) * Box(20, 560, 340, align=MIN_Z), style.DARK, "port_hatch"))
    return Compound(children=pieces, label="rig_base")


def _motor():
    """The motor housing at the back left, with its drum and the drive shaft to the derrick."""
    pieces = []
    housing = Pos(-430, 430, DECK_TOP) * rounded_box(900, 700, 360, 90, top_chamfer=60)
    pieces.append(paint(housing, style.HULL, "housing"))
    top = DECK_TOP + 360
    for x in (-760, -100):
        vent = Pos(x, 430, top - 6) * Box(90, 480, 16, align=MIN_Z)
        pieces.append(paint(vent, style.DARK, "vent"))
    drum = Pos(-430, 430, top) * Cylinder(250, 140, align=MIN_Z)
    pieces.append(paint(drum, style.PANEL, "motor"))
    for angle in range(0, 360, 30):
        fin = Pos(-430, 430, top + 140) * Rot(0, 0, angle) * Pos(190, 0, 0) * Box(110, 30, 40, align=MIN_Z)
        pieces.append(paint(fin, style.DARK, "motor_fin"))
    pieces.append(paint(rod((-430, 120, 260), (0, DERRICK_Y + 150, 260), 70), style.DARK, "drive_shaft"))
    return pieces


def _plant():
    """The machinery between the big parts: pumps, a mud tank, lines and walkways."""
    pieces = []
    # Gratings either side of the derrick, with a handrail.
    for side in (-1, 1):
        pieces += grille(side * 610, -330, DECK_TOP, 300, 420, 12)
        for y in (-520, -330, -140):
            pieces.append(paint(rod((side * 780, y, DECK_TOP), (side * 780, y, DECK_TOP + 170), 13), style.HAZARD, "post"))
        pieces.append(cylinder_y(side * 780, -520, -140, DECK_TOP + 170, 14, style.HAZARD, "handrail"))
    # Accumulators in a row in front of the hopper, piped to the drive head.
    for x in (270, 400, 530, 660):
        pieces.append(disc(x, -10, DECK_TOP, 54, 230, style.PLATE, "accumulator", 18))
        pieces.append(paint(Pos(x, -10, 0) * ring(60, 40, 26, DECK_TOP + 90), style.TEAL, "accumulator_band"))
    pieces += pipes([(660, -10, DECK_TOP + 250), (270, -10, DECK_TOP + 250), (110, -400, DECK_TOP + 230)], 24)
    # Feed from the bit's cuttings to the hopper: a screw conveyor in a tube.
    pieces.append(cylinder_y(170, -420, 200, 200, 70, style.HULL, "conveyor"))
    for y in range(-380, 200, 110):
        pieces.append(cylinder_y(170, y, y + 26, 200, 80, style.DARK, "conveyor_flange"))
    # Switchgear and a cable tray behind the motor housing.
    pieces.append(block(-430, 760, DECK_TOP, 560, 90, 150, style.PANEL, "switchgear", 16))
    for x in range(-650, -200, 90):
        pieces.append(block(x, 770, DECK_TOP + 148, 50, 40, 14, style.DARK, "breaker"))
    pieces += pipes([(-180, 760, 120), (60, 760, 120), (60, 560, 120)], 22, style.PEACH)
    pieces += bolts([(x, y) for x in (-820, 820) for y in (-560, 100, 700)], DECK_TOP, 24, 14, style.PLATE)
    return pieces


def _hopper():
    """The hopper at the back right: a window over the store, its rim glowing."""
    pieces = []
    x, y = 450, 430
    hopper = Pos(x, y, DECK_TOP) * rounded_box(700, 700, 240, 60, top_chamfer=50)
    pieces.append(paint(hopper, style.PANEL, "hopper"))
    top = DECK_TOP + 240
    pieces.append(paint(Pos(x, y, top - 10) * Box(560, 560, 24, align=MIN_Z), style.HOPPER, "hopper_rim"))
    pieces.append(paint(Pos(x, y, top) * Box(480, 480, 24, align=MIN_Z), style.GLASS, "hopper_window"))
    pieces.append(paint(Pos(x, y, top + 20) * Box(160, 420, 8, align=MIN_Z), style.CARGO[0], "cargo_fill_0"))
    pieces += ticks(x + 100, y - 210, y + 210, top + 24, 10, side=1, length=34)
    for sx in (-1, 1):
        for sy in (-1, 1):
            pieces.append(block(x + sx * 295, y + sy * 295, top - 6, 90, 90, 44, style.DARK, "hopper_corner", 14))
    return pieces


def _derrick():
    """A lattice tower over the guide, tapering to its crown."""
    pieces = []
    base_half, crown_half = 380, 150
    corners = [(sx, sy) for sx in (-1, 1) for sy in (-1, 1)]
    for sx, sy in corners:
        bottom = (sx * base_half, DERRICK_Y + sy * base_half, DECK_TOP)
        top = (sx * crown_half, DERRICK_Y + sy * crown_half, CROWN_TOP - 120)
        pieces.append(paint(rod(bottom, top, 38), style.HULL, "derrick_post"))
    # Cross bracing on each face, in two bays.
    levels = [DECK_TOP, 500, CROWN_TOP - 120]

    def at(sx, sy, z):
        share = (z - DECK_TOP) / (CROWN_TOP - 120 - DECK_TOP)
        half = base_half + (crown_half - base_half) * share
        return (sx * half, DERRICK_Y + sy * half, z)

    faces = [((-1, -1), (1, -1)), ((1, -1), (1, 1)), ((1, 1), (-1, 1)), ((-1, 1), (-1, -1))]
    for low, high in zip(levels, levels[1:]):
        for a, b in faces:
            pieces.append(paint(rod(at(*a, low), at(*b, high), 18), style.DARK, "derrick_brace"))
            pieces.append(paint(rod(at(*a, high), at(*b, high), 22), style.HULL, "derrick_ring"))
    crown = Pos(0, DERRICK_Y, CROWN_TOP - 140) * Box(420, 420, 140, align=MIN_Z)
    pieces.append(paint(chamfer(crown.edges().filter_by(Axis.Z), 40), style.PANEL, "crown"))
    # A ladder up the back face, and cable from the crown's sheave to the drive head.
    for k in range(9):
        z = DECK_TOP + 80 + k * 100
        half = base_half + (crown_half - base_half) * (z - DECK_TOP) / (CROWN_TOP - 120 - DECK_TOP)
        pieces.append(cylinder_x(-60, 60, DERRICK_Y + half + 14, z, 10, style.HAZARD, "rung"))
    for x in (-36, 36):
        pieces.append(paint(rod((x, DERRICK_Y, 320), (x, DERRICK_Y, CROWN_TOP - 140), 9), style.PLATE, "cable"))
    pieces += hazard_strip(0, DERRICK_Y + 186, CROWN_TOP, 330, 44, 8)
    pieces += hazard_strip(0, DERRICK_Y - 186, CROWN_TOP, 330, 44, 8)
    # The drive head down the middle, over the guide.
    pieces.append(paint(Pos(0, DERRICK_Y, DECK_TOP) * Cylinder(150, 260, align=MIN_Z), style.DARK, "drive_head"))
    return pieces


def _legs():
    """Clamp legs biting into the rock, each braced back to the deck."""
    pieces = []
    for sx in (-1, 1):
        for x in (sx * 640, sx * 1020):
            foot_y = -990
            pieces.append(paint(rod((x * 0.92, -560, -120), (x, foot_y + 40, -120), 55), style.HULL, "leg"))
            pieces.append(paint(rod((x * 0.92, -200, -160), (x, foot_y + 60, -140), 30), style.DARK, "leg_brace"))
            foot = Pos(x, foot_y + 50, -260) * Box(180, 100, 260, align=MIN_Z)
            pieces.append(paint(chamfer(foot.edges().filter_by(Axis.Z), 22), style.DARK, "foot"))
    return pieces


def _floodlights():
    """Work lights on the rock round the bit: two on posts at the deck's front corners,
    two on the derrick."""
    pieces = []
    for x, y, z, post_from in [
        (-800, -720, 340, DECK_TOP),
        (800, -720, 340, DECK_TOP),
        (-260, DERRICK_Y - 300, 780, None),
        (260, DERRICK_Y - 300, 780, None),
    ]:
        if post_from is not None:
            pieces.append(paint(rod((x, y + 60, post_from), (x, y + 60, z), 30), style.DARK, "flood_post"))
        head = Pos(x, y, z) * Rot(-25, 0, 0) * Box(260, 120, 150)
        pieces.append(paint(head, style.DARK, "flood_head"))
        lens = Pos(x, y, z) * Rot(-25, 0, 0) * Pos(0, -62, 0) * Box(220, 12, 110)
        pieces.append(paint(lens, style.LENS, "flood_lens"))
    return pieces


def _running_lamps():
    """Two rows along the deck's sides, numbered from the back, so they chase to the rock."""
    pieces = []
    for x in (-880, 880):
        for index, material in enumerate(style.CHASE):
            y = 720 - index * 240
            pieces.append(paint(Pos(x, y, DECK_TOP) * Cylinder(48, 20, align=MIN_Z), style.DARK, "chase_base"))
            pieces.append(paint(Pos(x, y, DECK_TOP + 20) * Cylinder(36, 30, align=MIN_Z), material, "chase_lamp"))
    return pieces


def beacon():
    """Turns about Z, its origin on the crown: an amber lamp, its back half (-X) behind a
    dark reflector, so from above a bright half sweeps round."""
    radius = 150
    pieces = [
        paint(Cylinder(radius * 1.25, 50, align=MIN_Z), style.DARK, "beacon_base"),
        paint(Pos(0, 0, 50) * Cylinder(radius, 170, align=MIN_Z), style.BEACON, "beacon_lamp"),
    ]
    # A half shell with a lid, round the lamp's back.
    back = Pos(-radius - 40, 0, 0) * Box(radius + 40, 2 * radius + 80, 400, align=(Align.MIN, Align.CENTER, Align.MIN))
    shell = Pos(0, 0, 50) * Cylinder(radius + 25, 200, align=MIN_Z) - Pos(0, 0, 40) * Cylinder(radius + 5, 182, align=MIN_Z)
    pieces.append(paint(shell & back, style.DARK, "beacon_shroud"))
    return Compound(children=pieces, label="rig_beacon")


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
