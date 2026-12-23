"""The ship's modules (`Module` in `kyper_sim/src/fitting.rs`), one model each.

Built round the module's centre, forward along +Y, standing on the plane, to the footprint
of its `ModuleSpec` (`kyper_sim/src/ship_stats.rs`): the client places each where the sim
lays it out (`kyper_client/src/ship_model.rs`), scaled to the spec's size if that is
edited. The ram bow is in `bow.py`.

One language for all of them, so any fitting looks like one ship: pale ceramic plates over
a gunmetal structure, a dark docking collar at each end of a spine module, stencilled
datums and ticks, and team paint in a few large fields, as a ship is only some 100 px long
at the game's zoom. The ships are unmanned (PLAN §1), so nothing on them has a window: they
see with cameras under dark glass and talk through antennas. What tells the modules apart are
their outlines: the bow a faceted wedge with its sensor cluster, the cores a deck round the turret ring (the fusion core inside its
torus), the frame an open truss, the cargo pod a rack of drums, the engines their nozzles.

`lamp.glow` glows in the module's own colour (flame at the engines, the reactor's on the
cores), `cargo.0` is the pod's fill strip.

Jets are built as one pod on the ship's right flank, its mount at x = 0, reaching out
along +X; the client turns it half round for the left one, so they are the same fore and aft.
"""

import math

from build123d import Box, Compound, Cone, Cylinder, Pos, Rot, Sphere, Torus

from . import style
from .common import (
    MIN_Z,
    block,
    bolts,
    cross,
    cylinder_x,
    cylinder_y,
    disc,
    grille,
    hazard_strip,
    mirrored,
    paint,
    pipes,
    ring,
    rod,
    slab,
    ticks,
)

# The turret turns on the core at this height (the client's `SHIP_TURRET_SEAT`).
CORE_TOP = 240
# The turret's base, and what it sweeps with its housing: decks keep clear of this radius.
TURRET_RING = 300


def _collar(y, half_width, height, side):
    """The docking collar at a spine module's end: `side` +1 at its front, -1 at its back."""
    centre = y - side * 18
    pieces = [block(0, centre, 14, half_width * 2, 36, height - 28, style.DARK, "collar")]
    for x in (-half_width * 0.72, half_width * 0.72):
        pieces.append(block(x, centre, height - 14, 70, 36, 10, style.PEACH, "latch"))
    return pieces


def _lens(x, y, z, radius, height):
    """A camera under a faceted cover of dark glass, in a thin bezel, looking up."""
    corner = math.radians(22.5)
    cover = [(x + radius * math.cos(corner + i * math.tau / 8), y + radius * math.sin(corner + i * math.tau / 8)) for i in range(8)]
    return [
        paint(Pos(x, y, 0) * ring(radius + 8, radius - 8, height * 0.5, z), style.PANEL, "bezel"),
        paint(slab(cover, z, z + height, height * 0.8), style.GLASS, "lens"),
    ]


def _antenna_array(y, z, width, length, columns, rows):
    """A flat phased-array antenna: pale tiles on a dark plate."""
    pieces = [block(0, y, z, width, length, 14, style.DARK, "antenna_plate", 4)]
    pitch_x, pitch_y = (width - 14) / columns, (length - 14) / rows
    for column in range(columns):
        for row in range(rows):
            tile_x, tile_y = (column + 0.5 - columns / 2) * pitch_x, (row + 0.5 - rows / 2) * pitch_y
            pieces.append(block(tile_x, y + tile_y, z + 12, pitch_x * 0.66, pitch_y * 0.66, 8, style.PLATE, "antenna_tile"))
    return pieces


