"""Hulls: the body every other part mounts on. A hull carries the sockets."""

from build123d import Axis, Box, Cylinder, Keep, Plane, Pos, Rot, Vector, chamfer, fillet, split

from . import style
from .common import MIN_Z, assemble, bolt_circle, paint, pipe_run, plan_profile, rod, side_profile, socket

# Hull section: bottom and top of the main body.
BOTTOM = -110.0
TOP = 130.0
REAR = -500.0
NOSE = 700.0
HALF_WIDTH = 260.0

# Where the nose slope starts on the top deck.
SLOPE_START = 330.0
SLOPE_END_Z = 40.0

RIDGE_TOP = 185.0
RIDGE_FRONT = -150.0
TURRET_Y = 20.0
ENGINE_Z = 10.0


def _body():
    outline = [
        (-HALF_WIDTH, REAR),
        (HALF_WIDTH, REAR),
        (HALF_WIDTH, 120),
        (150, 600),
        (90, NOSE),
        (-90, NOSE),
        (-150, 600),
        (-HALF_WIDTH, 120),
    ]
    body = plan_profile(outline, BOTTOM, TOP)
    # Slope the deck down towards the nose.
    slope = Vector(0, NOSE - SLOPE_START, SLOPE_END_Z - TOP).normalized()
    normal = Vector(0, -slope.Z, slope.Y)
    body = split(body, bisect_by=Plane(origin=(0, SLOPE_START, TOP), z_dir=normal), keep=Keep.BOTTOM)
    # Undercut the lower flanks into a chine, so the hull isn't a brick.
    body = chamfer(body.faces().sort_by(Axis.Z)[0].edges(), 70, 55)
    # Chamfer the deck's outer edges (not the crease between deck and slope), then round
    # the vertical corners; the kernel can't blend both at a corner in one pass.
    upward = [face for face in body.faces() if face.normal_at().Z > 0.3]
    deck_edges = [edge for face in upward for edge in face.edges()]
    outer = [edge for edge in deck_edges if sum(edge.is_same(other) for other in deck_edges) == 1]
    body = chamfer(outer, 12)
    body = fillet(body.edges().filter_by(Axis.Z), 10)

    # Panel lines across and along the deck.
    for y in (-380, -230, -80, 140):
        body -= Pos(0, y, TOP) * Box(HALF_WIDTH * 2, 5, 6)
    for x in (-170, 170):
        body -= Pos(x, (REAR + SLOPE_START) / 2, TOP) * Box(5, SLOPE_START - REAR, 6)
    # Recessed panels along the flanks.
    for x in (-HALF_WIDTH, HALF_WIDTH):
        body -= Pos(x, -170, 55) * Box(8, 480, 60)
        body -= Pos(x, -170, -12) * Box(8, 480, 30)
    # Seat for the turret: a shallow round recess.
    body -= Pos(0, TURRET_Y, TOP - 4) * Cylinder(100, 10, align=MIN_Z)
    return paint(body, style.HULL, "hull")


def _ridge():
    """Dorsal ridge at the rear, with cooling vents."""
    profile = [(REAR, TOP - 2), (RIDGE_FRONT, TOP - 2), (RIDGE_FRONT, TOP + 20), (RIDGE_FRONT - 50, RIDGE_TOP), (REAR, RIDGE_TOP)]
    ridge = side_profile(profile, 70)
    ridge = chamfer(ridge.edges().filter_by(Axis.Y), 6)
    vents = []
    for i in range(6):
        y = REAR + 40 + i * 42
        ridge -= Pos(0, y, RIDGE_TOP) * Box(110, 18, 12)
        vents.append(paint(Pos(0, y, RIDGE_TOP - 6) * Box(104, 14, 3, align=MIN_Z), style.DARK, "vent"))
    return [paint(ridge, style.PANEL, "ridge"), *vents]


