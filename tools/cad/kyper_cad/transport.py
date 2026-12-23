"""The evac transport (PLAN §6.5): a heavy freighter that flies along +Y.

It stays inside the sim's collider, a 5 × 14 m rectangle (`TransportConfig::half_size`),
and fills most of it, so ships see roughly where the hull is when they dock. The game
looks at it from above, so it is designed for the top view: a hammerhead full of sensors, a round
docking pad with a painted target, six cargo containers along the flanks, spherical tanks, flat radiator wings, and lights.
"""

import math

from build123d import Axis, Box, Compound, Cylinder, Keep, Plane, Polygon, Pos, Rot, Sphere, Vector, chamfer, extrude, fillet, split

from . import parts, style
from .common import MIN_Z, beacon, block, bolts, cross, cylinder_x, cylinder_y, disc, grille, hazard_strip, paint, pipe_run, place, ring, rod, rounded_box, slab, ticks, truss

HALF_WIDTH = 2500
HALF_LENGTH = 7000
DECK = 500  # top of the spine

# Sections, nose to tail.
HEAD_REAR = 5300
CARGO_FRONT = 5300
CARGO_REAR = 1990
DOCK_Y = 400
DOCK_RADIUS = 1900
TANKS_FRONT = -1650
TANKS_REAR = -3650
ENGINE_FRONT = -4150
ENGINE_MOUNT = -6050


def _head():
    """Hammerhead: full width, angled corners, cameras along its front slope, a radome and an
    antenna on its roof and two wing pods. Nobody is aboard (PLAN §1), so it has no bridge."""
    outline = [
        (-1200, HEAD_REAR),
        (1200, HEAD_REAR),
        (2450, 5900),
        (2450, 6500),
        (1500, HALF_LENGTH),
        (-1500, HALF_LENGTH),
        (-2450, 6500),
        (-2450, 5900),
    ]
    head = Pos(0, 0, -800) * extrude(Polygon(*outline, align=None), 1900, dir=(0, 0, 1))
    slope = Vector(0, HALF_LENGTH - 6300, 500 - 1100).normalized()
    head = split(head, bisect_by=Plane(origin=(0, 6300, 1100), z_dir=Vector(0, -slope.Z, slope.Y)), keep=Keep.BOTTOM)
    head = chamfer(head.faces().sort_by(Axis.Z)[0].edges(), 250)
    head = fillet(head.edges().filter_by(Axis.Z), 40)
    for x in (-1250, 1250):
        head -= Pos(x, 5950, 1100) * Box(16, 1300, 24)
    pieces = [paint(head, style.HULL, "head")]
    # Raised instrument block in the middle, cameras in a row on the slope before it.
    instruments = Pos(0, 5900, 1100) * rounded_box(1700, 1000, 300, 80, top_chamfer=50)
    pieces.append(paint(instruments, style.PANEL, "instrument_block"))
    slope_face = Pos(0, 6650, 820) * Rot(-40, 0, 0)
    pieces.append(paint(slope_face * Box(2300, 420, 30), style.PANEL, "camera_mount"))
    for x, radius in ((-900, 110), (-480, 150), (0, 180), (480, 150), (900, 110)):
        pieces.append(paint(slope_face * Pos(x, 0, 10) * Cylinder(radius + 30, 30, align=MIN_Z), style.PLATE, "bezel"))
        pieces.append(paint(slope_face * Pos(x, 0, 10) * Cylinder(radius, 45, align=MIN_Z), style.GLASS, "camera_lens"))
    # On its roof a faceted radome between two flat antennas.
    pieces.append(disc(0, 6060, 1400, 290, 30, style.DARK, "radome_base"))
    radome = [(260 * math.cos(math.tau * i / 8), 6060 + 260 * math.sin(math.tau * i / 8)) for i in range(8)]
    pieces.append(paint(slab(radome, 1420, 1540, 90), style.PLATE, "radome"))
    for side in (-1, 1):
        pieces.append(block(side * 560, 6060, 1400, 400, 480, 30, style.DARK, "antenna_plate", 8))
        for column in (-1, 0, 1):
            for row in (-1.5, -0.5, 0.5, 1.5):
                pieces.append(block(side * 560 + column * 125, 6060 + row * 112, 1425, 90, 80, 18, style.HULL, "antenna_tile"))
    # Wing pods at the hammerhead's ends, with a teal cap and a nav light each.
    for side, light in ((-1, style.NAV_RED), (1, style.NAV_GREEN)):
        pod = Pos(side * 1950, 6200, 1100) * rounded_box(700, 900, 220, 100, top_chamfer=40)
        pieces.append(paint(pod, style.HULL, "wing_pod"))
        pieces.append(paint(Pos(side * 1950, 6200, 1320) * Cylinder(260, 30, align=MIN_Z), style.TEAL, "pod_cap"))
        pieces.append(paint(Pos(side * 2380, 6200, 1100) * Box(120, 300, 100, align=MIN_Z), light, "nav_light"))
    # Bold diagonal stripes across the hammerhead's shoulders.
    for side in (-1, 1):
        for offset in (0, 260):
            stripe = Pos(side * (1500 + offset), 5600, 1100) * Rot(0, 0, side * 40) * Box(130, 900, 8, align=MIN_Z)
            pieces.append(paint(stripe, style.PEACH, "shoulder_stripe"))
    for x in (-700, 700):
        pieces.append(paint(Pos(x, HALF_LENGTH, -150) * Rot(-90, 0, 0) * Cylinder(120, 30, align=MIN_Z), style.LENS, "headlight"))
    mast = parts.lattice_mast(height=700, girth=2.5)
    place(mast, (0, 5550, 1400), Vector(0, 0, 1), Vector(0, 1, 0))
    pieces.append(mast)
    return pieces


