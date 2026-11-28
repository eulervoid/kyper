"""Derelicts: the wreck and the dead satellite that ships salvage (PLAN §6.7).

Both stay inside the outline and height the sim gives them (`DerelictKind` in
`kyper_sim/src/salvage.rs`), so what you see is what collides and casts shadows. Hatches
sit exactly at the sim's salvage spots.
"""

import math

from build123d import (
    Axis,
    Box,
    Compound,
    Cylinder,
    Keep,
    Plane,
    Polygon,
    Pos,
    Rot,
    Vector,
    chamfer,
    extrude,
    offset,
    split,
)

from . import parts, style
from .common import MIN_Z, beacon, face_frame, paint, pipe_run, place, ring, rod, rounded_box

# --- Wreck -----------------------------------------------------------------------------

# From `WRECK_OUTLINE` and `WRECK_HATCHES` (metres there, millimetres here).
WRECK_OUTLINE = [(0, 5500), (-1600, 3500), (-2000, -1000), (-1600, -5000), (1600, -5000), (2000, -1000), (1600, 3500)]
WRECK_HATCHES = [(-1750, 1500), (1750, 1500), (-1700, -3000), (1700, -3000)]
WRECK_HALF_HEIGHT = 1900
# The hull ends here; the engine bay behind it reaches the outline's rear edge.
WRECK_HULL_REAR = -4000
SKIN = 90


def _wreck_plan(inset):
    """The outline inset by `inset`, as a face, cut off at the hull's rear."""
    outline = Polygon(*WRECK_OUTLINE, align=None)
    face = offset(outline, amount=-inset) if inset else outline
    cut = split(extrude(face, 10), bisect_by=Plane(origin=(0, WRECK_HULL_REAR, 0), z_dir=(0, 1, 0)), keep=Keep.TOP)
    return cut.faces().sort_by(Axis.Z)[0]


def _wreck_hull():
    """A hollow hull: outer skin minus an inset core, chamfered into chines."""
    height = WRECK_HALF_HEIGHT * 2
    outer = Pos(0, 0, -WRECK_HALF_HEIGHT) * extrude(_wreck_plan(60), height, dir=(0, 0, 1))
    outer = chamfer(outer.faces().sort_by(Axis.Z)[0].edges(), 300)
    outer = chamfer(outer.faces().sort_by(Axis.Z)[-1].edges(), 200)
    inner_half = WRECK_HALF_HEIGHT - SKIN
    inner = Pos(0, 0, -inner_half) * extrude(_wreck_plan(60 + SKIN), inner_half * 2, dir=(0, 0, 1))
    inner = chamfer(inner.faces().sort_by(Axis.Z)[0].edges(), 260)
    inner = chamfer(inner.faces().sort_by(Axis.Z)[-1].edges(), 160)
    # Leave the rear open: the engine section tore away there.
    inner = inner + Pos(0, WRECK_HULL_REAR - 100, -inner_half + 300) * Box(2600, 400, inner_half * 2 - 700, align=MIN_Z)
    hull = outer - inner
    # Panel lines across the deck.
    for y in range(-3400, 4200, 900):
        hull -= Pos(0, y, WRECK_HALF_HEIGHT) * Box(4400, 14, 20)
    return hull, inner


def _breaches():
    """Jagged holes: irregular clusters of tilted boxes, cut through the skin."""
    clusters = [
        # Nose, top left: the impact that killed her.
        [((-700, 3300, 1700), (900, 1100, 700), (12, 8, 25)), ((-1000, 2700, 1600), (700, 900, 600), (-10, 14, -15)), ((-400, 2600, 1800), (500, 600, 500), (20, -6, 40))],
        # Right flank, between the hatches.
        [((1900, -700, 200), (500, 1400, 900), (4, -10, 8)), ((1850, -1500, -300), (500, 900, 700), (-12, 6, -20)), ((1950, 0, 500), (400, 700, 500), (8, 15, 30))],
        # Deck plates torn off over the middle.
        [((300, -1200, 1850), (1400, 1100, 300), (3, -4, 10)), ((900, -2100, 1850), (800, 700, 300), (-5, 6, -25))],
    ]
    cut = None
    for cluster in clusters:
        for (x, y, z), (sx, sy, sz), (rx, ry, rz) in cluster:
            box = Pos(x, y, z) * Rot(rx, ry, rz) * Box(sx, sy, sz)
            cut = box if cut is None else cut + box
    return cut


