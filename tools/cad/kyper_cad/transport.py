"""The evac transport (PLAN §6.5): a heavy freighter that flies along +Y, and its docking arms.

It stays inside the sim's collider, a 5 × 14 m rectangle (`TransportConfig::half_size`),
and fills most of it. The game looks at it from above, so it is designed for the top view,
as one bold shape: a forked armoured prow, six cargo containers along the flanks, a narrow
waist with the warp ring round its glowing core, and two long engine nacelles that hold
the berth between them, open to the rear. Everything about docking points there: the lamps
running into the berth, the hazard bands round the nacelles' ends and the winch's lit ring.

The docking arms are two models the client moves (`kyper_client/src/docking.rs`), built like
the ships' clamp arms (`clamp.py`): each part lies along +Y from its joint at the origin, and the
client mirrors a pair for the other side. Their shoulders ride on the rails along the
nacelles (`RAIL_X`).
"""

import math

from build123d import Axis, Box, Compound, Cylinder, Polygon, Pos, Rot, Sphere, Vector, chamfer, extrude

from . import parts, style
from .common import MIN_Z, beacon, block, bolts, cylinder_x, cylinder_y, disc, grille, hazard_strip, mirrored, paint, pipe_run, place, ring, rod, rounded_box, slab, ticks

HALF_WIDTH = 2500
HALF_LENGTH = 7000
DECK = 500  # top of the spine

# Sections, nose to tail.
HEAD_REAR = 5300
CARGO_FRONT = 5300
CARGO_REAR = 1990
CORE_Y = 250
CORE_RADIUS = 1500
NACELLE_FRONT = -1150
BERTH_WALL = -4350  # the front end of the berth
NACELLE_REAR = -6780
BERTH_HALF_WIDTH = 1380
NACELLE_TOP = 520
RAIL_X = 1760


def both_sides(outline, z0, z1, bevel, material, label):
    """A slab and its mirror image on the other side."""
    return [paint(slab(points, z0, z1, bevel), material, label) for points in (outline, mirrored(outline))]


def _prow():
    """A forked prow of armour plates in steps, a long sensor lying in the fork. Nobody is aboard
    (PLAN §1), so it has no bridge."""
    pieces = []
    # The body under it all, then a prong on either side.
    keel = [(-2300, HEAD_REAR), (2300, HEAD_REAR), (2300, 5750), (1500, 6500), (-1500, 6500), (-2300, 5750)]
    pieces.append(paint(slab(keel, -700, 420, 120), style.DARK, "prow_body"))
    prong = [(420, 5380), (2460, 5380), (2460, 5820), (1420, 6960), (640, 6960), (420, 6500)]
    pieces += both_sides(prong, -450, 760, 130, style.HULL, "prong")
    # Pale armour on top, split by a dark groove, its edge following the prong's.
    pieces += both_sides([(1080, 5520), (2260, 5520), (2260, 5760), (1080, 6560)], 740, 930, 60, style.PLATE, "prow_armour")
    pieces += both_sides([(560, 5520), (980, 5520), (980, 6620), (780, 6800), (560, 6440)], 740, 930, 60, style.PLATE, "prow_armour")
    pieces += both_sides([(2260, 5870), (2380, 5870), (1420, 6900), (1300, 6900)], 740, 800, 10, style.PEACH, "prow_edge")
    for side in (-1, 1):
        pieces += grille(side * 1700, 5690, 930, 520, 220, 6)
        pieces += bolts([(side * x, y) for x, y in ((1160, 5600), (2180, 5600), (1160, 6420), (640, 5600), (900, 5600))], 930, 26, 16)
        pieces.append(block(side * 1010, 6900, 100, 420, 110, 160, style.LENS, "headlight"))
        nav = style.NAV_RED if side < 0 else style.NAV_GREEN
        pieces += beacon((side * 2260, 5620, 930), nav, 110)
    # The sensor: a barrel with cooling bands, its lens looking out of the fork.
    pieces.append(cylinder_y(0, 5350, 6520, 430, 270, style.PANEL, "sensor"))
    for y in (5550, 5800, 6050):
        pieces.append(cylinder_y(0, y - 45, y + 45, 430, 310, style.COPPER, "sensor_band"))
    pieces.append(cylinder_y(0, 6330, 6560, 430, 330, style.DARK, "sensor_hood"))
    pieces.append(cylinder_y(0, 6540, 6575, 430, 250, style.GLASS, "sensor_lens"))
    pieces.append(block(0, 6280, 690, 90, 90, 50, style.GLOW, "sensor_status"))
    # Whip aerials beside it.
    for x in (-360, 360):
        pieces.append(paint(rod((x, 5480, 700), (x, 5480, 1500), 22), style.DARK, "aerial"))
    return pieces


