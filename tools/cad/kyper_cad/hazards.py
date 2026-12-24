"""Small machines adrift in the arena (`kyper_sim`): the mine, the seeker, the grappler,
the scavengers and their nest, the probes, the prospector and the decoy, and the Guards' ships, scouts and
probes.

Each is built to its sim body's radius in millimetres (noted at each), lying in the plane,
+Y forward if it has a front. Lights that show a state (a mine's warning light, a probe's
lamp, a nest's store) are the client's own, set into the sockets here. `team` is painted by
the client: a machine's accent, the Guards' glowing strips.
"""

import math

from build123d import Box, Compound, Cone, Cylinder, Pos, Rot, Sphere

from . import style
from .common import (
    MIN_Z,
    block,
    cylinder_y,
    disc,
    hazard_strip,
    paint,
    pipes,
    ring,
    rod,
    slab,
)


def _regular(radius, sides, turn=0.0):
    return [(radius * math.cos(math.radians(turn + i * 360 / sides)), radius * math.sin(math.radians(turn + i * 360 / sides))) for i in range(sides)]


def _prism(points, z0, z1, bevel=0.0):
    """Like `slab`, bevelled below too: a body seen from any side."""
    middle = (z0 + z1) / 2
    top = slab(points, middle, z1, bevel)
    return [top, Pos(0, 0, 2 * middle) * Rot(180, 0, 0) * slab([(x, -y) for x, y in points], middle, z1, bevel)]


def _around(count, build, turn=0.0):
    return [piece for i in range(count) for piece in build(Rot(0, 0, turn + i * 360 / count))]


MINE_RADIUS = 350


def mine():
    """A squat casing ringed with contact horns; its warning light sits in the iris on top."""
    r = MINE_RADIUS
    pieces = [paint(half, style.PANEL, "casing") for half in _prism(_regular(r * 0.72, 8, 22.5), -r * 0.55, r * 0.55, 60)]
    pieces.append(paint(ring(r * 0.8, r * 0.6, 70, -35), style.DARK, "belt"))
    pieces.append(paint(ring(r * 0.5, r * 0.34, 60, r * 0.52), style.DARK, "iris"))

    def horn(turn):
        out = turn * Pos(r * 0.7, 0, 0) * Rot(0, 90, 0)
        return [
            paint(out * Cone(46, 24, r * 0.2, align=MIN_Z), style.HULL, "horn"),
            paint(out * Pos(0, 0, r * 0.2) * Cylinder(15, r * 0.1, align=MIN_Z), style.ALERT, "contact"),
        ]

    pieces += _around(8, horn)
    pieces += _around(4, lambda turn: [paint(turn * Pos(r * 0.6, 0, r * 0.53) * Box(80, 26, 14, align=MIN_Z), style.HAZARD, "warning")], 45)
    pieces += _around(8, lambda turn: [paint(turn * Pos(r * 0.6, 0, r * 0.5) * Cylinder(11, 24, align=MIN_Z), style.PLATE, "bolt")], 22.5)
    return Compound(children=pieces, label="mine")


SEEKER_RADIUS = 400


def seeker():
    """A hunting drone that spins freely, so it is the same all round: red shell plates over
    a dark core, a thruster port between them, an eye on top and below."""
    r = SEEKER_RADIUS
    pieces = [paint(Sphere(r * 0.7), style.DARK, "core")]
    plate = [(r * 0.3, -r * 0.24), (r * 0.3, r * 0.24), (r * 0.72, r * 0.44), (r * 0.98, r * 0.16), (r * 0.98, -r * 0.16), (r * 0.72, -r * 0.44)]

    def shell(turn):
        found = [paint(turn * half, style.ALERT, "shell") for half in _prism(plate, -r * 0.42, r * 0.42, 70)]
        found.append(paint(turn * Pos(r * 0.6, 0, r * 0.41) * Box(r * 0.4, 18, 10, align=MIN_Z), style.MARK, "stripe"))
        found.append(paint(turn * Pos(r * 0.86, 0, r * 0.2) * Box(r * 0.2, 90, 40), style.DARK, "seam"))
        return found

    pieces += _around(4, shell)
    pieces += _around(4, lambda turn: [
        paint(turn * Pos(r * 0.6, 0, 0) * Rot(0, 90, 0) * Cone(44, 74, r * 0.26, align=MIN_Z), style.PANEL, "port"),
        paint(turn * Pos(r * 0.6, 0, 0) * Rot(0, 90, 0) * Cylinder(50, r * 0.28, align=MIN_Z), style.GLASS, "port_lens"),
    ], 45)
    for z in (1, -1):
        cap = Rot(0 if z > 0 else 180, 0, 0)
        pieces.append(paint(cap * ring(r * 0.3, r * 0.19, 60, r * 0.6), style.PANEL, "eye_ring"))
        pieces.append(paint(cap * Pos(0, 0, r * 0.5) * Sphere(r * 0.2), style.NAV_RED, "eye"))
    return Compound(children=pieces, label="seeker")