def _cockpit():
    front = 470.0
    profile = [(170, TOP - 10), (front, TOP - 10), (front, TOP + 10), (390, TOP + 72), (170, TOP + 72)]
    block = side_profile(profile, 95)
    block = chamfer(block.edges().filter_by(Axis.Y), 10)
    # Glass on the sloped front, standing slightly proud of it.
    slope_a = Vector(front - 8, 0, TOP + 16)
    slope_b = Vector(398, 0, TOP + 66)
    direction = (slope_b - slope_a).normalized()
    normal = Vector(direction.Z, 0, -direction.X)  # (y, z) rotated: outward
    if normal.Z < 0:
        normal = -normal
    a, b = slope_a, slope_b
    glass_points = [(a.X, a.Z), (b.X, b.Z), (b.X + normal.X * 5, b.Z + normal.Z * 5), (a.X + normal.X * 5, a.Z + normal.Z * 5)]
    glass = side_profile(glass_points, 78)
    # Side windows.
    side_windows = [Pos(x, 290, TOP + 45) * Box(4, 120, 22) for x in (-95, 95)]
    stripe = Pos(0, 230, TOP + 72) * Box(120, 10, 3, align=MIN_Z)
    return [
        paint(block, style.HULL, "cockpit"),
        paint(glass, style.GLASS, "canopy"),
        *[paint(window, style.GLASS, "window") for window in side_windows],
        paint(stripe, style.PEACH, "cockpit_stripe"),
    ]


def _details():
    pieces = []
    # Teal stripes along the deck edges.
    for x in (-215, 215):
        pieces.append(paint(Pos(x, -180, TOP) * Box(14, 560, 2, align=MIN_Z), style.TEAL, "stripe"))
    # RCS blocks on the rear corners, two nozzles each.
    for side in (-1, 1):
        x = side * (HALF_WIDTH + 18)
        block = Pos(x, -420, 10) * Box(36, 70, 60)
        block = chamfer(block.edges(), 5)
        pieces.append(paint(block, style.PANEL, "rcs"))
        for z in (-8, 28):
            nozzle = Pos(x + side * 18, -420, z) * Rot(0, side * 90, 0) * Cylinder(9, 10, align=MIN_Z)
            pieces.append(paint(nozzle, style.DARK, "rcs_nozzle"))
    # Retro thrusters beside the nose.
    for x in (-118, 118):
        nozzle = Pos(x, 610, 0) * Rot(-90, 0, 0) * Cylinder(14, 22, align=MIN_Z)
        pieces.append(paint(nozzle, style.DARK, "retro"))
    # Headlight in the nose.
    lens = Pos(0, NOSE, 10) * Rot(-90, 0, 0) * Cylinder(26, 6, align=MIN_Z)
    rim = Pos(0, NOSE - 2, 10) * Rot(-90, 0, 0) * (Cylinder(34, 6, align=MIN_Z) - Cylinder(26, 6, align=MIN_Z))
    pieces += [paint(lens, style.LENS, "headlight"), paint(rim, style.DARK, "headlight_rim")]
    # Fuel lines along the chines, clamped to the hull, feeding the engine bay.
    for side in (-1, 1):
        x = side * 243
        line = [(x, 260, -72), (x, REAR + 40, -72), (side * 150, REAR + 6, -72)]
        pieces += [paint(piece, style.PEACH, "fuel_line") for piece in pipe_run(line, 7)]
        for y in range(-420, 260, 110):
            pieces.append(paint(Pos(x - side * 4, y, -72) * Box(16, 14, 22), style.DARK, "clamp"))
    # Access hatches beside the ridge, each with a recessed handle.
    for x in (-140, 140):
        frame = Pos(x, -330, TOP) * (Box(84, 112, 3, align=MIN_Z) - Box(72, 100, 3, align=MIN_Z))
        handle = Pos(x, -300, TOP) * Box(30, 6, 5, align=MIN_Z)
        pieces += [paint(frame, style.DARK, "hatch"), paint(handle, style.PANEL, "hatch_handle")]
    # Navigation lights on the rear corners of the deck.
    pieces.append(paint(Pos(-232, REAR + 30, TOP) * Box(16, 16, 8, align=MIN_Z), style.NAV_RED, "nav_light"))
    pieces.append(paint(Pos(232, REAR + 30, TOP) * Box(16, 16, 8, align=MIN_Z), style.NAV_GREEN, "nav_light"))
    # Turret seat plate with a bolt circle; covered when a turret is mounted.
    seat = Pos(0, TURRET_Y, TOP - 4) * Cylinder(92, 4, align=MIN_Z)
    pieces.append(paint(seat, style.PANEL, "hardpoint"))
    for bolt in bolt_circle(80, 10, 5, 3, 0):
        pieces.append(paint(Pos(0, TURRET_Y, TOP) * bolt, style.DARK, "hardpoint_bolt"))
    return pieces


