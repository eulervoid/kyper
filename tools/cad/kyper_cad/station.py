"""The base station (PLAN §12.4) as it starts: the *Outpost*, seen behind the base station screen.

A small core with one dock, patched together from what there was. Unlike everything else out
there it is lived in, so it has windows, a few of them lit. It stands along +Z and turns about
that axis in the game, so it is designed to be seen from the side, all the way round, at about
15 pixels a metre: from the top a mast, the control room, the habitat with the dock's gantry on
its side, tanks round a bare truss, radiators, and the reactor as far from the crew as it gets.

The station grows by models of their own, put on its `mounts()`. Each is a node of the exported
model under its name (`mount.*`), with its origin where the module's flange goes, +Z out of the
station and, on all but the berth, +Y up along the station's axis.
"""

import math

from build123d import Axis, Box, Compound, Cylinder, Location, Plane, Polygon, Pos, RegularPolygon, Rot, Sphere, Vector, chamfer, extrude, revolve

from . import parts, style
from .common import MIN_Z, beacon, block, bolts, cross, disc, face_frame, grille, hazard_strip, hose, paint, pipes, place, ring, rod, ticks, truss

# The habitat: eight faces, the first towards +X, each `FACE_WIDTH` wide.
FACES = 8
HABITAT_APOTHEM = 3300
HABITAT_HALF_HEIGHT = 4200
FACE_WIDTH = 2 * HABITAT_APOTHEM * math.tan(math.pi / FACES)
PLATE_THICKNESS = 170
SKIN = HABITAT_APOTHEM + PLATE_THICKNESS

DOCK_FACE = 0
# What is made at the station gets a fabricator each, on the faces the dock leaves free.
FABRICATOR_FACES = {"ship_parts": 2, "weapons": 4, "equipment": 6}
ARM_FACES = {"1": 3, "2": 5}

COLLAR_REACH = SKIN + 900  # how far out the fabricators' flanges are
ARM_REACH = 8000
ARM_Z = -2750

GANTRY = 5500  # how far out the dock's gantry stands
BERTH = 6500  # and the pads a ship lies against
BERTH_HALF_WIDTH = 1500
BERTH_HALF_LENGTH = 4300

SPINE_TOP, SPINE_BOTTOM = -5300, -15400
SPINE_HALF_WIDTH = 950


def _prism(apothem, z0, z1, material, label, bevel=0.0, sides=FACES):
    """An upright prism whose first side faces +X, bevelled at both ends."""
    outline = RegularPolygon(apothem, sides, major_radius=False, rotation=180 / sides)
    body = Pos(0, 0, z0) * extrude(outline, amount=z1 - z0)
    if bevel:
        ends = body.faces().sort_by(Axis.Z)
        body = chamfer(ends[0].edges() + ends[-1].edges(), bevel)
    return paint(body, material, label)


def _side(angle, reach, z=0.0):
    """The frame of something built flat on the station's side at `angle` (degrees), `reach`
    out: +X to the left as seen from the axis, +Y up, +Z outwards."""
    turn = math.radians(angle)
    outwards = Vector(math.cos(turn), math.sin(turn), 0)
    left = Vector(-math.sin(turn), math.cos(turn), 0)
    return face_frame(outwards * reach + Vector(0, 0, z), outwards, left)


def _on(frame, pieces):
    """`pieces`, built flat, put on `frame`."""
    for piece in pieces:
        piece.location = frame * piece.location
    return pieces


def _on_face(face, pieces, reach=SKIN, z=0.0):
    return _on(_side(face * 360 / FACES, reach, z), pieces)


def _window(x, y, width, height, lit, bars=1):
    """A pane in a raised frame, split by `bars` upright bars."""
    pane = style.WINDOW if lit else style.GLASS
    pieces = [
        block(x, y, 0, width + 220, height + 220, 70, style.DARK, "window_frame", 25),
        block(x, y, 70, width, height, 16, pane, "window"),
    ]
    for i in range(bars):
        pieces.append(block(x + ((i + 1) / (bars + 1) - 0.5) * width, y, 70, 60, height, 40, style.DARK, "window_bar"))
    # An eyebrow, so the window has a shadow of its own.
    pieces.append(block(x, y + height / 2 + 150, 0, width + 260, 70, 210, style.PLATE, "window_hood"))
    return pieces