def basic_bow():
    """`bow_hull` with its sensors: three cameras on an arrowhead that points at the nose, and
    a pair more looking ahead. The arrowhead is all dark, as at the game's zoom it is the
    dark spot that tells the bow from the stern; a pale rim round the lenses greys it out."""
    pieces = bow_hull()
    mount = [(-66, 240), (66, 240), (142, 40), (142, -130), (-142, -130), (-142, 40)]
    pieces.append(paint(slab(mount, 180, 212, 10), style.DARK, "sensor_mount"))
    pieces += _lens(0, 108, 210, 92, 28)
    for side in (-1, 1):
        pieces += _lens(side * 68, -62, 210, 54, 22)
    # The pair on the nose cap, opposite the pitot boom.
    pieces.append(block(-88, 352, 172, 84, 90, 34, style.DARK, "camera_head", 8))
    for x in (-108, -68):
        pieces.append(cylinder_y(x, 392, 404, 190, 13, style.GLASS, "camera_lens"))
    return Compound(children=pieces, label="bow_basic")


def bow_hull():
    """The basic bow without what looks out of it, which the old freighter shares
    (`derelicts.py`): a faceted wedge with painted cheeks, retros in the nose's corners and
    a sponson on each flank for the jets."""
    front, back = 450, -450
    pieces = []
    keel = [(-200, front), (200, front), (330, 120), (500, back + 40), (-500, back + 40), (-330, 120)]
    pieces.append(paint(slab(keel, 0, 120, 24), style.PANEL, "keel"))
    # The ceramic nose cap and the spine deck behind it.
    cap = [(-178, front - 8), (178, front - 8), (232, 270), (-232, 270)]
    pieces.append(paint(slab(cap, 90, 178, 34), style.PLATE, "nose_cap"))
    deck = [(-150, 258), (150, 258), (190, -150), (300, back + 40), (-300, back + 40), (-190, -150)]
    pieces.append(paint(slab(deck, 90, 200, 28), style.HULL, "deck"))
    # Cheeks in team paint, with a gap to the deck that reads as a panel line.
    cheek = [(236, 236), (208, -150), (318, back + 48), (482, back + 48), (338, 100), (284, 236)]
    for outline in (cheek, mirrored(cheek)):
        pieces.append(paint(slab(outline, 90, 172, 12), style.TEAM, "cheek"))
    # Behind the sensors: an instrument bay, a dorsal grille and the datum scale.
    pieces += grille(0, -285, 198, 220, 150, 6)
    pieces += ticks(-232, back + 70, -190, 199, 8, side=1, length=22)
    pieces += bolts([(sx * x, y) for sx in (-1, 1) for x, y in ((250, -380), (165, -170), (150, 285), (200, 285))], 176, 9, 28)
    # Sensor blister off the centreline, and a pitot boom along the nose.
    pieces.append(disc(236, -300, 198, 34, 22, style.DARK, "sensor", 6))
    pieces.append(disc(236, -300, 220, 18, 6, style.GLASS, "sensor_lens"))
    pieces.append(cylinder_y(88, 300, front + 26, 182, 9, style.DARK, "pitot"))
    # Retros in the nose's corners.
    for side in (-1, 1):
        x = side * 200
        pieces.append(block(side * 176, front - 72, 60, 90, 110, 96, style.DARK, "retro_block", 12))
        pieces.append(cylinder_y(x - side * 24, front - 30, front + 14, 110, 30, style.PANEL, "retro"))
        # The jets' sponsons, out to the module's flank.
        sponson = [(side * 330, 125), (side * 498, 80), (side * 498, -80), (side * 380, -140), (side * 330, -140)]
        pieces.append(paint(slab(sponson, 26, 168, 18), style.HULL, "sponson"))
        pieces.append(block(side * 440, 0, 166, 70, 110, 8, style.DARK, "sponson_hatch"))
    pieces += _collar(back, 420, 180, -1)
    return pieces


def _turret_ring(z=CORE_TOP):
    """The ring the turret turns in, graduated like a compass."""
    pieces = [disc(0, 0, 0, TURRET_RING, z - 8, style.DARK, "turret_ring")]
    pieces.append(paint(ring(TURRET_RING + 26, TURRET_RING - 26, 16, z - 20), style.PLATE, "turret_race"))
    for i in range(36):
        length = 34 if i % 9 == 0 else 16
        tick = Rot(0, 0, i * 10) * Pos(TURRET_RING + 10 - length / 2, 0, z - 4) * Box(length, 5, 3, align=MIN_Z)
        pieces.append(paint(tick, style.MARK if i % 9 else style.HAZARD, "graduation"))
    return pieces