def _spine():
    """The keel under everything, and what runs along it past the containers."""
    keel = Pos(0, (BERTH_WALL + HEAD_REAR) / 2, -450) * Box(900, HEAD_REAR - BERTH_WALL, 600, align=MIN_Z)
    pieces = [paint(chamfer(keel.edges().filter_by(Axis.Y), 80), style.DARK, "keel")]
    for side in (-1, 1):
        pieces.append(cylinder_y(side * 720, CARGO_REAR - 300, CARGO_FRONT, DECK + 50, 60, style.COPPER, "coolant_main"))
        pieces += ticks(side * 560, CARGO_REAR + 100, CARGO_FRONT - 100, DECK, 30, side=-side, length=60)
    # A walkway of plates down the middle, with a line of light in it.
    for y in range(CARGO_REAR + 180, CARGO_FRONT - 200, 420):
        pieces.append(block(0, y + 170, DECK, 640, 360, 50, style.PLATE, "spine_plate", 16))
    pieces.append(block(0, (CARGO_FRONT + CARGO_REAR) / 2, DECK + 40, 70, CARGO_FRONT - CARGO_REAR - 300, 30, style.GLOW, "spine_light"))
    return pieces


CONTAINER_MATERIALS = [style.PEACH, style.HULL, style.TEAL, style.PANEL, style.HULL, style.PEACH]

# The cargo containers, two a row along the flanks, so shots from the side strike them.
# They fill front to back, a pair at a time, left then right, like the ship's pods; the
# sim's hit zones (`TransportConfig::containers`) are these footprints.
CONTAINER_ROWS = [4750, 3650, 2550]
CONTAINER_INBOARD = 900
CONTAINER_LENGTH = 1000


def _container(index, side, y):
    width, height, length = HALF_WIDTH - CONTAINER_INBOARD, 1300, CONTAINER_LENGTH
    x = side * (CONTAINER_INBOARD + HALF_WIDTH) / 2
    box = Pos(x, y, DECK - height) * rounded_box(width, length, height, 30, top_chamfer=25)
    pieces = [paint(box, CONTAINER_MATERIALS[index], "container")]
    roof = DECK
    for dy in (-330, 330):
        pieces.append(paint(Pos(x, y + dy, roof) * Box(width - 220, 50, 24, align=MIN_Z), style.DARK, "roof_rib"))
    for cx in (-1, 1):
        for cy in (-1, 1):
            casting = Pos(x + cx * (width / 2 - 60), y + cy * (length / 2 - 60), roof) * Box(110, 110, 40, align=MIN_Z)
            pieces.append(paint(casting, style.DARK, "casting"))
    # The window across the roof, and the fill strip lying in it, which the client grows
    # from the inboard end as the container fills.
    for dy in range(-240, 241, 80):
        pieces.append(paint(Pos(side * (HALF_WIDTH - 6), y + dy, DECK - 620) * Box(24, 34, 900), style.DARK, "corrugation"))
    for dy in (-425, 425):
        pieces += hazard_strip(x, y + dy, roof, 640, 44, 10)
    window_length = width - 360
    for i in range(11):
        mark = 60 if i % 5 == 0 else 34
        pieces.append(block(x - window_length / 2 + i * window_length / 10, y + 176 + mark / 2, roof, 12, mark, 8, style.MARK, "graduation"))
    pieces.append(paint(Pos(x, y, roof) * Box(window_length + 40, 300, 20, align=MIN_Z), style.GLASS, "cargo_window"))
    pieces.append(paint(Pos(x, y, roof + 8) * Box(window_length, 220, 16, align=MIN_Z), style.CARGO[index], f"cargo_fill_{index}"))
    pieces.append(paint(_breach(x, y, width, length, roof + 50, side), style.BREACH[index], f"breach_{index}"))
    return pieces


