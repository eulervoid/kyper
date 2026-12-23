"""Derelicts: the wreck and the dead satellite that ships salvage (PLAN §6.7).

Both stay inside the outline and height the sim gives them (`DerelictKind` in
`kyper_sim/src/salvage.rs`), so what you see is what collides and casts shadows. Hatches
sit exactly at the sim's salvage spots.
"""

import math
import random

from build123d import Axis, Box, Compound, Cylinder, Polygon, Pos, Rot, Vector, chamfer, extrude, scale

from . import modules, parts, style, turrets
from .common import MIN_Z, beacon, block, face_frame, hose, paint, pipe_run, pipes, place, ring, rod, slab

# --- Wreck -----------------------------------------------------------------------------
#
# A freighter from the days when ships had crews, made of the same modules as today's
# (`modules.py`), only bigger, and with a canopy and a bridge where those have sensors. Something blew up in her truss: it broke her back, tore the right engine off
# and blackened everything round it. What is left has been bleached by the star since.


def _crewed_bow():
    """The basic bow with a canopy: glass under three frames."""
    pieces = modules.bow_hull()
    canopy = [(-70, 232), (70, 232), (118, 40), (96, -130), (-96, -130), (-118, 40)]
    pieces.append(paint(slab(canopy, 180, 236, 30), style.GLASS, "canopy"))
    for y, width in ((140, 214), (30, 250), (-80, 224)):
        pieces.append(block(0, y, 196, width, 16, 44, style.PANEL, "canopy_frame"))
    pieces.append(block(0, 50, 200, 14, 350, 40, style.PANEL, "canopy_spine"))
    return Compound(children=pieces, label="crewed_bow")


def _crewed_core():
    """The large core with the bridge's window band at its front."""
    pieces = modules.large_core_hull()
    pieces.append(block(0, 540, 200, 330, 90, 24, style.GLASS, "bridge_window", 6))
    for x in (-82, 0, 82):
        pieces.append(block(x, 540, 200, 10, 98, 30, style.PANEL, "mullion"))
    return Compound(children=pieces, label="crewed_core")


# How much bigger than a player's ship she is.
WRECK_SCALE = 1.85
# The modules stand here, on a belly that reaches down to `WRECK_BOTTOM`.
WRECK_DECK = 1150
WRECK_BOTTOM = -1900
# Modules from the nose back: builder, and centre along the spine (their lengths add up).
WRECK_FRONT = [(_crewed_bow, 4667), (_crewed_core, 2633), (modules.cargo_pod, 690), (modules.frame, -790)]
WRECK_REAR = [(modules.frame, -790), (modules.frame, -2270), (modules.stern, -3472), (modules.large_engine, -4470)]
# The break: the rear hangs on by the left longeron, bent round it.
WRECK_BREAK_Y = -790
WRECK_BEND = Pos(-610, WRECK_BREAK_Y, 0) * Rot(0, 0, -7) * Pos(610, -WRECK_BREAK_Y, 0)
# Where it blew up, and a smaller hit on the left of the bow.
WRECK_BLAST = (620, -760)
WRECK_IMPACT = (-520, 4480)
# Where a splinter of her own truss opened the core's right reactor.
WRECK_GASH = (1060, 1980)
# From `WRECK_HATCHES` (metres there): on both sides of the cargo pod, behind the canopy
# and on the stern, with the deck's height under each.
WRECK_HATCHES = [((-850, 690), 0, 540), ((850, 690), 0, 540), ((0, 4100), 0, 375), ((-320, -3450), -7, 360)]

WEATHERED = {
    style.HULL: style.BLEACHED_HULL,
    style.PLATE: style.BLEACHED_PLATE,
    style.PANEL: style.BLEACHED_PANEL,
    style.TEAM: style.BLEACHED_PAINT,
    style.PEACH: style.BLEACHED_ORANGE,
    style.HAZARD: style.BLEACHED_YELLOW,
    style.COPPER: style.BLEACHED_COPPER,
    style.GLASS: style.BLEACHED_GLASS,
    # Her reactor and engines are dead.
    style.GLOW: style.SCORCH,
}
# Module pieces she lacks: the pod's gauge makes room for its hatches.
WRECK_MISSING = {"gauge_body", "gauge_glass", "cargo_fill", "graduation", "tick", "datum"}