def _core_body(half_width, half_length, corner, height):
    """The structure, and the deck over it: an octagon with cut corners."""
    outline = lambda w, l, c: [(w - c, l), (w, l - c), (w, -l + c), (w - c, -l), (-w + c, -l), (-w, -l + c), (-w, l - c), (-w + c, l)]
    return [
        paint(slab(outline(half_width, half_length, corner), 0, height - 80, 20), style.PANEL, "structure"),
        paint(slab(outline(half_width - 46, half_length - 30, corner), 60, height - 34, 14), style.HULL, "deck"),
    ]


def _quarter_plates(inner_x, outer_x, inner_y, outer_y, corner, z0, z1):
    """Four painted plates in the deck's corners, cut back round the turret ring."""
    pieces = []
    for sx in (-1, 1):
        for sy in (-1, 1):
            points = [(inner_x, outer_y), (outer_x - corner, outer_y), (outer_x, outer_y - corner), (outer_x, inner_y), (inner_x + 110, inner_y), (inner_x, inner_y + 110)]
            pieces.append(paint(slab([(sx * x, sy * y) for x, y in points], z0, z1, 12), style.TEAM, "livery"))
    return pieces


def basic_core():
    """A compact deck round the turret: painted corners, a radiator on each flank."""
    w, l = 650, 500
    pieces = _core_body(w, l, 130, CORE_TOP)
    pieces += _quarter_plates(200, w - 64, 215, l - 46, 110, 180, 222)
    for side in (-1, 1):
        x = side * (w - 128)
        pieces += grille(x, 0, 204, 210, 370, 9)
        pieces.append(block(side * (w - 14), 0, 40, 28, 420, 96, style.DARK, "side_rail"))
        for y in (-150, 0, 150):
            pieces.append(block(side * (w - 6), y, 56, 14, 60, 60, style.COPPER, "bus"))
    pieces += _turret_ring()
    # An antenna and a grille, fore and aft of the ring.
    pieces += _antenna_array(l - 88, 204, 300, 74, 8, 2)
    pieces += grille(0, -l + 86, 204, 280, 80, 4)
    pieces += cross(-w + 150, l - 120, 223, 54)
    pieces += cross(w - 150, -l + 120, 223, 54)
    pieces += bolts([(sx * 240, sy * (l - 78)) for sx in (-1, 1) for sy in (-1, 1)], 220)
    pieces += _collar(l, 380, 200, 1) + _collar(-l, 380, 200, -1)
    return Compound(children=pieces, label="core_basic")


def large_core():
    """`large_core_hull` with its antenna."""
    pieces = large_core_hull()
    pieces += _antenna_array(540, 204, 330, 96, 9, 3)
    return Compound(children=pieces, label="core_large")


def large_core_hull():
    """The large core without its antenna, which the old freighter shares (`derelicts.py`):
    the deck widened by a reactor drum along each flank, its vents glowing."""
    w, l = 800, 650
    pieces = _core_body(w, l, 190, CORE_TOP)
    pieces += _quarter_plates(180, 430, 330, l - 46, 60, 180, 222)
    pieces += _turret_ring()
    for side in (-1, 1):
        x = side * 610
        # The drum: a glowing liner between dark rings, saddled on the deck.
        pieces.append(cylinder_y(x, -400, 400, 160, 108, style.GLOW, "reactor"))
        for i in range(9):
            y = -400 + i * 100
            pieces.append(cylinder_y(x, y - 33, y + 33, 160, 122, style.PLATE if i % 2 else style.PANEL, "reactor_ring"))
        for y in (-452, 452):
            pieces.append(cylinder_y(x, y - 30, y + 30, 160, 134, style.DARK, "reactor_cap"))
            pieces.append(cylinder_y(x, y - 52, y + 52, 160, 52, style.COPPER, "reactor_feed"))
        pieces += pipes([(x, 500, 170), (side * 440, 540, 214), (side * 250, 540, 214)], 17)
        pieces += pipes([(x, -500, 170), (side * 440, -540, 214), (side * 250, -540, 214)], 17)
        pieces += ticks(side * 455, -280, 280, 208, 14, side=-side, length=18)
    pieces += grille(0, -l + 118, 204, 330, 130, 6)
    pieces += _collar(l, 400, 200, 1) + _collar(-l, 400, 200, -1)
    return pieces