def _breach(x, y, width, length, z, side):
    """The torn-open roof of a breached container, hidden until it is shot open: a scorched,
    jagged hole over most of the roof, its tears reaching outboard where the shot came in."""
    rx, ry = width / 2 - 90, length / 2 - 90
    points = []
    for i in range(14):
        angle = math.tau * i / 14
        reach = 1.0 if i % 2 == 0 else 0.62 + 0.08 * (i % 3)
        px, py = math.cos(angle) * rx * reach, math.sin(angle) * ry * reach
        points.append((x + side * px, y + py))
    return Pos(0, 0, z) * extrude(Polygon(*points, align=None), 14)


def _cargo():
    pieces = []
    platform = Pos(0, (CARGO_FRONT + CARGO_REAR) / 2, DECK - 160) * Box(1100, CARGO_FRONT - CARGO_REAR, 160, align=MIN_Z)
    pieces.append(paint(platform, style.PANEL, "cargo_spine"))
    for row, y in enumerate(CONTAINER_ROWS):
        for side_index, side in enumerate((-1, 1)):
            pieces += _container(row * 2 + side_index, side, y)
    # Gantries between and around the rows, holding the containers.
    gaps = [CONTAINER_ROWS[0] + CONTAINER_LENGTH / 2 + 60]
    gaps += [(a + b) / 2 for a, b in zip(CONTAINER_ROWS, CONTAINER_ROWS[1:])]
    gaps += [CONTAINER_ROWS[-1] - CONTAINER_LENGTH / 2 - 60]
    for y in gaps:
        pieces.append(paint(Pos(0, y, DECK - 300) * Box(2 * HALF_WIDTH - 200, 100, 380, align=MIN_Z), style.DARK, "gantry"))
    for y in gaps[1:-1]:
        pieces += beacon((-HALF_WIDTH + 250, y, DECK + 80), style.NAV_RED, 120)
        pieces += beacon((HALF_WIDTH - 250, y, DECK + 80), style.NAV_GREEN, 120)
    return pieces


def _core():
    """The waist: the warp ring, eight coils round a glowing core, slung between two swept
    radiator wings."""
    pieces = []
    at = Pos(0, CORE_Y, 0)
    pieces.append(paint(at * Cylinder(CORE_RADIUS - 120, 700, align=MIN_Z).translate((0, 0, -350)), style.DARK, "core_well"))
    # The wings, before and behind the ring's widest point.
    wing = [(1150, 1500), (2440, 850), (2440, -420), (1150, -950)]
    pieces += both_sides(wing, -80, 120, 40, style.PANEL, "wing")
    pieces += both_sides([(2390, 840), (2490, 790), (2490, -430), (2390, -390)], -160, 240, 20, style.PEACH, "wing_edge")
    for side in (-1, 1):
        for i in range(8):
            x = 1330 + i * 145
            y0, y1 = -800 + i * 48, 1330 - i * 66
            pieces.append(block(side * x, (y0 + y1) / 2, 120, 90, y1 - y0, 50, style.PLATE, "wing_slat"))
    pieces.append(paint(at * ring(CORE_RADIUS - 60, CORE_RADIUS - 420, 420, 60), style.PANEL, "warp_ring"))
    for i in range(8):
        turn = at * Rot(0, 0, 22.5 + i * 45)
        coil = Pos(CORE_RADIUS - 240, 0, 0) * Box(560, 620, 640, align=MIN_Z)
        pieces.append(paint(turn * chamfer(coil.faces().sort_by(Axis.Z)[-1].edges(), 90), style.HULL if i % 2 else style.PLATE, "warp_coil"))
        pieces.append(paint(turn * Pos(CORE_RADIUS - 240, 0, 640) * Box(330, 90, 30, align=MIN_Z), style.GLOW, "coil_light"))
        for dy in (-190, 190):
            pieces.append(paint(turn * Pos(CORE_RADIUS - 240, dy, 630) * Box(420, 60, 34, align=MIN_Z), style.COPPER, "winding"))
    # The core, its light broken up by the struts that hold it.
    pieces.append(paint(at * ring(1000, 860, 90, 350), style.DARK, "core_rim"))
    pieces.append(paint(at * ring(820, 640, 60, 350), style.GLOW, "core_glow"))
    pieces.append(paint(at * ring(640, 330, 150, 350), style.PANEL, "core_iris"))
    for i in range(6):
        pieces.append(paint(at * Rot(0, 0, i * 60) * Pos(640, 0, 350) * Box(760, 110, 180, align=MIN_Z), style.DARK, "core_strut"))
    pieces.append(paint(at * Pos(0, 0, 350) * Cylinder(330, 220, align=MIN_Z), style.HULL, "core_cap"))
    pieces.append(paint(at * Pos(0, 0, 470) * Sphere(210), style.GLOW, "core_eye"))
    # Hazard strips where the ring meets the cargo hold.
    pieces += hazard_strip(0, CARGO_REAR - 130, DECK - 20, 1500, 110, 14)
    return pieces