def _enlarged(piece, factor):
    """`piece` scaled about the module's origin (`scale` keeps a shape's own origin where it is)."""
    move = piece.location.position * (factor - 1)
    return Pos(move.X, move.Y, move.Z) * scale(piece, factor)


def _burst(rng, centre, inner, outer, spikes, z0, z1):
    """A jagged star round `centre`: what a blast tears out, or where its soot lands."""
    points = []
    for i in range(spikes * 2):
        angle = math.tau * (i + rng.uniform(-0.3, 0.3)) / (spikes * 2)
        radius = rng.uniform(0.75, 1.2) * (outer if i % 2 else inner)
        points.append((centre[0] + radius * math.cos(angle), centre[1] + radius * math.sin(angle)))
    return slab(points, z0, z1)


def _solids(shape):
    return [] if shape is None else [solid for solid in shape.solids() if solid.volume > 500]


def _overlap(shape, area):
    """`shape & area`, with its solids in the same order in every build: `&` returns them in
    the order of their memory addresses."""
    overlap = shape & area
    if overlap is None or len(overlap.solids()) < 2:
        return overlap

    def position(solid):
        # Rounded, so that noise doesn't decide between solids level with each other.
        centre = solid.center()
        return (round(centre.X, 3), round(centre.Y, 3), round(centre.Z, 3))

    return Compound(sorted(overlap.solids(), key=position))


def _near(box, other):
    return box.min.X < other.max.X and box.max.X > other.min.X and box.min.Y < other.max.Y and box.max.Y > other.min.Y


class _Damage:
    """What happened to her, applied to every piece: holes, soot, flaked paint, and small
    parts near the blast flung off."""

    def __init__(self, rng):
        self.rng = rng
        top = 3000
        self.holes = [_burst(rng, WRECK_BLAST, 520, 1050, 9, 250, top), _burst(rng, WRECK_IMPACT, 150, 330, 7, 900, top), _burst(rng, WRECK_GASH, 190, 520, 7, 820, top)]
        self.scorch = [_burst(rng, WRECK_BLAST, 850, 1500, 11, WRECK_BOTTOM, top), _burst(rng, WRECK_IMPACT, 230, 460, 8, WRECK_BOTTOM, top), _burst(rng, WRECK_GASH, 300, 640, 9, WRECK_BOTTOM, top)]
        self.soot = [_burst(rng, WRECK_BLAST, 1150, 2350, 13, WRECK_BOTTOM, top), _burst(rng, WRECK_IMPACT, 330, 800, 9, WRECK_BOTTOM, top), _burst(rng, WRECK_GASH, 420, 950, 9, WRECK_BOTTOM, top)]
        flakes = [(-1100, 3450), (-1000, 1950), (1050, 3300), (900, 1900), (680, 4500), (-640, 4150), (640, 5000), (-650, -2100), (-700, -3500), (100, -3700), (560, 250), (-960, 300)]
        self.flakes = [_burst(rng, centre, 90, 260, 7, 0, top) for centre in flakes]

    def fling(self, piece):
        """A small piece near the blast: gone, or knocked away from it."""
        box = piece.bounding_box()
        centre = box.center()
        away = Vector(centre.X - WRECK_BLAST[0], centre.Y - WRECK_BLAST[1], 0)
        if box.diagonal > 900 or away.length > 1150:
            return piece
        if self.rng.random() < 0.6:
            return None
        turn = Rot(*[self.rng.uniform(-35, 35) for _ in range(3)])
        push = away.normalized() * self.rng.uniform(60, 220)
        return Pos(push.X, push.Y, 40) * Pos(centre.X, centre.Y, centre.Z) * turn * Pos(-centre.X, -centre.Y, -centre.Z) * piece

    def apply(self, piece, material, label):
        piece = self.fling(piece)
        if piece is None:
            return []
        solids = _solids(piece)
        for hole in self.holes:
            solids = self._split(solids, hole)[1]
        pieces = []
        layers = [(self.scorch, style.SCORCH), (self.soot, style.SOOT)]
        if material is style.TEAM:
            layers.append((self.flakes, style.PRIMER))
        for stains, stain in layers:
            for area in stains:
                stained, solids = self._split(solids, area)
                pieces += [paint(solid, stain, label) for solid in stained]
        return pieces + [paint(solid, WEATHERED.get(material, material), label) for solid in solids]

    @staticmethod
    def _split(solids, area):
        """`solids` inside and outside `area`."""
        inside, outside = [], []
        bounds = area.bounding_box()
        for solid in solids:
            if _near(solid.bounding_box(), bounds):
                inside += _solids(_overlap(solid, area))
                outside += _solids(solid - area)
            else:
                outside.append(solid)
        return inside, outside