def fusion_core():
    """A tokamak round the turret: the plasma ring glows between sixteen field coils."""
    w, l = 900, 750
    major, minor, axis_z = 545, 92, 168
    pieces = _core_body(w, l, 290, CORE_TOP)
    pieces += _turret_ring()
    pieces.append(paint(Pos(0, 0, axis_z) * Torus(major, minor), style.GLOW, "plasma"))
    pieces.append(paint(ring(major - minor - 4, major - minor - 34, 60, 190), style.PLATE, "inner_wall"))
    for i in range(16):
        turn = Rot(0, 0, (i + 0.5) * 22.5)
        coil = turn * Pos(major, 0, axis_z) * Rot(90, 0, 0) * Cylinder(minor + 24, 96)
        pieces.append(paint(coil, style.COPPER if i % 2 else style.PANEL, "field_coil"))
        clamp = turn * Pos(major + 6, 0, axis_z + minor + 12) * Box(150, 44, 22, align=MIN_Z)
        pieces.append(paint(clamp, style.PLATE, "coil_clamp"))
    # Painted corner plates outside the torus, and the injectors on its axes.
    for sx in (-1, 1):
        for sy in (-1, 1):
            points = [(470, l - 50), (590, l - 50), (w - 66, 440), (w - 66, 300), (640, 330), (400, 590)]
            pieces.append(paint(slab([(sx * x, sy * y) for x, y in points], 150, 224, 14), style.TEAM, "livery"))
        injector = [cylinder_x(sx * 690, sx * 880, y, 170, 46, style.PLATE, "injector") for y in (-90, 90)]
        pieces += injector
        pieces += [cylinder_x(sx * 760, sx * 800, y, 170, 56, style.DARK, "injector_band") for y in (-90, 90)]
    pieces += _antenna_array(l - 72, 204, 380, 74, 10, 2)
    pieces += grille(0, -l + 74, 200, 380, 74, 4)
    pieces += _collar(l, 420, 190, 1) + _collar(-l, 420, 190, -1)
    return Compound(children=pieces, label="core_fusion")


def frame():
    """An open truss: two box beams, cross frames and braces round a pressurised spine
    tube, with a hardpoint plate on each flank."""
    half_width, half_length = 450, 400
    pieces = []
    for side in (-1, 1):
        x = side * 330
        pieces.append(block(x, 0, 20, 84, half_length * 2 - 60, 120, style.HULL, "longeron", 12))
        pieces.append(block(x, 0, 138, 34, half_length * 2 - 140, 8, style.TEAM, "livery"))
        # The hardpoint: where an engine or a canister hangs.
        pieces.append(block(side * 408, 0, 14, 80, 400, 132, style.PANEL, "hardpoint", 10))
        pieces.append(block(side * 440, 0, 34, 18, 300, 92, style.DARK, "hardpoint_seat"))
        pieces += hazard_strip(side * 408, 0, 145, 40, 330, 11, along_y=True)
        pieces += bolts([(side * 408, y) for y in (-182, 182)], 145, 11)
    pieces.append(cylinder_y(0, -half_length + 10, half_length - 10, 74, 74, style.PLATE, "spine_tube"))
    for y in (-270, -90, 90, 270):
        pieces.append(cylinder_y(0, y - 16, y + 16, 74, 84, style.DARK, "spine_ring"))
    for y in (-330, 0, 330):
        pieces.append(block(0, y, 40, 640, 46, 60, style.PANEL, "cross_frame", 8))
    for y0, y1 in ((-310, -20), (310, 20)):
        for side in (-1, 1):
            pieces.append(paint(rod((side * 290, y0, 96), (side * 90, y1, 96), 17), style.HULL, "brace"))
            pieces.append(paint(rod((side * 90, y0, 60), (side * 290, y1, 60), 13), style.DARK, "brace"))
    pieces += pipes([(-150, -380, 60), (-150, 380, 60)], 14)
    pieces += pipes([(150, -380, 60), (150, 380, 60)], 14, style.PEACH)
    pieces.append(block(190, 160, 90, 110, 130, 56, style.PANEL, "junction_box", 10))
    pieces.append(disc(-190, -165, 80, 58, 50, style.HULL, "accumulator", 14))
    pieces += _collar(half_length, 340, 150, 1) + _collar(-half_length, 340, 150, -1)
    return Compound(children=pieces, label="frame")