def _nacelles():
    """Two long engine nacelles in overlapping armour, with the berth between their rear halves."""
    pieces = []
    shoulder = [(560, NACELLE_FRONT - 200), (1500, NACELLE_FRONT), (2250, NACELLE_FRONT), (2470, -1700), (2470, BERTH_WALL - 100), (560, BERTH_WALL - 100)]
    tail = [(BERTH_HALF_WIDTH, BERTH_WALL + 200), (2470, BERTH_WALL + 200), (2470, -6350), (2300, NACELLE_REAR + 200), (BERTH_HALF_WIDTH + 120, NACELLE_REAR + 200), (BERTH_HALF_WIDTH, -6350)]
    pieces += both_sides(shoulder, -650, NACELLE_TOP - 40, 110, style.DARK, "nacelle")
    pieces += both_sides(tail, -650, NACELLE_TOP - 40, 110, style.DARK, "nacelle")
    # Armour outboard of the rail, plate behind plate, each a little lower than the last.
    spans = [(-1300, -2350), (-2450, -3450), (-3550, -4550), (-4650, -5550)]
    for i, (front, rear) in enumerate(spans):
        slant = 160
        plate = [(2010, front), (2300, front), (2480, front - 220), (2480, rear - slant), (2010, rear)]
        pieces += both_sides(plate, 300, NACELLE_TOP + 180 - i * 30, 50, style.PLATE if i % 2 == 0 else style.HULL, "nacelle_armour")
        if i not in (1, 2):
            continue
        stripe = [(2010, rear + 190), (2480, rear + 30), (2480, rear - 70), (2010, rear + 90)]
        pieces += both_sides(stripe, NACELLE_TOP + 180 - i * 30 - 6, NACELLE_TOP + 188 - i * 30, 0, style.PEACH if i == 1 else style.TEAL, "nacelle_stripe")
    pieces += both_sides([(980, -2450), (1500, -2450), (1500, -2900), (1360, -4330), (980, -4330)], 420, NACELLE_TOP + 40, 50, style.HULL, "nacelle_deck")
    for side in (-1, 1):
        # The rail the arms ride on: a pale track between toothed racks.
        length = NACELLE_FRONT - 1500 - (NACELLE_REAR + 260)
        middle = (NACELLE_FRONT - 1500 + NACELLE_REAR + 260) / 2
        pieces.append(block(side * RAIL_X, middle, NACELLE_TOP - 50, 420, length, 50, style.PANEL, "rail_bed"))
        for dx in (-130, 130):
            pieces.append(block(side * RAIL_X + dx, middle, NACELLE_TOP, 50, length - 60, 60, style.PLATE, "rail"))
        for i in range(int(length / 150)):
            pieces.append(block(side * RAIL_X, middle - length / 2 + 80 + i * 150, NACELLE_TOP, 150, 60, 24, style.DARK, "rack_tooth"))
        # Ahead of the rail: a heat exchanger and pipes to the core.
        pieces += grille(side * 1500, -1850, NACELLE_TOP - 40, 760, 900, 11)
        pieces += [paint(piece, style.COPPER, "pipe") for piece in pipe_run([(side * 820, -900, 420), (side * 820, -1500, 520), (side * 820, -3000, 520), (side * 1150, -3400, 480)], 70)]
        # Hazard bands round the rear end: what to beam.
        pieces += hazard_strip(side * 2240, -5830, NACELLE_TOP - 40, 440, 150, 5)
        pieces += hazard_strip(side * 1930, NACELLE_REAR + 270, NACELLE_TOP - 40, 900, 130, 9)
        nav = style.NAV_RED if side < 0 else style.NAV_GREEN
        pieces += beacon((side * 2260, -6150, NACELLE_TOP - 40), nav, 120)
        # The engines.
        for x in (1660, 2200):
            engine = parts.bell_engine(radius=235, length=560)
            place(engine, (side * x, NACELLE_REAR + 330, -40), Vector(0, -1, 0), Vector(1, 0, 0))
            pieces.append(engine)
            pieces.append(paint(Pos(side * x, NACELLE_REAR + 20, -40) * Rot(90, 0, 0) * Cylinder(150, 60), style.GLOW, "engine_glow"))
    # The waist between the nacelles, up to the berth: tanks under a brace.
    pieces.append(block(0, (NACELLE_FRONT + BERTH_WALL) / 2 - 100, -300, 1240, NACELLE_FRONT - BERTH_WALL - 100, 620, style.PANEL, "waist", 80))
    for y in (-2000, -2950):
        pieces.append(cylinder_x(-430, 430, y, 420, 300, style.HULL, "tank"))
        for x in (-430, 430):
            pieces.append(paint(Pos(x, y, 420) * Sphere(300), style.HULL, "tank_end"))
        pieces.append(cylinder_x(-70, 70, y, 420, 325, style.TEAL, "tank_band"))
    pieces.append(block(0, -2475, 500, 1240, 160, 180, style.DARK, "tank_brace", 30))
    return pieces