def _material_of(piece):
    rgb = tuple(piece.color)[:3]
    return min(style.ALL, key=lambda material: sum((a - b) ** 2 for a, b in zip(tuple(material.color)[:3], rgb)))


def _section(built, keep_front):
    """The modules of one half of the wreck as (shape, material, label), cut off at the break."""
    pieces = []
    for build, y in built:
        for child in build().children:
            if child.label in WRECK_MISSING:
                continue
            shape = Pos(0, y, WRECK_DECK) * _enlarged(child, WRECK_SCALE)
            if build is modules.frame and y == WRECK_BREAK_Y:
                # Every beam snapped somewhere else.
                snapped = WRECK_BREAK_Y + (shape.center().X * 0.2 if keep_front else shape.center().X * -0.1)
                half = Pos(0, snapped + (2000 if keep_front else -2000), 0) * Box(9000, 4000, 9000)
                shape = _overlap(shape, half)
            pieces += [(solid, _material_of(child), child.label) for solid in _solids(shape)]
    return pieces


def _belly(front):
    """The hull under the modules, down to her keel."""
    deck = WRECK_DECK + 30
    if front:
        outlines = [
            ([(-330, 5420), (330, 5420), (590, 4850), (860, 3900), (-860, 3900), (-590, 4850)], style.HULL),
            ([(-1120, 3790), (1120, 3790), (1400, 3480), (1400, 1790), (1120, 1480), (-1120, 1480), (-1400, 1790), (-1400, 3480)], style.PANEL),
            ([(-1240, 1380), (1240, 1380), (1240, 0), (-1240, 0)], style.HULL),
            ([(-420, 20), (420, 20), (420, -620), (100, -760), (-420, -680)], style.DARK),
        ]
    else:
        outlines = [
            ([(-420, -900), (60, -1040), (420, -900), (420, -3000), (-420, -3000)], style.DARK),
            ([(-760, -3020), (760, -3020), (760, -3560), (560, -3920), (-560, -3920), (-760, -3560)], style.HULL),
        ]
    # Narrower towards the keel, with a dark seam between the strakes.
    levels = [(WRECK_BOTTOM, -900, 0.74, None), (-900, -800, 0.72, style.DARK), (-800, 260, 0.9, None), (260, 340, 0.88, style.DARK), (340, deck, 1.0, None)]
    pieces = []
    for outline, material in outlines:
        middle = sum(y for _, y in outline) / len(outline)
        for z0, z1, width, seam in levels:
            strake = [(x * width, middle + (y - middle) * (1 + width) / 2) for x, y in outline]
            pieces.append((slab(strake, z0, z1, 60 if seam is None else 0), seam or material, "belly"))
    return pieces