def cargo_pod():
    """A rack of four pressurised drums across the ship, two a side of the spine, with a
    level gauge over the top: the fill strip in its window."""
    half_width, half_length = 750, 400
    axis_z, radius = 150, 146
    pieces = [block(0, 0, 0, 340, half_length * 2 - 60, 250, style.PANEL, "spine", 20)]
    for side in (-1, 1):
        for y in (-198, 198):
            drum = [cylinder_x(side * 170, side * 716, y, axis_z, radius, style.PLATE, "drum")]
            drum.append(cylinder_x(side * 700, side * 738, y, axis_z, radius * 0.72, style.DARK, "drum_cap"))
            for x in (230, 430, 650):
                drum.append(cylinder_x(side * (x - 16), side * (x + 16), y, axis_z, radius + 9, style.DARK, "drum_band"))
            drum.append(cylinder_x(side * 486, side * 600, y, axis_z, radius + 4, style.TEAM, "livery"))
            pieces += drum
        # The rack: end rail, tie bars, and the clamp a canister hangs from.
        pieces.append(block(side * 722, 0, 60, 48, half_length * 2 - 90, 90, style.HULL, "end_rail", 10))
        for y in (-374, 0, 374):
            pieces.append(block(side * 440, y, 96, 560, 34, 70, style.HULL, "tie_bar", 8))
        pieces += hazard_strip(side * 722, 0, 150, 40, 190, 7, along_y=True)
    # The gauge: a glazed channel right across the pod's top, graduated along its edge.
    top = axis_z + radius
    pieces.append(block(0, 0, top - 40, 1290, 176, 34, style.PANEL, "gauge_body", 8))
    pieces.append(block(0, 0, top - 8, 1230, 116, 8, style.GLASS, "gauge_glass"))
    pieces.append(block(0, 0, top, 1200, 84, 12, style.CARGO[0], "cargo_fill"))
    for i in range(21):
        length = 26 if i % 5 == 0 else 14
        pieces.append(block(-600 + i * 60, 74 - length / 2 + 6, top - 4, 6, length, 5, style.MARK, "graduation"))
    pieces += _collar(half_length, 330, 240, 1) + _collar(-half_length, 330, 240, -1)
    return Compound(children=pieces, label="cargo_pod")


def stern():
    """A tapering machinery block between a pair of jet sponsons, with the engine's thrust
    ring at its back."""
    half_width, half_length = 550, 250
    outline = [(-430, half_length - 10), (430, half_length - 10), (430, -60), (320, -half_length + 8), (-320, -half_length + 8), (-430, -60)]
    pieces = [paint(slab(outline, 0, 176, 26), style.HULL, "body")]
    fin = [(236, 206), (404, 206), (404, -56), (300, -208), (236, -208)]
    for outline in (fin, mirrored(fin)):
        pieces.append(paint(slab(outline, 168, 192, 10), style.TEAM, "livery"))
    pieces += grille(0, 40, 176, 400, 280, 8)
    pieces.append(block(0, 40, 176, 44, 290, 26, style.PANEL, "spine"))
    for side in (-1, 1):
        sponson = [(side * 420, 150), (side * 548, 110), (side * 548, -110), (side * 420, -150)]
        pieces.append(paint(slab(sponson, 26, 168, 18), style.HULL, "sponson"))
        pieces.append(block(side * 486, 0, 166, 80, 130, 8, style.DARK, "sponson_hatch"))
        pieces += pipes([(side * 170, 190, 188), (side * 170, -150, 188), (side * 120, -230, 150)], 14)
    # Thrust ring and struts for the stern engine.
    pieces.append(block(0, -half_length + 24, 10, 440, 48, 190, style.DARK, "thrust_ring", 14))
    pieces += bolts([(x, -half_length + 24) for x in (-180, -90, 0, 90, 180)], 198, 11, 8, style.PLATE)
    pieces += _collar(half_length, 360, 170, 1)
    return Compound(children=pieces, label="stern")