# --- The habitat ---------------------------------------------------------------------------

# The armour of each face, from the lower tier up: what was at hand. `None` leaves the plate off.
TIERS = [(-4000, -1500), (-1380, 1380), (1500, 4000)]
ARMOUR = [
    [style.PLATE, style.HULL, style.PLATE],
    [style.HULL, style.PLATE, style.BLEACHED_PLATE],
    [style.PLATE, style.PANEL, style.TEAL],
    [None, style.HULL, style.PLATE],
    [style.PRIMER, style.PANEL, style.HULL],
    [style.HULL, style.PLATE, None],
    [style.PLATE, style.PANEL, style.PEACH],
    [style.BLEACHED_PLATE, style.HULL, style.PLATE],
]
# The windows of the faces between the mounts: x, y, width, height, whether somebody is in.
WINDOWS = {
    1: [(-560, 2750, 640, 720, True), (560, 2750, 640, 720, False), (0, 100, 1500, 760, True)],
    3: [(0, 2750, 1500, 720, True), (-560, 100, 640, 720, False), (560, 100, 640, 720, False)],
    5: [(0, 100, 1500, 760, False), (0, -2750, 640, 640, True)],
    7: [(-560, 2750, 640, 720, False), (560, 2750, 640, 720, True), (-560, 100, 640, 720, True), (560, 100, 640, 720, False)],
}


def _open_bay(low, high):
    """Where a plate is missing: foil, pipes and wiring."""
    middle, height = (low + high) / 2, high - low
    pieces = [block(0, middle, -PLATE_THICKNESS, FACE_WIDTH - 420, height - 180, 40, style.FOIL, "insulation", 15)]
    for x in (-800, -480, 700):
        pieces += pipes([(x, low + 60, -40), (x, middle - 200, -40), (x + 180, middle + 100, -40), (x + 180, high - 60, -40)], 60)
    pieces.append(block(180, middle + 250, -130, 460, 820, 220, style.PANEL, "junction_box", 30))
    pieces.append(block(180, middle + 480, 90, 90, 90, 30, style.GLOW, "junction_status"))
    return pieces


def _habitat():
    pieces = [_prism(HABITAT_APOTHEM, -HABITAT_HALF_HEIGHT, HABITAT_HALF_HEIGHT, style.DARK, "habitat", 260)]
    for face, plates in enumerate(ARMOUR):
        armour = []
        for (low, high), material in zip(TIERS, plates):
            middle, height = (low + high) / 2, high - low
            if material is None:
                armour += _open_bay(low, high)
                continue
            armour.append(block(0, middle, -PLATE_THICKNESS, FACE_WIDTH - 130, height, PLATE_THICKNESS, material, "armour", 60))
            corners = [(x, y) for x in (-1130, 1130) for y in (low + 170, high - 170)]
            armour += bolts(corners, 0, 50, 30)
        pieces += _on_face(face, armour)
        # A rib over each corner of the habitat.
        corner = _side((face + 0.5) * 360 / FACES, HABITAT_APOTHEM / math.cos(math.pi / FACES) - 60)
        pieces += _on(corner, [block(0, 0, 0, 230, 2 * HABITAT_HALF_HEIGHT - 700, 170, style.PANEL, "rib", 50)])
    for face, windows in WINDOWS.items():
        pieces += _on_face(face, [piece for x, y, width, height, lit in windows for piece in _window(x, y, width, height, lit, bars=2 if width > 1000 else 0)])
    # Patches: odd plates bolted over the armour, one held on by its corners only.
    for face, x, y, width, height, turn, material in [
        (1, 620, -2300, 980, 760, 4, style.BLEACHED_ORANGE),
        (4, -500, 3050, 1100, 820, -3, style.BLEACHED_PLATE),
        (7, -420, -2900, 1240, 700, 2, style.TEAL),
        (5, -640, -2050, 760, 900, 0, style.PRIMER),
        (2, 480, -3200, 900, 620, -5, style.PANEL),
    ]:
        patch = [block(0, 0, 0, width, height, 50, material, "patch", 15)]
        patch += bolts([(sx * (width / 2 - 90), sy * (height / 2 - 90)) for sx in (-1, 1) for sy in (-1, 1)], 50, 36, 24)
        pieces += _on_face(face, _on(Pos(x, y, 0) * Rot(0, 0, turn), patch))
    # What is bolted on besides: vents, a scale, hazard bands, handrails.
    pieces += _on_face(1, grille(-620, -2850, 0, 900, 1300, 8))
    pieces += _on_face(5, grille(-420, -3250, 0, 1400, 700, 7, along_y=True))
    pieces += _on_face(7, ticks(1180, -900, 900, 0, 20, side=-1, length=70))
    pieces += _on_face(4, cross(700, 2400, 0, 420, 40))
    for face in (1, 3, 5, 7):
        pieces += _on_face(face, hazard_strip(0, -1440, -90, 2200, 90, 14))
    # A tank and its plumbing on the outside, between two mounts.
    tank = [paint(Pos(780, -2750, 420) * Rot(90, 0, 0) * Cylinder(430, 1500), style.HULL, "tank")]
    tank += [paint(Pos(780, -2750 + dy, 420) * Sphere(430), style.HULL, "tank_end") for dy in (-750, 750)]
    tank += [paint(Pos(780, -2750 + dy, 420) * Rot(90, 0, 0) * Cylinder(460, 120), style.PEACH, "tank_strap") for dy in (-450, 450)]
    pieces += _on_face(7, tank)
    return pieces