def _ribs(inner):
    """Transverse frames inside the hull, seen through the breaches."""
    pieces = []
    for y in range(-3700, 4800, 700):
        slab = Pos(0, y, 0) * Box(5000, 60, WRECK_HALF_HEIGHT * 2)
        section = inner & slab
        if section.volume < 1:
            continue
        hole = Pos(0, y, -800) * Box(1900, 80, 1600, align=MIN_Z)
        pieces.append(paint(section - hole, style.PANEL, "rib"))
    # Stringers along the hull under the deck.
    for x in (-1200, -400, 400, 1200):
        pieces.append(paint(Pos(x, 0, WRECK_HALF_HEIGHT - SKIN - 60) * Box(60, 8400, 120), style.DARK, "stringer"))
    # A deck inside, on the plane the ship flies in.
    pieces.append(paint(Pos(0, 0, -40) * (inner & Box(5000, 12000, 40)), style.DARK, "inner_deck"))
    return pieces


def _hatch(position, outward, along):
    """A salvage hatch on a flank: frame, door, wheel and a lamp for the client's blink."""
    frame = face_frame(position, outward, along)
    pieces = []
    surround = Box(820, 1000, 50, align=MIN_Z) - Box(680, 860, 50, align=MIN_Z)
    pieces.append(paint(frame * surround, style.PEACH, "hatch_frame"))
    door = rounded_box(660, 840, 30, 40, top_chamfer=10)
    pieces.append(paint(frame * door, style.PANEL, "hatch_door"))
    for x in (-250, 250):
        pieces.append(paint(frame * (Pos(x, 0, 30) * Box(40, 700, 14, align=MIN_Z)), style.DARK, "hatch_bar"))
    wheel = Pos(0, 0, 30) * (Cylinder(150, 30, align=MIN_Z) - Cylinder(120, 30, align=MIN_Z))
    pieces.append(paint(frame * wheel, style.DARK, "hatch_wheel"))
    for angle in (0, 60, 120):
        spoke = Pos(0, 0, 40) * Rot(0, 0, angle) * Box(260, 24, 16, align=MIN_Z)
        pieces.append(paint(frame * spoke, style.DARK, "hatch_spoke"))
    pieces.append(paint(frame * (Pos(0, 560, 0) * Box(140, 70, 60, align=MIN_Z)), style.GLASS, "hatch_lamp"))
    return pieces


def _flank(point):
    """Outward normal and along-hull direction of the outline edge nearest `point`."""
    px, py = point
    best = None
    for (ax, ay), (bx, by) in zip(WRECK_OUTLINE, WRECK_OUTLINE[1:] + WRECK_OUTLINE[:1]):
        edge = Vector(bx - ax, by - ay, 0)
        t = max(0.0, min(1.0, ((px - ax) * edge.X + (py - ay) * edge.Y) / edge.length ** 2))
        closest = Vector(ax, ay, 0) + edge * t
        distance = (closest - Vector(px, py, 0)).length
        if best is None or distance < best[0]:
            normal = Vector(edge.Y, -edge.X, 0).normalized()  # counter-clockwise outline: right of the edge is outside
            best = (distance, closest, normal, edge.normalized())
    _, closest, normal, along = best
    return closest - normal * 70, normal, along