def _nozzle(throat_y, exit_y, throat, mouth, z, petals=10, frame=None):
    """A nozzle along -Y: overlapping petals round a glowing throat that shows between them
    and past the exit, so it reads from above."""
    length = throat_y - exit_y
    place = Pos(0, throat_y, z) * Rot(90, 0, 0)
    if frame is not None:
        place = frame * place
    pieces = [paint(place * Cone(throat * 0.86, mouth * 0.86, length + 24, align=MIN_Z), style.GLOW, "plume")]
    slope = math.degrees(math.atan2(mouth - throat, length))
    middle = (throat + mouth) / 2
    for i in range(petals):
        width = math.tau * middle / petals * 0.74
        petal = Rot(0, 0, (i + 0.5) * 360 / petals) * Pos(middle, 0, length / 2) * Rot(0, slope, 0) * Box(14, width, length)
        pieces.append(paint(place * petal, style.PANEL if i % 2 else style.DARK, "petal"))
    pieces.append(paint(place * Pos(0, 0, -6) * Cylinder(throat + 16, 34, align=MIN_Z), style.DARK, "throat_ring"))
    pieces.append(paint(place * Pos(0, 0, length - 26) * ring(mouth + 12, mouth - 8, 20), style.PLATE, "exit_ring"))
    return pieces


def small_engine():
    """A slim nacelle: intake grille, one turbopump, a narrow nozzle."""
    z = 108
    pieces = [block(0, 60, 0, 280, 360, 176, style.HULL, "nacelle", 40)]
    pieces.append(block(0, 90, 172, 84, 250, 14, style.TEAM, "livery"))
    pieces += grille(0, 214, 60, 230, 40, 3, along_y=True)
    for side in (-1, 1):
        pieces.append(cylinder_y(side * 134, -70, 190, 88, 34, style.PANEL, "turbopump"))
        pieces.append(cylinder_y(side * 134, 20, 60, 88, 41, style.PEACH, "pump_band"))
        pieces.append(cylinder_y(side * 134, 186, 214, 88, 24, style.DARK, "pump_cap"))
    pieces += bolts([(sx * 84, y) for sx in (-1, 1) for y in (-80, 220)], 170, 8, 14)
    pieces.append(cylinder_y(0, -130, -60, z, 104, style.DARK, "gimbal_collar"))
    pieces += _nozzle(-104, -250, 58, 104, z, 9)
    return Compound(children=pieces, label="engine_small")


def engine_wing(side):
    """The wing that carries a flank engine: from the frame's flank at x = 0 to the engine's
    centre 1 m out, on the right (`side` 1) or the left (-1). The client stretches it to its
    span, so nothing on it is round from above. Its outline is `EngineWing`'s in
    `ship_stats.rs`."""
    # The swept leading and the trailing edge at `x`, `inset` from the outline.
    front = lambda x, inset=0: 350 - 0.2 * x - inset
    back = lambda x, inset=0: -250 + 0.05 * x + inset
    panel = lambda x0, x1, y0, y1: [(side * x0, y0(x0)), (side * x1, y0(x1)), (side * x1, y1(x1)), (side * x0, y1(x0))]
    pieces = [paint(slab(panel(0, 1000, back, front), 44, 118, 16), style.HULL, "wing")]
    # Team paint along the leading edge, a radiator behind it.
    pieces.append(paint(slab(panel(110, 890, lambda x: front(x, 150), lambda x: front(x, 34)), 112, 128, 6), style.TEAM, "livery"))
    pieces.append(paint(slab(panel(110, 890, lambda x: back(x, 40), lambda x: front(x, 190)), 112, 122), style.DARK, "radiator"))
    for i in range(12):
        x = 145 + i * 64.5
        low, high = back(x, 52), front(x, 202)
        pieces.append(block(side * x, (low + high) / 2, 118, 26, high - low, 10, style.PANEL, "radiator_fin"))
    # Ribs across it, and the root's fairing on the frame's hardpoint.
    for x in (370, 630):
        low, high = back(x, 14), front(x, 14)
        pieces.append(block(side * x, (low + high) / 2, 112, 22, high - low, 26, style.PLATE, "rib"))
    pieces.append(block(side * 45, 45, 30, 90, 560, 112, style.PANEL, "root_fairing", 10))
    # Propellant feeds to the engine, along the trailing edge.
    for inset, material in ((22, style.COPPER), (50, style.PEACH)):
        pieces.append(paint(rod((side * 10, back(10, inset), 124), (side * 980, back(980, inset), 124), 11), material, "feed"))
    return Compound(children=pieces, label="engine_wing")