def surveyor():
    """A wedge hull with a raised cockpit, rear ridge, and seven sockets."""
    rear = Vector(0, -1, 0)
    right = Vector(1, 0, 0)
    forward = Vector(0, 1, 0)
    up = Vector(0, 0, 1)
    sockets = {
        "engine.main": socket((0, REAR, ENGINE_Z), rear, right),
        "engine.left": socket((-185, REAR, ENGINE_Z), rear, right),
        "engine.right": socket((185, REAR, ENGINE_Z), rear, right),
        # Left side: +X runs backwards so that +Y stays up on both sides.
        "side.left": socket((-HALF_WIDTH, -170, 0), -right, -forward),
        "side.right": socket((HALF_WIDTH, -170, 0), right, forward),
        "dorsal": socket((0, TURRET_Y, TOP), up, forward),
        "dorsal.rear": socket((0, -330, RIDGE_TOP), up, forward),
    }
    pieces = [_body(), *_ridge(), *_cockpit(), *_details()]
    return assemble("surveyor", pieces, sockets)


# Longbow: a long truss spine between a command module and an engine block.
LB_REAR = -760.0
LB_BLOCK_FRONT = -400.0
LB_MODULE_REAR = 420.0
LB_NOSE = 860.0
LB_SPINE_HALF = 70.0
LB_SPINE_BOTTOM = -50.0
LB_SPINE_TOP = 60.0
LB_BLOCK_HALF = 230.0
LB_BLOCK_TOP = 120.0
LB_MODULE_TOP = 150.0


def _longbow_spine():
    """Box spine with triangular lightening pockets on its flanks, dark inside."""
    length = LB_MODULE_REAR - LB_BLOCK_FRONT + 40
    center_y = (LB_MODULE_REAR + LB_BLOCK_FRONT) / 2
    height = LB_SPINE_TOP - LB_SPINE_BOTTOM
    spine = Pos(0, center_y, LB_SPINE_BOTTOM) * Box(LB_SPINE_HALF * 2, length, height, align=MIN_Z)
    spine = chamfer(spine.edges().filter_by(Axis.Y), 10)
    bays = 7
    bay = (LB_MODULE_REAR - LB_BLOCK_FRONT) / bays
    for i in range(bays):
        y0 = LB_BLOCK_FRONT + i * bay + 12
        y1 = y0 + bay - 24
        low, high = LB_SPINE_BOTTOM + 18, LB_SPINE_TOP - 18
        # Alternate the triangles' orientation, like the diagonals of a truss.
        if i % 2 == 0:
            triangle = [(y0, low), (y1, low), (y0, high)]
        else:
            triangle = [(y0, high), (y1, high), (y1, low)]
        # Pockets on both flanks, leaving a thin web in the middle.
        for x in (-LB_SPINE_HALF, LB_SPINE_HALF):
            spine -= side_profile(triangle, 16, x=x)
    web = Pos(0, center_y, LB_SPINE_BOTTOM + 14) * Box(LB_SPINE_HALF * 2 - 30, length - 20, height - 28, align=MIN_Z)
    return [paint(spine, style.HULL, "spine"), paint(web, style.DARK, "spine_web")]