GRAPPLER_RADIUS = 450


def grappler():
    """A winch in a claw ring: three hooked claws round a cable drum, its emitter on top."""
    r = GRAPPLER_RADIUS
    pieces = [paint(half, style.PANEL, "body") for half in _prism(_regular(r * 0.55, 6), -r * 0.4, r * 0.45, 40)]
    pieces.append(paint(ring(r * 0.84, r * 0.68, 70, -35), style.TEAL, "claw_ring"))
    pieces.append(paint(ring(r * 0.42, r * 0.26, 70, r * 0.42), style.DARK, "emitter_ring"))

    def claw(turn):
        hook = [(r * 0.55, 60), (r * 0.9, 110), (r, 10), (r * 0.86, -190), (r * 0.72, -230), (r * 0.8, -40), (r * 0.55, -60)]
        return [
            *[paint(turn * half, style.HULL, "claw") for half in _prism(hook, -60, 60, 14)],
            paint(turn * Pos(r * 0.77, 30, 55) * Cylinder(34, 26, align=MIN_Z), style.DARK, "claw_pivot"),
            paint(turn * rod((r * 0.45, -70, 50), (r * 0.8, -50, 62), 16), style.COPPER, "claw_ram"),
        ]

    pieces += _around(3, claw, 90)
    pieces += _around(6, lambda turn: [paint(turn * Pos(r * 0.76, 0, 34) * Box(60, 16, 8, align=MIN_Z), style.MARK, "index")], 30)
    return Compound(children=pieces, label="grappler")


SCAVENGER_RADIUS = 500


def scavenger():
    """A salvage tug: a camera head over a winch, two hooked towing prongs, twin motors."""
    r = SCAVENGER_RADIUS
    hull = [(-r * 0.62, -r * 0.6), (r * 0.62, -r * 0.6), (r * 0.8, -r * 0.2), (r * 0.62, r * 0.45), (-r * 0.62, r * 0.45), (-r * 0.8, -r * 0.2)]
    pieces = [paint(half, style.HAZARD, "hull") for half in _prism(hull, -r * 0.42, r * 0.42, 50)]
    pieces.append(block(0, -r * 0.22, r * 0.4, r * 0.62, r * 0.44, 90, style.PANEL, "camera_head", 24))
    for x, radius in ((-r * 0.13, 58), (r * 0.15, 36)):
        pieces.append(disc(x, -r * 0.2, r * 0.4 + 88, radius + 12, 8, style.DARK, "bezel"))
        pieces.append(disc(x, -r * 0.2, r * 0.4 + 90, radius, 20, style.GLASS, "camera_lens", 8))
    pieces += hazard_strip(0, r * 0.38, r * 0.415, r * 1.1, 50, 10)
    pieces.append(paint(Pos(0, r * 0.5, 0) * ring(r * 0.36, r * 0.27, 60, r * 0.36), style.DARK, "emitter_ring"))
    for side in (-1, 1):
        prong = [(side * r * 0.44, r * 0.4), (side * r * 0.76, r * 0.4), (side * r * 0.84, r * 0.95), (side * r * 0.56, r * 1.28), (side * r * 0.42, r * 1.22), (side * r * 0.62, r * 0.9)]
        pieces += [paint(half, style.HULL, "prong") for half in _prism(prong, -r * 0.22, r * 0.22, 18)]
        pieces.append(block(side * r * 0.5, r * 1.2, -r * 0.24, 50, 46, r * 0.48, style.DARK, "prong_pad"))
        pieces.append(cylinder_y(side * r * 0.42, -r * 0.92, -r * 0.45, 0, r * 0.22, style.DARK, "motor"))
        pieces.append(cylinder_y(side * r * 0.42, -r * 0.95, -r * 0.9, 0, r * 0.15, style.GLOW, "motor_glow"))
        pieces.append(cylinder_y(side * r * 0.74, -r * 0.5, r * 0.2, r * 0.3, 22, style.COPPER, "cable"))
    return Compound(children=pieces, label="scavenger")