# --- Above it: the control room and the mast -----------------------------------------------

CONTROL_APOTHEM = 2150
CONTROL_BOTTOM, CONTROL_TOP = 5150, 6950


def _control_room():
    """A glazed drum on a narrow neck, with the mast and the antennas on its roof."""
    pieces = [
        _prism(1650, HABITAT_HALF_HEIGHT - 50, CONTROL_BOTTOM + 50, style.PANEL, "neck"),
        _prism(3000, HABITAT_HALF_HEIGHT - 20, HABITAT_HALF_HEIGHT + 180, style.HULL, "habitat_roof", 70),
        _prism(CONTROL_APOTHEM, CONTROL_BOTTOM, CONTROL_TOP, style.HULL, "control_room", 240),
        _prism(CONTROL_APOTHEM + 170, CONTROL_TOP - 330, CONTROL_TOP - 80, style.PLATE, "control_roof", 80),
        _prism(CONTROL_APOTHEM + 120, CONTROL_BOTTOM + 180, CONTROL_BOTTOM + 400, style.PEACH, "control_band", 50),
        _prism(1250, CONTROL_TOP, CONTROL_TOP + 420, style.PANEL, "mast_base", 120),
    ]
    lit = {0, 1, 4, 5, 6}
    for face in range(FACES):
        pane = _window(0, 0, 1240, 620, face in lit, bars=1)[:-1]
        pieces += _on_face(face, pane, reach=CONTROL_APOTHEM - 10, z=(CONTROL_BOTTOM + CONTROL_TOP) / 2 + 90)
        if face % 2:
            pieces += _on_face(face, [block(0, 0, 0, 420, 620, 260, style.DARK, "neck_brace", 60)], reach=1640, z=4680)
    mast = parts.lattice_mast(height=5600, girth=13)
    place(mast, (0, 0, CONTROL_TOP + 330), Vector(0, 0, 1), Vector(1, 0, 0))
    pieces.append(mast)
    pieces += _dish(Pos(1250, 1250, CONTROL_TOP - 80), azimuth=35, tilt=62, radius=1350, mast=900)
    pieces += _dish(Pos(-1350, -700, CONTROL_TOP - 80), azimuth=215, tilt=40, radius=720, mast=520)
    for x, y, height in ((-900, 1500, 2600), (-1250, 1150, 1900), (700, -1650, 2300)):
        pieces.append(paint(rod((x, y, CONTROL_TOP - 100), (x, y, CONTROL_TOP + height), 32), style.DARK, "aerial"))
        pieces.append(disc(x, y, CONTROL_TOP - 100, 130, 200, style.PANEL, "aerial_base", 40))
    # Handrail round the roof of the habitat.
    corners = [(2760 * math.cos(a), 2760 * math.sin(a)) for a in (math.tau * (i + 0.5) / FACES for i in range(FACES))]
    rail = HABITAT_HALF_HEIGHT + 760
    for (ax, ay), (bx, by) in zip(corners, corners[1:] + corners[:1]):
        pieces.append(paint(rod((ax, ay, rail), (bx, by, rail), 32), style.HAZARD, "handrail"))
        pieces.append(paint(rod((ax, ay, HABITAT_HALF_HEIGHT + 100), (ax, ay, rail), 32), style.HAZARD, "handrail_post"))
    return pieces