def _berth():
    """The open bay between the nacelles: a low deck for the ship to lie over, lamps running
    in along its sides, a padded wall for its nose, and the winch at its mouth."""
    pieces = []
    length = BERTH_WALL + HALF_LENGTH - 60
    middle = (BERTH_WALL - HALF_LENGTH + 60) / 2
    pieces.append(block(0, middle, -640, 2 * BERTH_HALF_WIDTH + 40, length, 160, style.PANEL, "berth_deck"))
    # Chevrons on the deck, pointing in.
    for y in range(-6050, BERTH_WALL - 300, 480):
        for side in (-1, 1):
            chevron = Pos(side * 330, y, -480) * Rot(0, 0, -side * 40) * Box(840, 130, 14, align=MIN_Z)
            pieces.append(paint(chevron, style.PEACH, "berth_chevron"))
    # Lamps down both sides, lit in turn from the mouth inwards.
    for side in (-1, 1):
        pieces.append(block(side * (BERTH_HALF_WIDTH - 90), middle, -480, 180, length, 330, style.DARK, "berth_curb", 30))
        for i in range(12):
            y = -6760 + i * 200
            pieces.append(block(side * (BERTH_HALF_WIDTH - 90), y, -150, 110, 110, 40, style.CHASE[i % len(style.CHASE)], "berth_lamp"))
    # The wall: a dark frame with pads.
    pieces.append(block(0, BERTH_WALL - 60, -500, 2 * BERTH_HALF_WIDTH, 200, 900, style.DARK, "berth_wall", 40))
    pieces += hazard_strip(0, BERTH_WALL - 60, 400, 2400, 120, 16)
    for x in (-800, 0, 800):
        pieces.append(block(x, BERTH_WALL - 200, -200, 420, 130, 420, style.PANEL, "buffer", 40))
    # The winch at the mouth: a drum in a lit ring, flush with the deck so ships pass over it.
    winch = Pos(0, -6560, -480)
    pieces.append(paint(winch * Cylinder(430, 40, align=MIN_Z), style.DARK, "winch_plate"))
    pieces.append(paint(winch * ring(410, 300, 80), style.BEACON, "winch_ring"))
    pieces.append(paint(winch * Cylinder(200, 110, align=MIN_Z), style.HULL, "winch_drum"))
    pieces.append(paint(winch * Cylinder(90, 150, align=MIN_Z), style.PEACH, "winch_eye"))
    # Lit bars across the ends of the nacelles: with the ring, they mark the rear end.
    for side in (-1, 1):
        pieces.append(block(side * 1930, NACELLE_REAR + 430, NACELLE_TOP - 40, 760, 70, 60, style.BEACON, "stern_bar"))
    return pieces