def _worn_deck(rng):
    """The core's deck plates: some gone, with the frames under them bare, some replaced
    long ago in another tone, and pocks where grit went in."""
    deck = WRECK_DECK + 206 * WRECK_SCALE
    pieces = []
    for x, y, width, length in ((-520, 3560, 330, 260), (-1190, 1830, 260, 330), (250, 1630, 420, 240)):
        pieces.append((Pos(x, y, deck - 6) * Box(width, length, 12, align=MIN_Z), style.DARK, "lost_plate"))
        for i in range(3):
            pieces.append((Pos(x + (i - 1) * width / 3, y, deck) * Box(26, length - 20, 16, align=MIN_Z), style.PANEL, "bare_frame"))
    for x, y, width, length in ((-330, 1640, 360, 250), (560, 3590, 300, 240), (0, 3290, 500, 130)):
        pieces.append((Pos(x, y, deck - 6) * Box(width, length, 20, align=MIN_Z), style.PLATE, "patch"))
    for _ in range(16):
        x, y = rng.uniform(-1250, 1250), rng.uniform(1700, 3500)
        size = rng.uniform(16, 42)
        pieces.append((Pos(x, y, deck - 8) * Cylinder(size, 18, align=MIN_Z), style.SOOT, "pock"))
    return pieces


def _torn_plates(rng):
    """Skin peeled outwards round both holes, and the ribs that show inside the big one."""
    pieces = []
    for (x, y), radius, count, size, base in ((WRECK_BLAST, 1020, 13, 330, WRECK_DECK + 40), (WRECK_IMPACT, 250, 9, 150, WRECK_DECK + 300), (WRECK_GASH, 360, 10, 230, WRECK_DECK + 370)):
        for i in range(count):
            angle = 360 * (i + rng.uniform(-0.3, 0.3)) / count
            px, py = x + radius * math.cos(math.radians(angle)), y + radius * math.sin(math.radians(angle))
            # Only where there is hull to peel off.
            if radius > 500 and (px > 1250 or -1500 < py < -100 and abs(px) > 500):
                continue
            length = size * rng.uniform(0.7, 1.3)
            petal = slab([(0, -size * 0.45), (0, size * 0.45), (length * 0.7, size * 0.2), (length, -size * 0.1), (length * 0.6, -size * 0.3)], 0, 22)
            shape = Pos(px, py, base) * Rot(0, 0, angle + rng.uniform(-15, 15)) * Rot(0, -rng.uniform(25, 65), 0) * petal
            pieces.append(paint(shape, rng.choice([style.BLEACHED_PLATE, style.SOOT, style.PRIMER]), "torn_plate"))
    for i, x in enumerate((-330, -60, 210)):
        rib = rod((x, -120, 700), (x + 160, -900 - i * 90, 860 + i * 60), 44)
        pieces.append(paint(rib, style.SOOT, "bent_rib"))
    # The longerons: the left one bent but whole, the right one snapped and splayed out.
    left = [(-610, -350, 1300), (-650, -790, 1330), (-655, -1250, 1300)]
    pieces += [paint(piece, style.BLEACHED_HULL, "bent_longeron") for piece in pipe_run(left, 62)]
    for points in ([(600, 40, 1300), (720, -260, 1360), (980, -420, 1480)], [(420, -1750, 1300), (600, -1420, 1380), (900, -1300, 1520)]):
        pieces += [paint(piece, style.SOOT, "splayed_longeron") for piece in pipe_run(points, 54)]
    return pieces