NEST_RADIUS = 1600


def nest():
    """The scavengers' hive: a hexagonal frame of scrap plating round an open pit, where
    the client draws what they hoard, with a docking bay on every other side."""
    r = NEST_RADIUS
    half = r * 0.3
    pieces = [block(0, 0, -half, r * 1.1, r * 1.1, 200, style.DARK, "floor")]
    for i in range(6):
        turn = Rot(0, 0, i * 60 + 30)
        reach = r * math.cos(math.radians(30))
        wall = [(r * 0.56, -r * 0.31), (reach - 20, -r * 0.47), (reach - 20, r * 0.47), (r * 0.56, r * 0.31)]
        pieces.append(paint(turn * slab(wall, -half, half - (0 if i % 2 else 90), 70), style.PANEL if i % 2 else style.HULL, "plating"))
        rib = Rot(0, 0, i * 60) * Pos(r * 0.8, 0, -half) * Box(r * 0.38, 130, half * 2 + 40, align=MIN_Z)
        pieces.append(paint(rib, style.DARK, "rib"))
        pieces.append(paint(Rot(0, 0, i * 60) * Pos(r * 0.8, 0, half + 40) * Box(r * 0.3, 50, 16, align=MIN_Z), style.HAZARD, "rib_mark"))
        top = half - (0 if i % 2 else 90)
        if i % 2:
            # A patched roof panel with a vent.
            pieces.append(paint(turn * Pos(r * 0.71, -r * 0.1, top - 4) * Rot(0, 0, 8) * Box(r * 0.2, r * 0.34, 18, align=MIN_Z), style.PEACH, "patch"))
            for k in range(4):
                pieces.append(paint(turn * Pos(r * 0.71, r * (0.12 + k * 0.055), top - 4) * Box(r * 0.2, 36, 20, align=MIN_Z), style.DARK, "vent"))
        else:
            # A docking bay: a dark mouth between guide rails.
            pieces.append(paint(turn * Pos(r * 0.76, 0, top - 8) * Box(r * 0.24, r * 0.4, 24, align=MIN_Z), style.DARK, "bay"))
            for side in (-1, 1):
                pieces.append(paint(turn * Pos(r * 0.76, side * r * 0.23, top) * Box(r * 0.26, 46, 90, align=MIN_Z), style.PLATE, "bay_rail"))
                pieces.append(paint(turn * Pos(r * 0.84, side * r * 0.23, top + 90) * Box(60, 60, 26, align=MIN_Z), style.LENS, "bay_lamp"))
    pieces.append(paint(ring(r * 0.56, r * 0.48, half + 60, 0), style.HULL, "pit_rim"))
    pieces += [paint(Rot(0, 0, i * 30) * Pos(r * 0.52, 0, half + 56) * Cylinder(24, 18, align=MIN_Z), style.DARK, "rim_bolt") for i in range(12)]
    # An antenna and a scrap boom off its corners.
    pieces.append(paint(rod((r * 0.45, -r * 0.6, half), (r * 0.62, -r * 0.8, half + 700), 22), style.HULL, "mast"))
    pieces += pipes([(-r * 0.75, r * 0.2, half), (-r * 0.62, 0, half + 130), (-r * 0.75, -r * 0.2, half)], 38)
    return Compound(children=pieces, label="nest")


PROBE_RADIUS = 250