def _engine_bay():
    """Behind the hull: one engine still hanging on, the other torn off."""
    pieces = []
    frame = Pos(0, WRECK_HULL_REAR - 80, 0) * Box(2700, 160, 2400)
    frame -= Pos(0, WRECK_HULL_REAR - 80, 0) * Box(2300, 200, 2000)
    pieces.append(paint(frame, style.DARK, "engine_frame"))
    # The surviving engine, knocked askew.
    engine = parts.bell_engine(radius=420, length=800)
    place(engine, (-750, WRECK_HULL_REAR - 100, 150), Vector(0.12, -1, -0.08), Vector(1, 0.1, 0))
    pieces.append(engine)
    # The other: a flange, a stump of throat and a torn half bell drifting off.
    flange = face_frame((750, WRECK_HULL_REAR - 160, 0), Vector(0, -1, 0), Vector(1, 0, 0))
    pieces.append(paint(flange * rounded_box(900, 900, 60, 30, top_chamfer=10), style.PANEL, "torn_flange"))
    stump = Cylinder(200, 300, align=MIN_Z) - Pos(0, 0, 300) * Rot(30, 0, 0) * Box(600, 600, 300)
    pieces.append(paint(flange * (Pos(0, 0, 60) * stump), style.SCORCH, "stump"))
    # Its bell, knocked loose and jammed sideways in the bay (it stays inside the
    # collider: what you see is what you hit).
    loose_bell = parts.bell_engine(radius=380, length=700)
    place(loose_bell, (450, WRECK_HULL_REAR - 520, -350), Vector(1, -0.15, 0.25), Vector(0, 1, 0.2))
    pieces.append(loose_bell)
    # Severed fuel lines hanging out of the bay.
    for x, droop in ((-300, -400), (100, -650), (450, -300)):
        line = [(x, WRECK_HULL_REAR + 200, 600), (x, WRECK_HULL_REAR - 300, 500), (x + 120, WRECK_HULL_REAR - 700, 500 + droop)]
        pieces += [paint(piece, style.PEACH, "severed_line") for piece in pipe_run(line, 40)]
    return pieces


def _wreck_topside():
    pieces = []
    # Bridge: a raised block near the nose, half its windows blown out.
    bridge = Pos(600, 2600, WRECK_HALF_HEIGHT - 100) * rounded_box(1400, 1300, 500, 60, top_chamfer=35)
    pieces.append(paint(bridge, style.HULL, "bridge"))
    for i, blown in enumerate((False, True, False, True, True)):
        pane = Pos(600 - 520 + i * 260, 3260, WRECK_HALF_HEIGHT + 150) * Box(220, 30, 180)
        pieces.append(paint(pane, style.SCORCH if blown else style.GLASS, "pane"))
    # A lattice mast bent over the deck.
    mast = parts.lattice_mast(height=1500, girth=3.5)
    place(mast, (-900, -2600, WRECK_HALF_HEIGHT), Vector(0.55, 0.25, 1), Vector(0, 1, 0))
    pieces.append(mast)
    # Distress beacons, still blinking: on the bridge roof and the stern deck.
    pieces += beacon((600, 2600, WRECK_HALF_HEIGHT + 400), style.NAV_RED, 200)
    pieces += beacon((0, -3600, WRECK_HALF_HEIGHT), style.NAV_RED, 180)
    # Faded stripes and a registration block.
    for x in (-1300, 1300):
        pieces.append(paint(Pos(x, -800, WRECK_HALF_HEIGHT) * Box(90, 4800, 6, align=MIN_Z), style.TEAL, "stripe"))
    for i in range(5):
        if i != 2:
            pieces.append(paint(Pos(-700 + i * 160, 600, WRECK_HALF_HEIGHT) * Box(110, 420, 6, align=MIN_Z), style.PEACH, "marking"))
    # Scorch marks around the breaches and on the deck.
    for (x, y), size, angle in (((-300, 2900), (1500, 900), 20), ((1100, -1200), (1000, 1400), -10), ((-600, -3300), (900, 700), 35)):
        pieces.append(paint(Pos(x, y, WRECK_HALF_HEIGHT - 5) * Rot(0, 0, angle) * Box(*size, 8, align=MIN_Z), style.SCORCH, "scorch"))
    # Radiator stubs on the deck edge, snapped off.
    for y in (-3500, -3100):
        pieces.append(paint(Pos(1450, y, WRECK_HALF_HEIGHT) * Rot(0, 25, 0) * Box(60, 260, 500, align=MIN_Z), style.DARK, "snapped_fin"))
    return pieces