def _longbow_module():
    """Command module at the front: sloped nose, wraparound glazing."""
    outline = [(-200, LB_MODULE_REAR), (200, LB_MODULE_REAR), (200, 700), (110, LB_NOSE), (-110, LB_NOSE), (-200, 700)]
    module = plan_profile(outline, -90, LB_MODULE_TOP)
    slope = Vector(0, LB_NOSE - 600, 40 - LB_MODULE_TOP).normalized()
    module = split(module, bisect_by=Plane(origin=(0, 600, LB_MODULE_TOP), z_dir=Vector(0, -slope.Z, slope.Y)), keep=Keep.BOTTOM)
    module = chamfer(module.faces().sort_by(Axis.Z)[0].edges(), 40, 30)
    module = fillet(module.edges().filter_by(Axis.Z), 10)
    for y in (500, 580):
        module -= Pos(0, y, LB_MODULE_TOP) * Box(420, 5, 6)
    pieces = [paint(module, style.HULL, "module")]
    # Glazing band across the sloped nose.
    glass = Pos(0, 690, LB_MODULE_TOP - 22) * Rot(-17, 0, 0) * Box(260, 120, 6)
    pieces.append(paint(glass, style.GLASS, "canopy"))
    for x in (-202, 202):
        pieces.append(paint(Pos(x, 640, 70) * Box(4, 150, 30), style.GLASS, "window"))
    pieces.append(paint(Pos(0, LB_NOSE, 0) * Rot(-90, 0, 0) * Cylinder(28, 6, align=MIN_Z), style.LENS, "headlight"))
    pieces.append(paint(Pos(-150, LB_MODULE_REAR + 20, LB_MODULE_TOP) * Box(14, 14, 8, align=MIN_Z), style.NAV_RED, "nav_light"))
    pieces.append(paint(Pos(150, LB_MODULE_REAR + 20, LB_MODULE_TOP) * Box(14, 14, 8, align=MIN_Z), style.NAV_GREEN, "nav_light"))
    seat = Pos(0, 520, LB_MODULE_TOP - 4) * Cylinder(92, 4, align=MIN_Z)
    pieces.append(paint(seat, style.PANEL, "hardpoint"))
    for bolt in bolt_circle(80, 10, 5, 3, 0):
        pieces.append(paint(Pos(0, 520, LB_MODULE_TOP) * bolt, style.DARK, "hardpoint_bolt"))
    stripe = Pos(0, 450, LB_MODULE_TOP) * Box(300, 12, 2, align=MIN_Z)
    pieces.append(paint(stripe, style.TEAL, "stripe"))
    return pieces


def _longbow_block():
    """Engine block at the rear: wide, with vents and side thrusters."""
    block = Pos(0, (LB_REAR + LB_BLOCK_FRONT) / 2, -100) * Box(LB_BLOCK_HALF * 2, LB_BLOCK_FRONT - LB_REAR, 100 + LB_BLOCK_TOP, align=MIN_Z)
    block = chamfer(block.faces().sort_by(Axis.Z)[0].edges(), 60, 45)
    block = chamfer(block.faces().sort_by(Axis.Z)[-1].edges(), 16)
    for x in (-150, 150):
        for i in range(5):
            block -= Pos(x, LB_REAR + 70 + i * 26, LB_BLOCK_TOP) * Box(70, 12, 10)
    for y in (LB_REAR + 200, LB_BLOCK_FRONT - 30):
        block -= Pos(0, y, LB_BLOCK_TOP) * Box(LB_BLOCK_HALF * 2, 5, 6)
    pieces = [paint(block, style.HULL, "engine_block")]
    for x in (-150, 150):
        for i in range(5):
            pieces.append(paint(Pos(x, LB_REAR + 70 + i * 26, LB_BLOCK_TOP - 5) * Box(64, 8, 2, align=MIN_Z), style.DARK, "vent"))
    for x in (-LB_BLOCK_HALF + 30, LB_BLOCK_HALF - 30):
        pieces.append(paint(Pos(x, LB_BLOCK_FRONT - 60, LB_BLOCK_TOP) * Box(14, 120, 2, align=MIN_Z), style.TEAL, "stripe"))
    for side in (-1, 1):
        x = side * (LB_BLOCK_HALF + 16)
        rcs = chamfer((Pos(x, LB_BLOCK_FRONT - 50, 40) * Box(32, 60, 50)).edges(), 5)
        pieces.append(paint(rcs, style.PANEL, "rcs"))
        for z in (28, 52):
            pieces.append(paint(Pos(x + side * 16, LB_BLOCK_FRONT - 50, z) * Rot(0, side * 90, 0) * Cylinder(8, 10, align=MIN_Z), style.DARK, "rcs_nozzle"))
    return pieces