def _dish(foot, azimuth, tilt, radius, mast):
    """A dish on a mast, leaning `tilt` degrees from upright towards `azimuth`."""
    focal, wall, steps = radius * 0.7, 40, 8
    outer = [(radius * t / steps, (radius * t / steps) ** 2 / (4 * focal)) for t in range(steps + 1)]
    inner = [(r, z + wall) for r, z in reversed(outer)]
    bowl = revolve(Plane.XZ * Polygon(*outer, *inner, align=None), Axis.Z)
    depth = radius**2 / (4 * focal)
    head = foot * Pos(0, 0, mast) * Rot(0, 0, azimuth) * Rot(0, tilt, 0)
    pieces = [
        paint(foot * Cylinder(radius * 0.1, mast, align=MIN_Z), style.PANEL, "dish_mast"),
        paint(head * Sphere(radius * 0.17), style.DARK, "dish_joint"),
        paint(head * Pos(0, 0, radius * 0.12) * bowl, style.PLATE, "dish"),
        paint(head * Pos(0, 0, focal) * Cylinder(radius * 0.09, radius * 0.22), style.PEACH, "dish_feed"),
    ]
    for angle in (90, 210, 330):
        x, y = radius * 0.93 * math.cos(math.radians(angle)), radius * 0.93 * math.sin(math.radians(angle))
        pieces.append(paint(head * rod((x, y, depth + radius * 0.12), (0, 0, focal), 26), style.DARK, "dish_strut"))
    return pieces


# --- The mounts ----------------------------------------------------------------------------


def mounts():
    """Where modules go, by name: the location of their flange."""
    places = {f"mount.fabricator.{name}": _side(face * 360 / FACES, COLLAR_REACH) for name, face in FABRICATOR_FACES.items()}
    places |= {f"mount.arm.{name}": _side(face * 360 / FACES, ARM_REACH, ARM_Z) for name, face in ARM_FACES.items()}
    # A ship's middle: its belly on the pads, its bow (+Y) up.
    places["mount.berth"] = _side(DOCK_FACE * 360 / FACES, BERTH)
    return places


def _collar():
    """A fabricator's place while nothing is there: a short tunnel with a sealed hatch, latches
    round it for the module's flange. Its rim is at z = 0."""
    depth = COLLAR_REACH - SKIN
    tunnel = Pos(0, 0, -depth - 60) * extrude(RegularPolygon(950, 8, major_radius=False, rotation=22.5), amount=depth)
    pieces = [
        paint(tunnel, style.HULL, "tunnel"),
        disc(0, 0, -depth, 1330, 150, style.DARK, "tunnel_foot", 50),
        paint(ring(1220, 860, 260, -260), style.PLATE, "flange"),
        paint(ring(870, 700, 60, -200), style.HAZARD, "hatch_rim"),
        disc(0, 0, -260, 720, 130, style.PANEL, "hatch", 40),
        block(0, 0, -130, 900, 130, 60, style.DARK, "hatch_bar", 15),
        block(0, 0, -130, 130, 900, 60, style.DARK, "hatch_bar", 15),
        disc(0, 0, -100, 190, 80, style.PEACH, "hatch_wheel", 20),
    ]
    for i in range(4):
        latch = [block(0, 1240, -420, 380, 200, 480, style.CLAMP, "latch", 50), block(0, 1240, 60, 240, 120, 40, style.DARK, "latch_pad")]
        pieces += _on(Rot(0, 0, 45 + i * 90), latch)
    pieces.append(block(0, 1090, 0, 130, 90, 30, style.LENS, "collar_lamp"))
    return pieces