def transport():
    pieces = [*_prow(), *_spine(), *_cargo(), *_core(), *_nacelles(), *_berth()]
    return Compound(children=pieces, label="transport")


UPPER_LENGTH = 2000
FOREARM_LENGTH = 1900
ARM_WIDTH, ARM_HEIGHT = 420, 260


def _arm_beam(y0, y1, width0, width1, label):
    """A tapering box beam, bevelled broadly so it catches the low star, with a dark web let
    into its top."""
    outline = [(-width0 / 2, y0), (width0 / 2, y0), (width1 / 2, y1), (-width1 / 2, y1)]
    beam = paint(slab(outline, -ARM_HEIGHT / 2, ARM_HEIGHT / 2, 90), style.CLAMP, label)
    middle, length = (y0 + y1) / 2, (y1 - y0) * 0.62
    return [beam, block(0, middle, ARM_HEIGHT / 2, min(width0, width1) * 0.34, length, 14, style.DARK, "web")]


def _arm_joint(y, radius, label):
    half = ARM_HEIGHT / 2
    return [
        disc(0, y, -half - 30, radius, ARM_HEIGHT + 60, style.DARK, label, 20),
        disc(0, y, half + 30, radius * 0.7, 50, style.PEACH, "pivot", 12),
        disc(0, y, half + 80, radius * 0.3, 16, style.DARK, "pivot_bolt"),
    ]


def docking_upper_arm():
    """From the carriage on the rail to the elbow, with the ram that drives it."""
    pieces = _arm_beam(120, UPPER_LENGTH - 120, ARM_WIDTH * 1.15, ARM_WIDTH, "upper_arm")
    pieces += _arm_joint(0, 330, "shoulder")
    pieces += _arm_joint(UPPER_LENGTH, 270, "elbow")
    pieces.append(cylinder_y(ARM_WIDTH / 2 + 60, 380, 1100, 40, 75, style.PANEL, "ram"))
    pieces.append(cylinder_y(ARM_WIDTH / 2 + 60, 1100, 1700, 40, 40, style.PLATE, "ram_rod"))
    pieces.append(cylinder_y(-ARM_WIDTH / 2 - 60, 380, 1100, 40, 75, style.PANEL, "ram"))
    pieces.append(cylinder_y(-ARM_WIDTH / 2 - 60, 1100, 1700, 40, 40, style.PLATE, "ram_rod"))
    pieces.append(block(0, 420, -ARM_HEIGHT / 2 - 6, ARM_WIDTH + 30, 110, ARM_HEIGHT + 12, style.HAZARD, "hazard", 40))
    return Compound(children=pieces, label="dock_upper_arm")


def docking_forearm():
    """From the elbow to where its claw grips: three fingers round that point, reaching down
    over the ship's edge."""
    palm = FOREARM_LENGTH - 520
    pieces = _arm_beam(130, palm, ARM_WIDTH, ARM_WIDTH * 0.8, "forearm")
    pieces.append(block(0, palm, -ARM_HEIGHT / 2, 640, 190, ARM_HEIGHT, style.DARK, "palm", 40))
    for x in (-240, 0, 240):
        knuckle = (x, palm + 60, 0)
        bend = (x * 1.35, palm + 330, 20)
        tip = (x * 0.95, FOREARM_LENGTH - 60, -260)
        pieces.append(disc(x, palm, ARM_HEIGHT / 2, 80, 26, style.PEACH, "knuckle", 8))
        pieces.append(paint(rod(knuckle, bend, 88), style.CLAMP, "finger"))
        pieces.append(paint(Pos(*bend) * Sphere(92), style.DARK, "finger_joint"))
        pieces.append(paint(rod(bend, tip, 78), style.CLAMP, "finger"))
        pieces.append(paint(Pos(*tip) * Box(150, 130, 190), style.PEACH, "fingertip"))
    return Compound(children=pieces, label="dock_forearm")