def _spine():
    """The keel under everything, and short open trusses between the sections."""
    pieces = []
    keel = Pos(0, (ENGINE_FRONT + HEAD_REAR) / 2, -450) * Box(900, HEAD_REAR - ENGINE_FRONT, 600, align=MIN_Z)
    pieces.append(paint(chamfer(keel.edges().filter_by(Axis.Y), 80), style.DARK, "keel"))
    for y0, y1 in ((TANKS_FRONT, DOCK_Y - DOCK_RADIUS + 100),):
        pieces += [paint(piece, style.HULL, "truss") for piece in truss(y0, y1, 520, 150, DECK, 40, 2)]
    # Runway lights down the middle, leading to the dock.
    for y in range(int(CARGO_REAR) + 150, int(CARGO_FRONT), 300):
        pieces.append(paint(Pos(0, y, DECK) * Box(90, 90, 40, align=MIN_Z), style.LENS, "runway_light"))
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


def _dock():
    """Round docking pad with a painted target, guide lights and four clamp arms."""
    pieces = []
    pad = Pos(0, DOCK_Y, DECK - 250) * Cylinder(DOCK_RADIUS, 250, align=MIN_Z)
    pad = chamfer(pad.faces().sort_by(Axis.Z)[-1].edges(), 60)
    pieces.append(paint(pad, style.PANEL, "pad"))
    target = Pos(0, DOCK_Y, DECK)
    pieces.append(paint(target * ring(DOCK_RADIUS - 150, DOCK_RADIUS - 320, 10), style.TEAL, "target_ring"))
    pieces.append(paint(target * ring(1150, 1000, 10), style.PEACH, "target_ring"))
    pieces.append(paint(target * Cylinder(420, 10, align=MIN_Z), style.DARK, "target_center"))
    for angle in (0, 90):
        pieces.append(paint(target * Rot(0, 0, angle) * Box(700, 70, 14, align=MIN_Z), style.HULL, "target_cross"))
    # Approach chevrons pointing at the centre from the sides.
    for side in (-1, 1):
        for i in range(3):
            x = side * (1350 + i * 200)
            for tilt in (-1, 1):
                chevron = Pos(x, DOCK_Y + tilt * 90, DECK) * Rot(0, 0, side * tilt * 40) * Box(240, 60, 10, align=MIN_Z)
                pieces.append(paint(chevron, style.PEACH, "chevron"))
    for i in range(16):
        angle = math.tau * i / 16
        x, y = (DOCK_RADIUS - 70) * math.cos(angle), DOCK_Y + (DOCK_RADIUS - 70) * math.sin(angle)
        pieces.append(paint(Pos(x, y, DECK) * Cylinder(55, 30, align=MIN_Z), style.LENS, "guide_light"))
    # Clamp arms on the diagonals, folded back towards the rim.
    for angle in (45, 135, 225, 315):
        direction = Vector(math.cos(math.radians(angle)), math.sin(math.radians(angle)), 0)
        root = Vector(0, DOCK_Y, DECK) + direction * (DOCK_RADIUS - 250)
        elbow = Vector(0, DOCK_Y, DECK) + direction * (DOCK_RADIUS - 750) + Vector(0, 0, 350)
        base = Pos(root.X, root.Y, DECK) * Box(300, 300, 200, align=MIN_Z)
        pieces.append(paint(chamfer(base.edges(), 30), style.DARK, "clamp_base"))
        pieces.append(paint(rod((root.X, root.Y, DECK + 200), (elbow.X, elbow.Y, elbow.Z), 70), style.HULL, "clamp_arm"))
        pieces.append(paint(Pos(elbow.X, elbow.Y, elbow.Z) * Rot(0, 0, angle) * Box(260, 200, 140), style.TEAL, "clamp_jaw"))
    return pieces