def _arm():
    """A bare truss with nothing on it yet, from the habitat's side out to z = 0."""
    length = ARM_REACH - SKIN
    lattice = [paint(piece, style.HULL if i < 4 else style.PANEL, "truss") for i, piece in enumerate(truss(-length, 0, 430, -430, 430, 75, 5))]
    pieces = _on(Rot(90, 0, 0), lattice)
    pieces += [
        block(0, 0, -length - 40, 1500, 1500, 190, style.DARK, "arm_foot", 60),
        block(0, 0, -190, 1240, 1240, 190, style.PANEL, "arm_head", 50),
        disc(0, 0, 0, 380, 50, style.DARK, "arm_socket", 15),
    ]
    pieces += hazard_strip(0, 520, 0, 1100, 120, 7) + hazard_strip(0, -520, 0, 1100, 120, 7)
    # A cable run along it, its end left hanging for the next module.
    pieces += hose([(480, 200, -length), (560, 260, -length * 0.55), (500, 180, -300), (640, -350, 120), (560, -900, 60)], 60, style.PEACH)
    pieces += _on(Pos(0, 620, -100) * Rot(-90, 0, 0), beacon((0, 0, 0), style.NAV_RED, 150))
    return pieces


# --- The dock ------------------------------------------------------------------------------


def _dock():
    """A gantry beside the habitat that a ship ties up to with its bow up, small enough to need
    no pressurised bay: pads for its belly, arms round its flanks, lamps that lead in."""
    out = GANTRY - SKIN
    length = 2 * BERTH_HALF_LENGTH
    # Built flat in the dock's frame, its zero at the gantry's middle.
    pieces = [paint(piece, style.HULL if i < 4 else style.PANEL, "gantry") for i, piece in enumerate(truss(-BERTH_HALF_LENGTH - 500, BERTH_HALF_LENGTH + 500, 620, -480, 480, 95, 8))]
    # The way across: a tunnel with a window, and struts above and below.
    pieces += [
        block(0, 0, -out - 60, 1500, 1700, out + 500, style.HULL, "tunnel", 120),
        block(0, 0, -out - 60, 1900, 2100, 240, style.DARK, "tunnel_foot", 70),
        block(0, 0, 380, 1300, 1500, 330, style.PANEL, "airlock", 80),
        disc(0, 0, 710, 520, 90, style.DARK, "airlock_rim", 25),
        disc(0, 0, 780, 380, 50, style.HAZARD, "airlock_hatch", 15),
        block(0, 640, 710, 420, 110, 40, style.WINDOW, "airlock_window"),
    ]
    for side in (-1, 1):
        for y in (-3300, 3300):
            pieces.append(paint(rod((side * 560, y, -400), (side * 700, y * 0.93, -out), 120), style.PANEL, "strut"))
            pieces.append(paint(rod((side * 560, y * 0.45, -400), (side * 700, y * 0.93, -out), 80), style.PANEL, "strut"))
        # The rails with the pads, and the lamps along them.
        pieces.append(block(side * 1080, 0, 520, 260, length, 240, style.DARK, "rail", 40))
        pieces += [paint(piece, style.PANEL, "rail_bracket") for piece in (Pos(side * 850, y, 520) * Box(700, 180, 200) for y in (-3600, -1800, 1800, 3600))]
        for y in (-2700, -900, 900, 2700):
            pieces.append(block(side * 1080, y, 760, 340, 760, 240, style.PANEL, "pad", 70))
        for i in range(12):
            y = -BERTH_HALF_LENGTH + 250 + i * (length - 500) / 11
            pieces.append(block(side * 1260, y, 560, 110, 150, 130, style.CHASE[i % len(style.CHASE)], "berth_lamp"))
        pieces += hazard_strip(side * 1080, BERTH_HALF_LENGTH - 260, 760, 260, 420, 5, along_y=True)
        pieces += hazard_strip(side * 1080, -BERTH_HALF_LENGTH + 260, 760, 260, 420, 5, along_y=True)
        # The arms, open.
        for y in (-1800, 1800):
            elbow, wrist, tip = (side * 2050, y, 1150), (side * 2150, y, 2050), (side * 1750, y, 2500)
            pieces += [
                paint(Pos(side * 1230, y, 640) * Rot(90, 0, 0) * Cylinder(230, 420), style.DARK, "shoulder"),
                paint(rod((side * 1230, y, 640), elbow, 130), style.CLAMP, "berth_arm"),
                paint(Pos(*elbow) * Rot(90, 0, 0) * Cylinder(190, 360), style.PEACH, "elbow"),
                paint(rod(elbow, wrist, 110), style.CLAMP, "berth_arm"),
                paint(Pos(*wrist) * Sphere(140), style.DARK, "wrist"),
                paint(rod(wrist, tip, 95), style.CLAMP, "berth_arm"),
                paint(Pos(*tip) * Box(170, 460, 260), style.PEACH, "grip"),
            ]
        # A lamp on a stalk at either end, that shines on the berth.
        for end in (-1, 1):
            foot, head = (side * 560, end * (BERTH_HALF_LENGTH + 420), 420), (side * 760, end * (BERTH_HALF_LENGTH + 900), 1500)
            pieces.append(paint(rod(foot, head, 60), style.DARK, "lamp_stalk"))
            aim = Location(Plane(origin=head, x_dir=(1, 0, 0), z_dir=(-side * 0.2, -end, 0.1)))
            pieces += _on(aim, [block(0, 0, -170, 460, 300, 260, style.HULL, "floodlight", 60), block(0, 0, 90, 360, 210, 30, style.LENS, "floodlight_lens")])
    # Which way is up: a wing light on either side of the top.
    for side, nav in ((-1, style.NAV_GREEN), (1, style.NAV_RED)):
        pieces += _on(Pos(side * 560, BERTH_HALF_LENGTH + 520, 0) * Rot(-90, 0, 0), beacon((0, 0, 0), nav, 150))
    return pieces