def _hoses():
    """Pipes and hoses the blast blew off: some still span the break, most end in the open."""
    copper, orange, pale, dark = style.BLEACHED_COPPER, style.BLEACHED_ORANGE, style.BLEACHED_PLATE, style.DARK
    runs = [
        # Across the break.
        ([(-260, -60, 1450), (-420, -520, 1560), (-150, -950, 1500), (-330, -1500, 1450)], 42, orange, 9),
        ([(-60, -40, 1420), (160, -560, 1300), (-80, -1000, 1380), (-120, -1600, 1420)], 34, dark, 0),
        # Out of the front half, hanging loose.
        ([(200, 60, 1450), (420, -380, 1600), (820, -500, 1680), (930, -880, 1620), (700, -1080, 1560)], 50, orange, 11),
        ([(330, 40, 1420), (680, -160, 1620), (1130, -240, 1660), (1420, -560, 1560), (1360, -900, 1450)], 30, dark, 0),
        ([(80, 0, 1430), (260, -500, 1650), (560, -640, 1720), (480, -860, 1660)], 26, copper, 0),
        ([(420, 80, 1430), (900, -60, 1650), (1260, 60, 1700), (1480, -180, 1600)], 36, pale, 7),
        # Out of the rear half and the stump of the engine that is gone.
        ([(180, -1700, 1420), (330, -1330, 1600), (760, -1260, 1660), (900, -1560, 1600), (1120, -1500, 1500)], 46, pale, 10),
        ([(500, -2050, 1400), (860, -1950, 1560), (1010, -2260, 1580), (840, -2540, 1520), (1010, -2760, 1420)], 44, orange, 9),
        ([(500, -2250, 1400), (780, -2330, 1520), (720, -2660, 1560), (560, -2830, 1500)], 28, dark, 0),
        ([(480, -2420, 1390), (700, -2200, 1580), (1080, -1980, 1600), (1240, -2160, 1500)], 24, copper, 0),
        # Out of the hole in the bow, over the cheek.
        ([(-480, 4460, 1420), (-620, 4620, 1640), (-800, 4500, 1600), (-860, 4260, 1480)], 24, orange, 5),
        ([(-560, 4440, 1420), (-640, 4240, 1620), (-560, 4040, 1620), (-690, 3900, 1600)], 17, dark, 0),
        # Out of the gash in the reactor.
        ([(1000, 2060, 1450), (780, 2240, 1720), (560, 2020, 1700), (640, 1760, 1600)], 34, orange, 7),
        ([(1080, 1900, 1430), (1250, 1640, 1700), (1130, 1420, 1690), (1290, 1240, 1600)], 26, dark, 0),
    ]
    pieces = []
    for points, radius, material, ribs in runs:
        pieces += hose(points, radius, material, ribs)
        # The torn end: a coupling, and wires splaying out of it.
        end, before = Vector(*points[-1]), Vector(*points[-2])
        out = (end - before).normalized()
        across = Vector(-out.Y, out.X, 0)
        pieces.append(paint(rod(end - out * radius, end + out * radius * 1.6, radius * 1.45), style.BLEACHED_PANEL, "coupling"))
        for spread in (-0.7, 0.1, 0.8):
            tip = end + (out + across * spread).normalized() * radius * 4.5
            size = max(12, radius * 0.32)
            wire = face_frame(end, tip - end, across) * Box(size, size, (tip - end).length, align=MIN_Z)
            pieces.append(paint(wire, copper, "wire"))
    # Rigid lines along the pod's rear and the rear truss, snapped off short.
    for points, radius in (
        ([(-1150, -40, 1330), (-700, -90, 1330), (-560, -330, 1330)], 34),
        ([(-1100, -110, 1290), (-820, -150, 1290), (-760, -420, 1400)], 26),
        ([(-260, -2900, 1500), (-300, -1900, 1500), (-120, -1560, 1580)], 30),
        ([(-60, -2900, 1510), (-90, -2100, 1510), (120, -1880, 1640)], 24),
    ):
        pieces += pipes(points, radius, copper)
    return pieces


def _wreck_hatches():
    """Hatches with a wheel, over what is left to salvage."""
    pieces = []
    for (x, y), angle, height in WRECK_HATCHES:
        base = Pos(x, y, WRECK_DECK + height - 40) * Rot(0, 0, angle)
        frame = Box(560, 480, 90, align=MIN_Z) - Pos(0, 0, 60) * Box(470, 390, 40, align=MIN_Z)
        pieces.append(paint(base * frame, style.BLEACHED_ORANGE, "hatch_frame"))
        pieces.append(paint(base * Pos(0, 0, 60) * Box(450, 370, 22, align=MIN_Z), style.BLEACHED_PANEL, "hatch_door"))
        pieces.append(paint(base * ring(110, 84, 26, 82), style.DARK, "hatch_wheel"))
        for turn in (0, 60, 120):
            pieces.append(paint(base * Pos(0, 0, 86) * Rot(0, 0, turn) * Box(190, 18, 14, align=MIN_Z), style.DARK, "hatch_spoke"))
        for side in (-1, 1):
            pieces.append(paint(base * Pos(side * 180, 245, 20) * Box(90, 40, 80, align=MIN_Z), style.DARK, "hatch_hinge"))
    return pieces