def _tanks():
    """Four big spheres on top of a cradle, joined by an H of pipes."""
    pieces = []
    radius = 620
    center_z = DECK + 150
    cradle = Pos(0, (TANKS_FRONT + TANKS_REAR) / 2, DECK - 200) * Box(3400, TANKS_FRONT - TANKS_REAR, 200, align=MIN_Z)
    pieces.append(paint(chamfer(cradle.edges().filter_by(Axis.Z), 150), style.PANEL, "cradle"))
    centers = [(x, y) for x in (-1050, 1050) for y in (TANKS_FRONT - 680, TANKS_REAR + 680)]
    for x, y in centers:
        pieces.append(paint(Pos(x, y, center_z) * Sphere(radius), style.HULL, "sphere"))
        pieces.append(paint(Pos(x, y, center_z - 25) * ring(radius + 25, radius - 40, 50), style.TEAL, "equator"))
        pieces.append(paint(Pos(x, y, center_z + radius - 40) * Cylinder(150, 70, align=MIN_Z), style.PANEL, "top_fitting"))
        pieces.append(paint(Pos(x, y, center_z + radius + 30) * Cylinder(70, 20, align=MIN_Z), style.PEACH, "valve_cap"))
    top = center_z + radius + 60
    for x in (-1050, 1050):
        pieces += [paint(piece, style.PEACH, "pipe") for piece in pipe_run([(x, centers[0][1], top), (x, centers[1][1], top)], 45)]
    middle = (centers[0][1] + centers[1][1]) / 2
    pieces += [paint(piece, style.PEACH, "pipe") for piece in pipe_run([(-1050, middle, top), (1050, middle, top)], 45)]
    pieces.append(paint(Pos(0, middle, top) * Box(220, 220, 160), style.DARK, "manifold"))
    return pieces


def _engines():
    pieces = []
    block = Pos(0, (ENGINE_MOUNT + ENGINE_FRONT) / 2, -900) * Box(3000, ENGINE_FRONT - ENGINE_MOUNT, 1800, align=MIN_Z)
    block = chamfer(block.faces().sort_by(Axis.Z)[0].edges(), 250)
    block = chamfer(block.faces().sort_by(Axis.Z)[-1].edges(), 120)
    top = 900
    for x in (-900, 900):
        for i in range(7):
            block -= Pos(x, ENGINE_MOUNT + 250 + i * 110, top) * Box(600, 50, 40)
    pieces.append(paint(block, style.HULL, "engine_block"))
    # Hazard chevrons across the block's front edge.
    for i in range(-5, 6):
        chevron = Pos(i * 260, ENGINE_FRONT - 200, top) * Rot(0, 0, 35) * Box(110, 380, 8, align=MIN_Z)
        pieces.append(paint(chevron, style.PEACH if i % 2 else style.DARK, "hazard"))
    # Reactor hatch: a round cover in the middle of the block.
    reactor = Pos(0, -5250, top) * Cylinder(450, 60, align=MIN_Z)
    pieces.append(paint(chamfer(reactor.faces().sort_by(Axis.Z)[-1].edges(), 20), style.PANEL, "reactor_cover"))
    pieces.append(paint(Pos(0, -5250, top) * ring(470, 380, 80), style.TEAL, "reactor_ring"))
    for i in range(6):
        spoke = Pos(0, -5250, top + 60) * Rot(0, 0, i * 30) * Box(760, 40, 16, align=MIN_Z)
        pieces.append(paint(spoke, style.DARK, "reactor_spoke"))
    # Radiator wings reaching out flat on both sides (a side socket keeps the panel's
    # face up), so their tubes show from above.
    for side in (-1, 1):
        fin = parts.radiator(span=850, chord=1600)
        place(fin, (side * 1500, -5100, 300), Vector(side, 0, 0), Vector(0, side, 0))
        pieces.append(fin)
        light = style.NAV_RED if side < 0 else style.NAV_GREEN
        pieces += beacon((side * 1300, ENGINE_MOUNT + 250, top), light, 170)
        pieces += beacon((side * 1300, ENGINE_FRONT - 550, top), light, 170)
    for x in (-1100, -370, 370, 1100):
        engine = parts.bell_engine(radius=330, length=950)
        place(engine, (x, ENGINE_MOUNT, 0), Vector(0, -1, 0), Vector(1, 0, 0))
        pieces.append(engine)
    return pieces