def basic_probe():
    """A drifting sensor: a belted ball with three stub aerials; its lamp sits on top."""
    r = PROBE_RADIUS
    pieces = [paint(Sphere(r * 0.84), style.HULL, "ball"), paint(ring(r, r * 0.76, 60, -30), style.DARK, "belt")]
    pieces.append(paint(ring(r * 0.56, r * 0.36, 40, r * 0.6), style.PANEL, "lamp_ring"))
    pieces += _around(3, lambda turn: [
        paint(turn * rod((r * 0.7, 0, 0), (r * 1.45, 0, 60), 13), style.PLATE, "aerial"),
        paint(turn * Pos(r * 1.45, 0, 60) * Sphere(26), style.TEAM, "aerial_tip"),
        paint(turn * Pos(r * 0.9, 0, 0) * Box(90, 100, 90), style.PANEL, "aerial_root"),
    ], 90)
    pieces += _around(12, lambda turn: [paint(turn * Pos(r * 0.92, 0, 28) * Box(26, 10, 6, align=MIN_Z), style.MARK, "tick")])
    return Compound(children=pieces, label="probe_basic")


def drone_probe():
    """A self-flying probe: a hexagonal body between four ducted thrusters."""
    r = PROBE_RADIUS
    pieces = [paint(half, style.HULL, "body") for half in _prism(_regular(r * 0.86, 6, 30), -r * 0.34, r * 0.38, 26)]
    pieces.append(paint(ring(r * 0.56, r * 0.36, 60, r * 0.36), style.PANEL, "lamp_ring"))

    def duct(turn):
        return [
            paint(turn * Pos(r * 0.72, 0, 0) * Rot(0, 90, 0) * Cylinder(r * 0.3, r * 0.4, align=MIN_Z), style.PANEL, "duct"),
            paint(turn * Pos(r * 1.12, 0, 0) * Rot(0, 90, 0) * ring(r * 0.36, r * 0.22, r * 0.16), style.DARK, "duct_mouth"),
            paint(turn * Pos(r * 0.95, 0, r * 0.28) * Box(r * 0.2, r * 0.2, 14, align=MIN_Z), style.TEAM, "accent"),
        ]

    pieces += _around(4, duct)
    pieces += _around(4, lambda turn: [paint(turn * rod((r * 0.7, 0, 30), (r * 1.25, 0, 90), 11), style.PLATE, "aerial")], 45)
    return Compound(children=pieces, label="probe_drone")


def prospector():
    """A drone that looks for substances: a round body between four ducted thrusters, like the
    drone probe, under a wide detector hoop with coils on it."""
    r = PROBE_RADIUS
    pieces = [paint(half, style.PANEL, "body") for half in _prism(_regular(r * 0.78, 12), -r * 0.34, r * 0.34, 30)]
    pieces.append(paint(ring(r * 0.56, r * 0.36, 60, r * 0.32), style.DARK, "lamp_ring"))
    pieces.append(paint(ring(r * 1.72, r * 1.52, r * 0.16, r * 0.42), style.HULL, "hoop"))

    def duct(turn):
        return [
            paint(turn * Pos(r * 0.66, 0, 0) * Rot(0, 90, 0) * Cylinder(r * 0.28, r * 0.4, align=MIN_Z), style.PLATE, "duct"),
            paint(turn * Pos(r * 1.04, 0, 0) * Rot(0, 90, 0) * ring(r * 0.34, r * 0.2, r * 0.16), style.DARK, "duct_mouth"),
        ]

    def coil(turn):
        return [
            paint(turn * rod((r * 0.62, 0, r * 0.2), (r * 1.58, 0, r * 0.5), 14), style.PLATE, "strut"),
            paint(turn * Pos(r * 1.62, 0, r * 0.38) * Box(r * 0.3, r * 0.5, r * 0.26, align=MIN_Z), style.DARK, "coil"),
            paint(turn * Pos(r * 1.62, 0, r * 0.64) * Box(r * 0.16, r * 0.34, 12, align=MIN_Z), style.TEAM, "coil_light"),
        ]

    pieces += _around(4, duct)
    pieces += _around(4, coil, 45)
    return Compound(children=pieces, label="prospector")


DECOY_RADIUS = 300