def _dead_turret():
    """Her cannon, slewed aside, its barrel bent up."""
    turret = Compound(children=[paint(_enlarged(child, 1.3), _material_of(child), child.label) for child in turrets.cannon_turret().children])
    pieces = []
    for child in turret.children:
        shape = Pos(0, 2633, WRECK_DECK + modules.CORE_TOP * WRECK_SCALE) * Rot(4, 5, 128) * child
        material = _material_of(child)
        pieces += [paint(solid, WEATHERED.get(material, material), child.label) for solid in _solids(shape)]
    return pieces


def wreck():
    rng = random.Random(11)
    damage = _Damage(rng)
    pieces = []
    for shape, material, label in _section(WRECK_FRONT, True) + _belly(True) + _worn_deck(rng):
        pieces += damage.apply(shape, material, label)
    rear = _section(WRECK_REAR, False) + _belly(False)
    # The left engine still hangs on the rear truss; of the right one its seat is left.
    for child in modules.small_engine().children:
        shape = Pos(-1130, -2270, WRECK_DECK) * _enlarged(child, WRECK_SCALE)
        rear += [(solid, _material_of(child), child.label) for solid in _solids(shape)]
    for shape, material, label in rear:
        pieces += damage.apply(WRECK_BEND * shape, material, label)
    pieces += _torn_plates(rng) + _hoses() + _wreck_hatches() + _dead_turret()
    # A distress light on the stern, still blinking.
    pieces += beacon((-880, -3560, WRECK_DECK + 330), style.NAV_RED, 70)
    return Compound(children=pieces, label="wreck")


# --- Satellite -------------------------------------------------------------------------

SATELLITE_OUTLINE = [(0, 1000), (-850, 500), (-850, -500), (0, -1000), (850, -500), (850, 500)]
SATELLITE_HATCH = (0, 700)
SATELLITE_TOP = 360
# The solar wings, in the plane, as the sim has them (`SATELLITE_*_WING` in `salvage.rs`,
# metres there). The left one lost its rear tip. The right one snapped: its inner panel
# still sits on the yoke, and what is left of the next one hangs on by the front hinge.
SATELLITE_LEFT_WING = [(-850, 110), (-1230, 570), (-3390, 570), (-3390, -60), (-2960, -570), (-1230, -570), (-850, -110)]
SATELLITE_RIGHT_WING = [(850, -110), (1230, -570), (1945, -570), (1945, 570), (1230, 570), (850, 110)]
SATELLITE_SNAPPED_WING = [(1935, 560), (2414, -446), (2722, -302), (2773, 582), (2525, 830)]
# A panel starts this far out on the yoke, and is this long along the wing and across it.
WING_ROOT = 1230
PANEL_LENGTH = 690
PANEL_CHORD = 1130
PANEL_PITCH = 720
# Columns of cells along the wing, rows across it.
PANEL_CELLS = (3, 4)
# The wings stuck turned about their booms, each its own way (degrees): the star and the lamps
# shine along the plane, so a flat panel would stay dark in most light.
LEFT_WING_TURN = Rot(11, 0, 0)
RIGHT_WING_TURN = Rot(-9, 0, 0)
# How the snapped panel lies: turned about its front hinge, its broken end up.
SNAPPED_HINGE = Pos(1945, 560, 0) * Rot(0, 0, 25) * Rot(0, -14, 0) * Pos(0, -PANEL_CHORD / 2, 0)


def _hexagon(radius):
    """The satellite's hexagon (pointy at ±Y), scaled to `radius` at the points."""
    scale = radius / 1000
    return [(x * scale, y * scale) for x, y in SATELLITE_OUTLINE]