def _plating():
    """Plates, vents and stencils over the big faces, so the hull reads as tonnes of
    machinery rather than one casting."""
    pieces = []
    for side in (-1, 1):
        # The hammerhead's roof: raised plates with gaps between them, and vents.
        plate = [(side * 980, 5480), (side * 1420, 5650), (side * 1420, 6240), (side * 980, 6240)]
        pieces.append(paint(slab(plate, 1090, 1140, 20), style.PLATE, "head_plate"))
        pieces += grille(side * 1200, 5940, 1140, 300, 420, 7)
        pieces += bolts([(side * x, y) for x, y in ((1040, 5570), (1370, 5700), (1040, 6190), (1370, 6190))], 1138, 24, 14)
        pieces += grille(side * 1950, 5960, 1320, 380, 150, 4)
        # Graduated rulers down the cargo spine, as on a loading gauge.
        pieces += ticks(side * 470, CARGO_REAR + 100, CARGO_FRONT - 100, DECK, 30, side=side, length=60)
        # The pad's outer deck: segment plates, tie-downs, bolts.
        for angle in (12, 78, 102, 168):
            turn = Pos(0, DOCK_Y, DECK) * Rot(0, 0, angle * side)
            pieces.append(paint(turn * Pos(1365, 0, 0) * Box(260, 300, 26, align=MIN_Z), style.HULL, "pad_plate"))
            pieces.append(paint(turn * Pos(1365, 0, 26) * Box(90, 160, 20, align=MIN_Z), style.DARK, "tie_down"))
        # Tank cradle: pumps and manifolds either side.
        pieces.append(block(side * 330, -2050, DECK, 260, 420, 180, style.PANEL, "pump_house", 30))
        pieces += grille(side * 330, -2050, DECK + 180, 180, 300, 6)
        pieces.append(disc(side * 330, -3250, DECK, 170, 220, style.HULL, "expansion_tank", 40))
        pieces.append(cylinder_y(side * 1950, TANKS_REAR + 100, TANKS_FRONT - 100, DECK - 60, 70, style.COPPER, "fuel_main"))
        for y in (-3400, -2650, -1900):
            pieces.append(cylinder_y(side * 1950, y - 40, y + 40, DECK - 60, 100, style.DARK, "main_flange"))
        # Engine block: armour strakes and a heat exchanger.
        strake = [(side * 560, -5900), (side * 1180, -5900), (side * 1180, -5820), (side * 560, -5820)]
        pieces.append(paint(slab(strake, 900, 960, 14), style.PLATE, "strake"))
        pieces += grille(side * 1000, -4720, 900, 480, 300, 8)
        pieces += bolts([(side * 1390, y) for y in range(-5700, -4300, 200)], 900, 26, 16, style.PANEL)
        # A cable run past the containers.
        pieces.append(cylinder_y(side * 800, CARGO_REAR, CARGO_FRONT, DECK + 40, 42, style.DARK, "cable_run"))
    for x in (-1050, 1050):
        for y in (DOCK_Y - 720, DOCK_Y + 720):
            pieces += cross(x, y, DECK + 2, 240, 26)
    pieces += hazard_strip(0, HEAD_REAR - 40, DECK, 760, 90, 12)
    pieces += hazard_strip(0, CARGO_REAR + 40, DECK, 760, 90, 12)
    # A sensor bar over the instrument block.
    pieces.append(cylinder_x(-620, 620, 5620, 1470, 46, style.DARK, "sensor_bar"))
    for x in (-620, -210, 210, 620):
        pieces.append(block(x, 5620, 1400, 130, 150, 130, style.PLATE, "sensor_head", 24))
        pieces.append(block(x, 5700, 1430, 80, 20, 70, style.GLASS, "sensor_lens"))
    return pieces


def transport():
    pieces = [*_spine(), *_head(), *_cargo(), *_dock(), *_tanks(), *_engines(), *_plating()]
    return Compound(children=pieces, label="transport")