def _longbow_plumbing():
    """Fuel lines along both sides of the spine, clamped, between module and block."""
    pieces = []
    for side in (-1, 1):
        for z, material in ((-20, style.PEACH), (20, style.DARK)):
            x = side * (LB_SPINE_HALF + 10)
            line = [(x, LB_MODULE_REAR + 10, z), (x, LB_BLOCK_FRONT - 10, z)]
            pieces += [paint(piece, material, "fuel_line") for piece in pipe_run(line, 6)]
        for y in range(int(LB_BLOCK_FRONT) + 60, int(LB_MODULE_REAR), 140):
            clamp = Pos(side * (LB_SPINE_HALF + 6), y, 0) * Box(20, 16, 70)
            pieces.append(paint(clamp, style.PANEL, "clamp"))
    # Cable conduit along the spine's top.
    pieces.append(paint(rod((0, LB_BLOCK_FRONT, LB_SPINE_TOP + 6), (0, LB_MODULE_REAR, LB_SPINE_TOP + 6), 9), style.DARK, "conduit"))
    return pieces


def longbow():
    """A long truss spine between a command module and an engine block; ten sockets."""
    rear = Vector(0, -1, 0)
    right = Vector(1, 0, 0)
    forward = Vector(0, 1, 0)
    up = Vector(0, 0, 1)
    engine_z = 10
    sockets = {
        "engine.main": socket((0, LB_REAR, engine_z), rear, right),
        "engine.left": socket((-160, LB_REAR, engine_z), rear, right),
        "engine.right": socket((160, LB_REAR, engine_z), rear, right),
        "side.front.left": socket((-LB_SPINE_HALF - 18, 200, 5), -right, -forward),
        "side.front.right": socket((LB_SPINE_HALF + 18, 200, 5), right, forward),
        "side.rear.left": socket((-LB_BLOCK_HALF, -580, 10), -right, -forward),
        "side.rear.right": socket((LB_BLOCK_HALF, -580, 10), right, forward),
        "dorsal": socket((0, 520, LB_MODULE_TOP), up, forward),
        "dorsal.mid": socket((0, -60, LB_SPINE_TOP + 15), up, forward),
        "dorsal.rear": socket((0, -560, LB_BLOCK_TOP), up, forward),
    }
    # Mounting pads on the spine for the mid and front-side sockets.
    pads = [
        paint(Pos(0, -60, LB_SPINE_TOP) * Box(130, 130, 15, align=MIN_Z), style.PANEL, "pad"),
        paint(Pos(-LB_SPINE_HALF - 9, 200, 5) * Box(18, 130, 130), style.PANEL, "pad"),
        paint(Pos(LB_SPINE_HALF + 9, 200, 5) * Box(18, 130, 130), style.PANEL, "pad"),
    ]
    pieces = [*_longbow_spine(), *_longbow_module(), *_longbow_block(), *_longbow_plumbing(), *pads]
    return assemble("longbow", pieces, sockets)