def left_engine_wing():
    return engine_wing(-1)


def right_engine_wing():
    return engine_wing(1)


def _large_nacelle(front, back):
    """What the large and the vectored engine share: a broad housing with a ribbed
    combustion drum in it, flanked by two pumps."""
    middle, length = (front + back) / 2, front - back
    pieces = [block(0, middle, 0, 480, length, 150, style.HULL, "housing", 34)]
    pieces.append(cylinder_y(0, back - 30, front - 40, 132, 122, style.PLATE, "combustor"))
    for i in range(4):
        y = back + 10 + i * (length - 90) / 3
        pieces.append(cylinder_y(0, y - 12, y + 12, 132, 134, style.DARK, "combustor_rib"))
    for side in (-1, 1):
        pieces.append(block(side * 186, middle, 146, 76, length - 60, 26, style.TEAM, "livery", 8))
        pieces.append(cylinder_y(side * 262, back + 20, front - 30, 86, 34, style.PANEL, "pump"))
        pieces.append(cylinder_y(side * 262, middle - 26, middle + 26, 86, 40, style.PEACH, "pump_band"))
        pieces += pipes([(side * 262, back + 34, 110), (side * 150, back - 34, 150)], 13)
    return pieces


def large_engine():
    """A main engine: a wide bell behind a ribbed combustor."""
    pieces = _large_nacelle(290, 0)
    pieces.append(cylinder_y(0, -70, -20, 120, 138, style.DARK, "gimbal_collar"))
    pieces += _nozzle(-46, -300, 92, 196, 120, 14)
    return Compound(children=pieces, label="engine_large")


def double_engine():
    """Two bells side by side on one thrust frame, each behind its own ribbed combustor, fed
    by a pump between them."""
    front, back, spacing = 315, 10, 210
    middle, length = (front + back) / 2, front - back
    pieces = [block(0, middle, 0, 860, length, 130, style.HULL, "housing", 34)]
    for side in (-1, 1):
        x = side * spacing
        pieces.append(cylinder_y(x, back - 30, front - 40, 124, 104, style.PLATE, "combustor"))
        for i in range(4):
            y = back + 10 + i * (length - 90) / 3
            pieces.append(cylinder_y(x, y - 12, y + 12, 124, 115, style.DARK, "combustor_rib"))
        pieces.append(block(side * 378, middle, 126, 76, length - 60, 26, style.TEAM, "livery", 8))
        pieces.append(cylinder_y(x, -60, -14, 118, 112, style.DARK, "gimbal_collar"))
        pieces += [Pos(x, 0, 0) * piece for piece in _nozzle(-40, -325, 76, 162, 118, 11)]
        pieces += pipes([(side * 24, back + 40, 150), (side * 70, back - 36, 170), (side * 150, back - 36, 170)], 13)
    pieces.append(cylinder_y(0, back + 20, front - 30, 124, 46, style.PANEL, "pump"))
    pieces.append(cylinder_y(0, middle - 28, middle + 28, 124, 54, style.PEACH, "pump_band"))
    # The thrust frame that ties the bells together.
    pieces.append(block(0, -6, 40, 700, 36, 80, style.DARK, "thrust_frame", 8))
    return Compound(children=pieces, label="engine_double")