# --- Below the habitat: tanks, radiators, reactor ------------------------------------------


def _spine():
    """The bare truss that keeps the reactor away from the habitat, and what hangs on it."""
    lattice = [paint(piece, style.HULL if i < 4 else style.PANEL, "truss") for i, piece in enumerate(truss(SPINE_BOTTOM, SPINE_TOP, SPINE_HALF_WIDTH, -SPINE_HALF_WIDTH, SPINE_HALF_WIDTH, 120, 6))]
    pieces = _on(Rot(90, 0, 0), lattice)
    pieces += [
        _prism(2600, -4750, -HABITAT_HALF_HEIGHT + 60, style.PANEL, "habitat_floor", 160),
        _prism(1750, SPINE_TOP - 60, -4700, style.DARK, "spine_head", 120),
    ]
    # Pipes down its middle, from the reactor to the habitat.
    for x, y in ((-300, 0), (300, 0), (0, 320)):
        pieces.append(paint(rod((x, y, SPINE_BOTTOM), (x, y, SPINE_TOP), 95), style.COPPER, "main"))
    # Three tanks round its upper end, no two alike.
    for angle, radius, top, bottom, material, band in [
        (60, 1000, -6500, -9000, style.PLATE, style.TEAL),
        (180, 1000, -6500, -9000, style.HULL, style.PEACH),
        (300, 780, -6300, -8300, style.BLEACHED_PLATE, style.BLEACHED_PAINT),
    ]:
        at = Rot(0, 0, angle) * Pos(SPINE_HALF_WIDTH + radius + 330, 0, 0)
        middle = (top + bottom) / 2
        pieces += [
            paint(at * Pos(0, 0, middle) * Cylinder(radius, top - bottom), material, "tank"),
            paint(at * Pos(0, 0, top) * Sphere(radius), material, "tank_end"),
            paint(at * Pos(0, 0, bottom) * Sphere(radius), material, "tank_end"),
            paint(at * Pos(0, 0, middle + 250) * Cylinder(radius + 25, 420), band, "tank_band"),
        ]
        for z in (top - 150, bottom + 150):
            pieces.append(paint(at * Pos(0, 0, z) * Cylinder(radius + 45, 130), style.DARK, "tank_strap"))
            pieces.append(paint(Rot(0, 0, angle) * Pos(SPINE_HALF_WIDTH + 100, 0, z) * Box(800, 520, 160), style.DARK, "tank_bracket"))
    pieces += _radiators()
    pieces += _reactor()
    return pieces