def wreck():
    hull, inner = _wreck_hull()
    hull -= _breaches()
    pieces = [paint(hull, style.HULL, "hull"), *_ribs(inner), *_engine_bay(), *_wreck_topside()]
    for point in WRECK_HATCHES:
        position, normal, along = _flank(point)
        pieces += _hatch(position, normal, along)
    return Compound(children=pieces, label="wreck")


# --- Satellite -------------------------------------------------------------------------

SATELLITE_OUTLINE = [(0, 1000), (-850, 500), (-850, -500), (0, -1000), (850, -500), (850, 500)]
SATELLITE_HATCH = (0, 700)
SATELLITE_TOP = 360


def _hexagon(radius):
    """The satellite's hexagon (pointy at ±Y), scaled to `radius` at the points."""
    scale = radius / 1000
    return [(x * scale, y * scale) for x, y in SATELLITE_OUTLINE]


def satellite():
    """A dead satellite, designed for the top view: a dish facing up in the middle of six
    radial solar segments, a gold foil rim, corner thrusters. One segment is the hatch
    bay, one was blasted out."""
    pieces = []
    bus = Pos(0, 0, -480) * extrude(Polygon(*_hexagon(960), align=None), 480 + SATELLITE_TOP, dir=(0, 0, 1))
    bus = chamfer(bus.edges().filter_by(Axis.Z), 30)
    pieces.append(paint(bus, style.HULL, "bus"))
    # Gold foil: the lower body and a rim round the top deck.
    foil = Pos(0, 0, -500) * extrude(Polygon(*_hexagon(985), align=None), 420, dir=(0, 0, 1))
    pieces.append(paint(foil, style.FOIL, "foil"))
    rim = Pos(0, 0, SATELLITE_TOP) * (
        extrude(Polygon(*_hexagon(985), align=None), 50, dir=(0, 0, 1)) - extrude(Polygon(*_hexagon(860), align=None), 50, dir=(0, 0, 1))
    )
    pieces.append(paint(rim, style.FOIL, "foil_rim"))

    # Six radial segments between the dish and the rim, one per hexagon side.
    deck = SATELLITE_TOP
    corners = _hexagon(830)
    blasted_segment = 3  # rear right
    sides = list(zip(corners, corners[1:] + corners[:1]))
    for index, ((ax, ay), (bx, by)) in enumerate(sides):
        mid = Vector((ax + bx) / 2, (ay + by) / 2, 0)
        inner_a = Vector(ax, ay, 0) * 0.42
        inner_b = Vector(bx, by, 0) * 0.42
        outline = [(inner_a.X, inner_a.Y), (ax * 0.97, ay * 0.97), (bx * 0.97, by * 0.97), (inner_b.X, inner_b.Y)]
        segment = Pos(0, 0, deck) * extrude(Polygon(*outline, align=None), 20, dir=(0, 0, 1))
        if index == blasted_segment:
            # Blown out: a dark pit with torn cable ends and a scorch fan.
            pit = Pos(0, 0, deck - 200) * extrude(Polygon(*outline, align=None), 200, dir=(0, 0, 1))
            pieces.append(paint(pit, style.DARK, "pit"))
            for t in (0.3, 0.5, 0.7):
                start = inner_a + (Vector(ax, ay, 0) * 0.97 - inner_a) * t
                end = start + (mid - start) * 0.4 + Vector(0, 0, 160)
                pieces.append(paint(rod((start.X, start.Y, deck - 150), (end.X, end.Y, end.Z + deck - 100), 14), style.PEACH, "torn_cable"))
            scorch = Pos(mid.X * 0.7, mid.Y * 0.7, deck + 2) * Rot(0, 0, math.degrees(math.atan2(mid.Y, mid.X))) * Box(500, 700, 6, align=MIN_Z)
            pieces.append(paint(scorch, style.SCORCH, "scorch"))
            continue
        pieces.append(paint(segment, style.PANEL, "segment_frame"))
        # Solar cells on the segment, in two rows.
        for t0, t1 in ((0.08, 0.5), (0.55, 0.94)):
            p0a = inner_a + (Vector(ax, ay, 0) * 0.97 - inner_a) * t0
            p1a = inner_a + (Vector(ax, ay, 0) * 0.97 - inner_a) * t1
            p0b = inner_b + (Vector(bx, by, 0) * 0.97 - inner_b) * t0
            p1b = inner_b + (Vector(bx, by, 0) * 0.97 - inner_b) * t1
            inset = lambda p, q: p + (q - p) * 0.06
            cell = [inset(p0a, p0b), inset(p1a, p1b), inset(p1b, p1a), inset(p0b, p0a)]
            face = Polygon(*[(c.X, c.Y) for c in cell], align=None)
            pieces.append(paint(Pos(0, 0, deck + 20) * extrude(face, 8, dir=(0, 0, 1)), style.GLASS, "cell"))
    # Spokes between segments, from the hub to the rim's corners.
    for x, y in corners:
        pieces.append(paint(rod((x * 0.4, y * 0.4, deck + 15), (x * 0.98, y * 0.98, deck + 15), 18), style.DARK, "spoke"))

    # Hub ring and the dish facing up, tilted a little and cracked.
    pieces.append(paint(Pos(0, 0, deck) * ring(380, 300, 40), style.TEAL, "hub_ring"))
    dish = parts.dish_antenna(radius=300, mast=40, tilt=12)
    place(dish, (0, 0, deck), Vector(0, 0, 1), Vector(0.5, 0.86, 0))
    pieces.append(dish)

    # Hatch bay at the salvage spot, over the front corner where two segments meet.
    hx, hy = SATELLITE_HATCH
    z = deck + 30
    bay = Pos(hx, hy - 60, z) * Box(420, 300, 20, align=MIN_Z)
    frame = Pos(hx, hy - 60, z + 20) * (Box(380, 260, 14, align=MIN_Z) - Box(300, 180, 14, align=MIN_Z))
    door = Pos(hx, hy - 60, z + 20) * Box(296, 176, 8, align=MIN_Z)
    handle = Pos(hx, hy - 100, z + 28) * Box(130, 24, 18, align=MIN_Z)
    lamp = Pos(hx + 160, hy + 50, z + 20) * Box(50, 50, 30, align=MIN_Z)
    pieces += [paint(bay, style.PANEL, "hatch_bay"), paint(frame, style.PEACH, "hatch_frame"), paint(door, style.HULL, "hatch_door")]
    pieces += [paint(handle, style.DARK, "hatch_handle"), paint(lamp, style.GLASS, "hatch_lamp")]

    # Thruster blocks on four corners of the rim; one was torn off with the blast, and
    # the front corner holds the hatch.
    for index, (x, y) in enumerate(_hexagon(860)):
        if index in (0, 4):
            continue
        block = Pos(x * 0.94, y * 0.94, deck) * Rot(0, 0, math.degrees(math.atan2(y, x))) * Box(150, 150, 110, align=MIN_Z)
        pieces.append(paint(chamfer(block.edges().filter_by(Axis.Z), 20), style.PANEL, "rcs"))
        tip = Vector(x, y, 0) * 1.02
        pieces.append(paint(rod((x * 0.94, y * 0.94, deck + 55), (tip.X, tip.Y, deck + 55), 22), style.DARK, "rcs_nozzle"))
    # Navigation lights at the sides, and an instrument boom across the rear deck.
    # Red only: green blinking on a derelict is the salvage marker.
    pieces += beacon((-740, 0, deck), style.NAV_RED, 90)
    pieces += beacon((740, 0, deck), style.NAV_RED, 90)
    pieces.append(paint(rod((-150, -820, deck + 60), (520, -420, deck + 140), 16), style.HULL, "boom"))
    pieces.append(paint(Pos(520, -420, deck + 140) * Box(110, 110, 90), style.PEACH, "boom_sensor"))
    return Compound(children=pieces, label="satellite")