def decoy():
    """A noise maker shaped like a tiny ship: an arrowhead of horn loudspeakers round its
    lamp, one motor at its tail."""
    r = DECOY_RADIUS
    body = [(0, r * 1.2), (r * 0.5, r * 0.3), (r * 0.42, -r * 0.7), (-r * 0.42, -r * 0.7), (-r * 0.5, r * 0.3)]
    pieces = [paint(half, style.PANEL, "body") for half in _prism(body, -r * 0.3, r * 0.34, 24)]
    pieces.append(paint(ring(r * 0.46, r * 0.3, 60, r * 0.32), style.DARK, "lamp_ring"))
    for side in (-1, 1):
        fin = [(side * r * 0.4, r * 0.25), (side * r * 1.16, -r * 0.5), (side * r * 1.16, -r * 0.78), (side * r * 0.4, -r * 0.5)]
        pieces += [paint(half, style.HULL, "fin") for half in _prism(fin, -24, 24, 8)]
        pieces.append(block(side * r * 0.78, -r * 0.3, 22, r * 0.5, 34, 10, style.TEAM, "accent"))
        pieces.append(paint(Pos(side * r * 0.86, -r * 0.66, 40) * Rot(90, 0, 0) * Cone(20, 52, 90, align=MIN_Z), style.DARK, "horn"))
    pieces.append(cylinder_y(0, -r * 1.0, -r * 0.66, 0, r * 0.24, style.DARK, "motor"))
    pieces.append(cylinder_y(0, -r * 1.05, -r * 0.98, 0, r * 0.17, style.GLOW, "motor_glow"))
    return Compound(children=pieces, label="decoy")


# --- The Guards --------------------------------------------------------------------------

# Half the width and the length the GuardShip's hull is built to; the client stretches it
# over the footprint of the ship's modules.
GUARD_HALF_WIDTH = 750
GUARD_LENGTH = 3300


def guard_ship():
    """An interceptor in black facets: a long blade of a fuselage, swept wings with a gap to
    it, and a keel spine. `team` is its glowing accent, `lamp.lens` its running lights.
    Centred on its footprint."""
    at = lambda across, along: (across * GUARD_HALF_WIDTH, (along - 0.5) * GUARD_LENGTH)
    pieces = []
    fuselage = [at(0, 1), at(0.13, 0.9), at(0.4, 0.56), at(0.36, 0.12), at(0.2, 0.02), at(-0.2, 0.02), at(-0.36, 0.12), at(-0.4, 0.56), at(-0.13, 0.9)]
    pieces.append(paint(slab(fuselage, 0, 200, 46), style.OBSIDIAN, "fuselage"))
    for side in (-1, 1):
        wing = [at(side * 0.44, 0.66), at(side * 1.0, 0.16), at(side * 0.98, 0.02), at(side * 0.8, 0.0), at(side * 0.42, 0.12)]
        pieces.append(paint(slab(wing, 30, 140, 26), style.OBSIDIAN, "wing"))
        flap = [at(side * 0.5, 0.42), at(side * 0.82, 0.16), at(side * 0.8, 0.06), at(side * 0.5, 0.14)]
        pieces.append(paint(slab(flap, 130, 160, 10), style.DARK, "wing_plate"))
        edge = [at(side * 0.46, 0.615), at(side * 0.5, 0.6), at(side * 0.94, 0.19), at(side * 0.9, 0.2)]
        pieces.append(paint(slab(edge, 136, 150), style.TEAM, "leading_edge"))
        canard = [at(side * 0.16, 0.86), at(side * 0.46, 0.76), at(side * 0.44, 0.72), at(side * 0.24, 0.74)]
        pieces.append(paint(slab(canard, 70, 120, 10), style.DARK, "canard"))
        for along in (0.2, 0.27, 0.34):
            x, y = at(side * 0.27, along)
            pieces.append(block(x, y, 192, 70, 90, 18, style.DARK, "gill", 6))
        x, y = at(side * 0.97, 0.09)
        pieces.append(block(x, y, 136, 60, 90, 60, style.LENS, "running_light", 14))
        x0, y0 = at(side * 0.2, 0.03)
        pieces.append(cylinder_y(x0, y0 - 60, y0 + 160, 96, 78, style.DARK, "exhaust"))
    spine = [at(0, 0.88), at(0.17, 0.7), at(0.12, 0.62), at(-0.12, 0.62), at(-0.17, 0.7)]
    pieces.append(paint(slab(spine, 190, 262, 24), style.DARK, "brow"))
    tail = [at(0.12, 0.3), at(0.16, 0.1), at(0.06, 0.05), at(-0.06, 0.05), at(-0.16, 0.1), at(-0.12, 0.3)]
    pieces.append(paint(slab(tail, 190, 270, 24), style.DARK, "tail_spine"))
    x, y = at(0, 0.18)
    pieces.append(block(x, y, 262, 56, GUARD_LENGTH * 0.13, 18, style.TEAM, "tail_strip"))
    for side in (-1, 1):
        half = [at(0, 0.83), at(side * 0.09, 0.71), at(side * 0.05, 0.69), at(0, 0.76)]
        pieces.append(paint(slab(half, 256, 278), style.TEAM, "eye"))
    return Compound(children=pieces, label="guard_ship")