def _wing_panel(torn_to=None, missing=(), cracked=(), sooty=()):
    """A solar panel from the origin along +X, its cells' face up: a pale frame round a grid
    of cells on a backing sheet. `torn_to` is the outline of what is left of it. Cells are
    (column, row), from the root and from the rear edge."""
    rng = random.Random(f"{torn_to}{missing}{cracked}")
    chord = PANEL_CHORD
    left = extrude(Polygon(*(torn_to or [(0, -chord / 2), (PANEL_LENGTH, -chord / 2), (PANEL_LENGTH, chord / 2), (0, chord / 2)]), align=None), 60, both=True)
    middle = Pos(PANEL_LENGTH / 2, 0, 0)
    rail = 38
    sheet = middle * Pos(0, 0, -24) * Box(PANEL_LENGTH - 10, chord - 10, 24, align=MIN_Z)
    frame = middle * Pos(0, 0, -34) * (Box(PANEL_LENGTH, chord, 60, align=MIN_Z) - Box(PANEL_LENGTH - 2 * rail, chord - 2 * rail, 60, align=MIN_Z))
    pieces = [paint(_overlap(sheet, left), style.PANEL, "panel_sheet"), paint(_overlap(frame, left), style.PLATE, "panel_frame")]
    columns, rows = PANEL_CELLS
    gap = 14
    length = (PANEL_LENGTH - 2 * rail - gap * (columns + 1)) / columns
    width = (chord - 2 * rail - gap * (rows + 1)) / rows
    for column in range(columns):
        for row in range(rows):
            x = rail + gap + length / 2 + column * (length + gap)
            y = -chord / 2 + rail + gap + width / 2 + row * (width + gap)
            at = Pos(x, y, 0)
            # None sits quite flat any more, so they glint one by one.
            cell = at * Rot(rng.uniform(-3, 3), rng.uniform(-3, 3), 0) * Pos(0, 0, -8) * Box(length, width, 22, align=MIN_Z)
            whole = (cell & left).volume > cell.volume * 0.999
            if (column, row) in missing:
                # The bare bed it was glued to, and its two contacts.
                pieces.append(paint(_overlap(at * Box(length, width, 3, align=MIN_Z), left), style.DARK, "cell_bed"))
                if whole:
                    pieces += [paint(at * Pos(0, side * width / 4, 3) * Box(length, 8, 4, align=MIN_Z), style.COPPER, "contact") for side in (-1, 1)]
            elif (column, row) in cracked:
                # Two shards, one of them crazed and lifted.
                a, b, slant = length / 2, width / 2, width * 0.2
                shard = extrude(Polygon((-a, -b), (a, -b), (a, slant - 10), (-a, -slant - 10), align=None), 14)
                lifted = extrude(Polygon((-a, -slant + 10), (a, slant + 10), (a, b), (-a, b), align=None), 14)
                pieces.append(paint(at * shard, style.SOLAR_CELL, "shard"))
                pieces.append(paint(at * Pos(0, 0, 6) * Rot(7, 0, 0) * lifted, style.BLEACHED_GLASS, "shard"))
            else:
                material = style.SOOT if (column, row) in sooty else style.SOLAR_CELL
                kept = cell if whole else _overlap(cell, left)
                if kept.volume > cell.volume * 0.1:
                    pieces.append(paint(kept, material, "cell"))
    return pieces


def _placed(location, pieces):
    return [paint(location * piece, _material_of(piece), piece.label) for piece in pieces]


def _yoke(side, turn):
    """The frame that holds a wing off the body: two legs from its drive to the first panel,
    turned about the boom like the wing."""
    root, foot = side * 850, side * WING_ROOT
    pieces = [paint(Pos(side * 865, 0, 0) * Box(90, 210, 150), style.DARK, "wing_drive")]
    for end in (-1, 1):
        pieces.append(paint(turn * rod((root, end * 70, 0), (foot, end * 500, 0), 30), style.HULL, "yoke_leg"))
    pieces.append(paint(turn * rod((side * 1060, -290, 0), (side * 1060, 290, 0), 20), style.HULL, "yoke_bar"))
    pieces += pipes([(side * 900, 20, 40), (side * 1060, 40, 40), (side * 1240, 40, 40)], 13)
    return pieces