def _radiators():
    """Two wings of tubes, one with a panel missing."""
    pieces = []
    low, high = -14700, -10200
    for side in (-1, 1):
        for panel in range(3):
            x0 = 1500 + panel * 1500
            if side < 0 and panel == 2:
                continue
            middle = side * (x0 + 700)
            pieces.append(paint(Pos(0, middle, (low + high) / 2) * Box(70, 1360, high - low), style.PLATE if panel != 1 else style.HULL, "radiator"))
            for i in range(6):
                y = middle + (i - 2.5) * 215
                pieces.append(paint(Pos(0, y, (low + high) / 2) * Box(150, 70, high - low - 160), style.PANEL, "radiator_tube"))
        reach = 5950 if side > 0 else 4800
        for z in (low - 60, high + 60):
            pieces.append(paint(rod((0, side * SPINE_HALF_WIDTH, z), (0, side * reach, z), 100), style.PEACH, "header"))
        pieces.append(paint(rod((0, side * SPINE_HALF_WIDTH, -9500), (0, side * 3600, high), 60), style.DARK, "stay"))
        pieces += _on(Pos(0, side * (reach + 40), high + 60) * Rot(-90 * side, 0, 0), beacon((0, 0, 0), style.NAV_GREEN if side > 0 else style.NAV_RED, 140))
    return pieces


def _reactor():
    """A drum in copper windings behind a shield that shades the rest of the station from it."""
    top = SPINE_BOTTOM
    pieces = [
        _prism(1950, top - 260, top, style.PLATE, "shield", 90),
        _prism(1700, top - 420, top - 240, style.HAZARD, "shield_rim", 40),
        _prism(1150, top - 3200, top - 400, style.DARK, "reactor", 150),
        _prism(1450, top - 3300, top - 2950, style.HULL, "reactor_foot", 90),
        paint(Pos(0, 0, top - 3700) * Cylinder(620, 420, align=MIN_Z), style.PANEL, "reactor_vent"),
    ]
    for i in range(4):
        z = top - 950 - i * 560
        pieces.append(paint(ring(1420, 1100, 260, z), style.COPPER if i % 2 == 0 else style.PANEL, "winding"))
    for i in range(3):
        pieces.append(paint(ring(1235, 1100, 110, top - 1155 - i * 560), style.GLOW, "reactor_glow"))
    for i in range(4):
        pieces += _on(_side(45 + i * 90, 1420, top - 1800), [block(0, 0, -60, 260, 2500, 200, style.HULL, "reactor_brace", 50)])
    pieces += _on(Pos(0, 0, top - 3700) * Rot(180, 0, 0), beacon((0, 0, 0), style.NAV_RED, 190))
    return pieces


def outpost():
    pieces = [*_habitat(), *_control_room(), *_spine()]
    pieces += _on(_side(DOCK_FACE * 360 / FACES, GANTRY), _dock())
    places = mounts()
    for name in FABRICATOR_FACES:
        pieces += _on(places[f"mount.fabricator.{name}"], _collar())
    for name in ARM_FACES:
        pieces += _on(places[f"mount.arm.{name}"], _arm())
    # Nodes of their own, for the names: a mark at the place itself.
    marks = []
    for name, location in places.items():
        mark = Compound(children=[disc(0, 0, 0, 40, 12, style.MARK, "datum")], label=name)
        mark.location = location
        marks.append(mark)
    return Compound(children=[*pieces, *marks], label="station_outpost")