# A scout's hull is drawn at this size (the client scales it to `GuardScoutConfig::radius`).
SCOUT_SIZE = 1000


def guard_scout():
    """A split kite: two swept blades either side of its lens, joined at the tail."""
    s = SCOUT_SIZE
    pieces = []
    for side in (-1, 1):
        blade = [(side * s * 0.05, s), (side * s * 0.62, -s * 0.2), (side * s * 0.5, -s * 0.42), (side * s * 0.16, -s * 0.1), (side * s * 0.12, s * 0.3)]
        pieces.append(paint(slab(blade, 0, s * 0.2, s * 0.03), style.OBSIDIAN, "blade"))
        inlay = [(side * s * 0.16, s * 0.6), (side * s * 0.46, -s * 0.1), (side * s * 0.4, -s * 0.16), (side * s * 0.18, s * 0.3)]
        pieces.append(paint(slab(inlay, s * 0.19, s * 0.23, s * 0.01), style.DARK, "inlay"))
    keel = [(-s * 0.18, s * 0.02), (s * 0.18, s * 0.02), (s * 0.1, -s * 0.6), (-s * 0.1, -s * 0.6)]
    pieces.append(paint(slab(keel, 0, s * 0.24, s * 0.03), style.DARK, "keel"))
    pieces.append(paint(Pos(0, s * 0.25, 0) * ring(s * 0.3, s * 0.21, s * 0.12, s * 0.12), style.PANEL, "lens_ring"))
    return Compound(children=pieces, label="guard_scout")


GUARD_PROBE_RADIUS = 1000


def guard_probe():
    """A listening buoy: a dark hexagonal drum with three folding vanes; `team` is the ring
    that flashes when it finds a ship."""
    r = GUARD_PROBE_RADIUS
    pieces = [paint(half, style.OBSIDIAN, "drum") for half in _prism(_regular(r * 0.94, 6), -r * 0.36, r * 0.36, r * 0.12)]
    pieces.append(paint(ring(r * 0.8, r * 0.7, r * 0.12, r * 0.32), style.TEAM, "signal_ring"))
    pieces += [paint(half, style.DARK, "cap") for half in _prism(_regular(r * 0.5, 6, 30), -r * 0.6, r * 0.62, r * 0.1)]
    pieces.append(paint(Pos(0, 0, r * 0.6) * Cylinder(r * 0.16, r * 0.16, align=MIN_Z), style.LENS, "lamp"))

    def vane(turn):
        outline = [(r * 0.8, -r * 0.1), (r * 1.7, -r * 0.05), (r * 1.7, r * 0.05), (r * 0.8, r * 0.1)]
        return [
            *[paint(turn * half, style.OBSIDIAN, "vane") for half in _prism(outline, -r * 0.09, r * 0.09, r * 0.02)],
            paint(turn * Pos(r * 1.0, 0, 0) * Box(r * 0.2, r * 0.34, r * 0.34), style.DARK, "vane_root"),
            paint(turn * rod((r * 1.6, -r * 0.3, 0), (r * 1.6, r * 0.3, 0), r * 0.035), style.PANEL, "dipole"),
        ]

    pieces += _around(3, vane, 90)
    return Compound(children=pieces, label="guard_probe")