def _wings():
    half = PANEL_CHORD / 2
    pieces = _yoke(-1, LEFT_WING_TURN) + _yoke(1, RIGHT_WING_TURN)
    # Left: three panels, stuck a little short of flat, so each takes the light its own way.
    # Built along +X and turned round, so what is their front here is the rear there.
    torn_tip = [(0, -half), (PANEL_LENGTH, -half), (PANEL_LENGTH, 70), (590, 160), (570, 290), (455, 330), (420, 455), (330, 430), (265, half), (0, half)]
    left = [
        (6, _wing_panel(missing=[(2, 3)], cracked=[(0, 1)])),
        (-8, _wing_panel(missing=[(1, 0), (2, 0)], cracked=[(2, 2)])),
        (6, _wing_panel(torn_to=torn_tip, missing=[(1, 2)], cracked=[(0, 0)])),
    ]
    z = 0
    for index, (fold, panel) in enumerate(left):
        pieces += _placed(LEFT_WING_TURN * Pos(-WING_ROOT - index * PANEL_PITCH, 0, z) * Rot(0, fold, 0) * Rot(0, 0, 180), panel)
        z += PANEL_PITCH * math.sin(math.radians(fold))
        if index < 2:
            hinge = -WING_ROOT - index * PANEL_PITCH - 705
            pieces += [paint(LEFT_WING_TURN * rod((hinge, y - 60, z), (hinge, y + 60, z), 24), style.DARK, "panel_hinge") for y in (-430, 0, 430)]
    # Right: the inner panel, and the one that broke off next to it.
    pieces += _placed(RIGHT_WING_TURN * Pos(WING_ROOT, 0, 0) * Rot(0, 3, 0), _wing_panel(missing=[(2, 0), (2, 1), (1, 0)], cracked=[(1, 2)], sooty=[(1, 1), (0, 0)]))
    stump = [(0, -half), (330, -half), (300, -470), (440, -380), (400, -270), (590, -120), (560, 10), (745, 225), (600, 300), (650, 420), (620, half), (0, half)]
    stump = [(min(x, PANEL_LENGTH), y) for x, y in stump]
    pieces += _placed(SNAPPED_HINGE, _wing_panel(torn_to=stump, missing=[(0, 0), (1, 2)], cracked=[(0, 2)], sooty=[(0, 1)]))
    pieces.append(paint(rod((1935, 440, 0), (1935, 555, 0), 28), style.DARK, "panel_hinge"))
    # Cables: one still strung across the break, one hanging loose from the inner panel.
    pieces += hose([(1880, 160, 40), (1980, 60, 70), (2080, 150, 60), (2200, 90, 110)], 16, style.COPPER)
    pieces += hose([(1890, -210, 40), (1985, -260, 60), (1960, -370, 20), (2010, -470, 50)], 16, style.PEACH)
    return pieces


def satellite():
    """A dead satellite, designed for the top view: a dish facing up in the middle of six
    radial solar segments, a gold foil rim, corner thrusters. One segment is the hatch
    bay, one was blasted out. A solar wing on each side, both broken, the right one worse:
    it is on the side of the blast."""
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

    pieces += _wings()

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
            pieces.append(paint(Pos(0, 0, deck + 20) * extrude(face, 8, dir=(0, 0, 1)), style.SOLAR_CELL, "cell"))
    # Instruments round the hub: star trackers, a bus box, a gold radiator.
    for angle, material in ((20, style.PANEL), (75, style.PLATE), (160, style.PANEL), (200, style.PLATE), (250, style.PANEL)):
        turn = Rot(0, 0, angle)
        pieces.append(paint(turn * Pos(345, 0, deck + 40) * Box(90, 70, 60, align=MIN_Z), material, "instrument"))
        pieces.append(paint(turn * Pos(392, 0, deck + 70) * Rot(0, 90, 0) * Cylinder(20, 26, align=MIN_Z), style.GLASS, "tracker_lens"))
    for i in range(24):
        tick = Rot(0, 0, i * 15) * Pos(360, 0, deck + 40) * Box(26, 8, 5, align=MIN_Z)
        pieces.append(paint(tick, style.MARK, "graduation"))
    # Cell busbars, following each hexagon side.
    for (ax, ay), (bx, by) in sides:
        pieces.append(paint(rod((ax * 0.66, ay * 0.66, deck + 30), (bx * 0.66, by * 0.66, deck + 30), 9), style.COPPER, "busbar"))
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