def vectored_engine():
    """The large engine on a gimbal: a ball joint in a yoke, swung by two rams, and a
    shrouded nozzle with vanes, longer than the plain bell."""
    pieces = _large_nacelle(365, 110)
    # The yoke's arms reach back either side of the ball.
    for side in (-1, 1):
        pieces.append(block(side * 208, 10, 60, 62, 300, 124, style.PLATE, "yoke_arm", 12))
        pieces.append(disc(side * 208, -96, 182, 40, 26, style.DARK, "trunnion", 6))
        pieces.append(paint(rod((side * 262, 110, 120), (side * 170, -200, 120), 19), style.COPPER, "ram"))
        pieces.append(paint(rod((side * 262, 130, 120), (side * 226, 0, 120), 29), style.DARK, "ram_body"))
    pieces.append(paint(Pos(0, -36, 126) * Sphere(136), style.DARK, "gimbal_ball"))
    pieces.append(paint(Pos(0, -36, 126) * Rot(90, 0, 0) * ring(146, 128, 26, -13), style.HAZARD, "gimbal_scale"))
    pieces += _nozzle(-130, -375, 96, 168, 122, 12)
    # The vane ring round the exit.
    for side in (-1, 1):
        pieces.append(block(side * 206, -282, 92, 40, 150, 60, style.PANEL, "vane", 8))
    return Compound(children=pieces, label="engine_vectored")


def basic_jets():
    """A pair of small nozzles flush on the flank."""
    pieces = [block(8, 0, 40, 26, 190, 112, style.PANEL, "plate", 6)]
    for y in (-46, 46):
        pieces.append(paint(Pos(10, y, 96) * Rot(0, 90, 0) * Cone(18, 34, 44, align=MIN_Z), style.DARK, "nozzle"))
        pieces.append(paint(Pos(46, y, 96) * Rot(0, 90, 0) * Cylinder(20, 10, align=MIN_Z), style.GLOW, "throat"))
    return Compound(children=pieces, label="jets_basic")


def strong_jets():
    """A boxy pod with one broad slotted nozzle the length of its side."""
    pieces = [block(52, 0, 18, 104, 296, 164, style.HULL, "pod", 20)]
    pieces.append(block(50, 0, 180, 52, 200, 10, style.TEAM, "livery"))
    pieces.append(block(116, 0, 44, 48, 270, 118, style.DARK, "shroud", 10))
    pieces.append(block(140, 0, 62, 30, 226, 82, style.GLOW, "throat"))
    for i in range(6):
        pieces.append(block(136, -112.5 + i * 45, 44, 48, 12, 116, style.PLATE, "vane"))
    for y in (-126, 126):
        pieces.append(cylinder_x(0, 96, y, 186, 12, style.COPPER, "feed"))
    return Compound(children=pieces, label="jets_strong")


def vectored_jets():
    """A drum that swivels in a fork, its nozzle standing out of it."""
    pieces = [block(14, 0, 20, 28, 290, 150, style.PANEL, "mount", 6)]
    for y in (-122, 122):
        pieces.append(block(62, y, 48, 112, 34, 104, style.PLATE, "fork", 10))
    pieces.append(cylinder_y(82, -102, 102, 102, 72, style.DARK, "drum"))
    for y in (-60, 60):
        pieces.append(cylinder_y(82, y - 12, y + 12, 102, 79, style.HAZARD, "drum_scale"))
    pieces.append(disc(82, 0, 150, 44, 32, style.TEAM, "livery", 8))
    pieces.append(paint(Pos(110, 0, 102) * Rot(0, 90, 0) * Cone(40, 62, 48, align=MIN_Z), style.PANEL, "nozzle"))
    pieces.append(paint(Pos(146, 0, 102) * Rot(0, 90, 0) * Cylinder(44, 20, align=MIN_Z), style.GLOW, "throat"))
    return Compound(children=pieces, label="jets_vectored")
