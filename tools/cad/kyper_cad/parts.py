"""Parts for the transport and the satellite. Each is built standing on its mount at the
origin, growing along +Z (see `common.py`); `place` moves it to where it goes."""

import math

from build123d import Axis, Box, Compound, Cylinder, Plane, Polygon, Pos, Rot, Sphere, chamfer, revolve

from . import style
from .common import MIN_Z, along_x, bolts_at, paint, pipe_run, rod, rounded_box


def _flange(width, height, thickness=12):
    """Square mounting plate with corner bolts: the interface the parts share."""
    plate = rounded_box(width, height, thickness, 6, top_chamfer=3)
    inset_x, inset_y = width / 2 - 12, height / 2 - 12
    corners = [(sx * inset_x, sy * inset_y) for sx in (-1, 1) for sy in (-1, 1)]
    return [paint(plate, style.PANEL, "flange"), *[paint(b, style.DARK, "bolt") for b in bolts_at(corners, 5, 3, thickness)]]


def bell_engine(radius=85, length=330):
    """Round main engine: ribbed cylinder housing and a revolved bell nozzle."""
    pieces = _flange(radius * 2 + 30, radius * 2 + 30)
    housing_length = length * 0.38
    housing = Pos(0, 0, 12) * Cylinder(radius, housing_length, align=MIN_Z)
    housing = chamfer(housing.faces().sort_by(Axis.Z)[-1].edges(), 10)
    pieces.append(paint(housing, style.HULL, "housing"))
    for i in range(3):
        rib = Pos(0, 0, 24 + i * housing_length * 0.28) * (Cylinder(radius + 5, 10, align=MIN_Z) - Cylinder(radius - 2, 10, align=MIN_Z))
        pieces.append(paint(rib, style.TEAL if i == 0 else style.DARK, "rib"))
    # Throat and gimbal ring.
    throat_z = 12 + housing_length
    throat = Pos(0, 0, throat_z) * Cylinder(radius * 0.45, 30, align=MIN_Z)
    ring = Pos(0, 0, throat_z + 6) * (Cylinder(radius * 0.62, 16, align=MIN_Z) - Cylinder(radius * 0.45, 16, align=MIN_Z))
    pieces += [paint(throat, style.DARK, "throat"), paint(ring, style.PANEL, "gimbal")]
    # Bell: revolved profile, thin wall, flaring to the exit.
    bell_z = throat_z + 26
    bell_length = length - housing_length - 38
    r0, r1, wall = radius * 0.45, radius * 1.05, 6
    steps = 12
    outer = [(r0 + (r1 - r0) * (t / steps) ** 0.6, bell_length * t / steps) for t in range(steps + 1)]
    inner = [(r - wall, z) for r, z in reversed(outer)]
    profile = Plane.XZ * Polygon(*outer, *inner, align=None)
    bell = Pos(0, 0, bell_z) * revolve(profile, Axis.Z)
    pieces.append(paint(bell, style.PANEL, "bell"))
    core = Pos(0, 0, bell_z + 2) * Cylinder(r0 - wall - 2, 4, align=MIN_Z)
    pieces.append(paint(core, style.GLOW, "core"))
    # Actuators from the housing to the bell.
    for angle in (45, 225):
        actuator = Rot(0, 0, angle) * Pos(radius * 0.7, 0, throat_z - 20) * Rot(0, -12, 0) * Cylinder(7, 80, align=MIN_Z)
        pieces.append(paint(actuator, style.DARK, "actuator"))
    return Compound(children=pieces, label="bell_engine")


def dish_antenna(radius=110, mast=150, tilt=35):
    """Parabolic dish on a mast with a yoke, its feed held on three struts."""
    pieces = _flange(90, 90)
    pieces.append(paint(Pos(0, 0, 12) * Cylinder(24, mast, align=MIN_Z), style.HULL, "mast"))
    pieces.append(paint(Pos(0, 0, 12 + mast * 0.3) * Cylinder(28, 12, align=MIN_Z), style.TEAL, "mast_band"))
    pivot_z = 12 + mast + 20
    yoke = Pos(0, 0, 12 + mast) * Box(36, 80, 34, align=MIN_Z)
    pieces.append(paint(chamfer(yoke.edges().filter_by(Axis.X), 5), style.PANEL, "yoke"))
    # The dish, revolved from a parabola and tilted about Y.
    focal = radius * 0.7
    wall = 5
    steps = 10
    outer = [(radius * t / steps, (radius * t / steps) ** 2 / (4 * focal)) for t in range(steps + 1)]
    inner = [(r, z + wall) for r, z in reversed(outer)]
    dish = revolve(Plane.XZ * Polygon(*outer, *inner, align=None), Axis.Z)
    hub = Cylinder(30, 24, align=MIN_Z)
    depth = radius ** 2 / (4 * focal)
    feed = Pos(0, 0, focal) * Cylinder(12, 30)
    struts = [rod((radius * 0.95 * math.cos(a), radius * 0.95 * math.sin(a), depth), (0, 0, focal - 10), 3) for a in (math.radians(d) for d in (90, 210, 330))]
    placed = Pos(0, 0, pivot_z + 20) * Rot(0, -tilt, 0)
    pieces += [paint(placed * dish, style.HULL, "dish"), paint(placed * hub, style.DARK, "hub")]
    pieces += [paint(placed * feed, style.PEACH, "feed")]
    pieces += [paint(placed * strut, style.DARK, "strut") for strut in struts]
    return Compound(children=pieces, label="dish_antenna")


def lattice_mast(height=380, girth=1.0):
    """Triangular lattice mast with whip antennas and a beacon on top. `girth` scales its
    cross-section, so tall masts on big hulls don't turn into threads."""
    g = girth
    pieces = _flange(90 * g, 90 * g)
    base = Pos(0, 0, 12) * Cylinder(36 * g, 30 * g, align=MIN_Z)
    pieces.append(paint(chamfer(base.faces().sort_by(Axis.Z)[-1].edges(), 6 * g), style.PANEL, "base"))
    corners = [(30 * g * math.cos(math.radians(a)), 30 * g * math.sin(math.radians(a))) for a in (90, 210, 330)]
    z0, z1 = 12 + 30 * g, 12 + 30 * g + height
    for x, y in corners:
        pieces.append(paint(rod((x, y, z0), (x, y, z1), 4 * g), style.HULL, "chord"))
    levels = max(3, round(height / (60 * g)))
    for level in range(levels + 1):
        z = z0 + height * level / levels
        for (ax, ay), (bx, by) in zip(corners, corners[1:] + corners[:1]):
            pieces.append(paint(rod((ax, ay, z), (bx, by, z), 2.5 * g), style.DARK, "brace"))
            if level < levels:
                pieces.append(paint(rod((ax, ay, z), (bx, by, z + height / levels), 2 * g), style.DARK, "diagonal"))
    pieces.append(paint(Pos(0, 0, z1) * Cylinder(34 * g, 14 * g, align=MIN_Z), style.PANEL, "cap"))
    pieces.append(paint(Pos(0, 0, z1 + 14 * g) * Sphere(11 * g), style.NAV_RED, "beacon"))
    for angle in (30, 150, 270):
        tip = (110 * g * math.cos(math.radians(angle)), 110 * g * math.sin(math.radians(angle)), z1 + 120 * g)
        pieces.append(paint(rod((0, 0, z1 + 8 * g), tip, 2.5 * g), style.DARK, "whip"))
    # A small dipole halfway up.
    pieces.append(paint(rod((-90 * g, 0, z0 + height * 0.55), (90 * g, 0, z0 + height * 0.55), 3 * g), style.PEACH, "dipole"))
    return Compound(children=pieces, label="lattice_mast")


def radiator(span=520, chord=240):
    """Radiator panel on a pylon: coolant tubes run out along +Z between two headers."""
    pieces = _flange(90, 90)
    pylon = chamfer((Pos(0, 0, 12) * Box(70, 40, 110, align=MIN_Z)).edges().filter_by(Axis.Z), 8)
    pieces.append(paint(pylon, style.PANEL, "pylon"))
    start = 130
    header_in = Pos(0, 0, start) * along_x(Cylinder(14, chord + 30))
    header_out = Pos(0, 0, start + span) * along_x(Cylinder(12, chord + 20))
    pieces += [paint(header_in, style.PEACH, "header"), paint(header_out, style.PEACH, "header")]
    plate = Pos(0, 0, start) * Box(chord, 6, span, align=MIN_Z)
    pieces.append(paint(plate, style.HULL, "plate"))
    tubes = 9
    for i in range(tubes):
        x = -chord / 2 + 14 + i * (chord - 28) / (tubes - 1)
        pieces.append(paint(Pos(x, 0, start) * Cylinder(6, span, align=MIN_Z), style.DARK, "tube"))
    # Stiffening ribs across the panel.
    for z in (start + span * 0.33, start + span * 0.66):
        pieces.append(paint(Pos(0, 0, z) * Box(chord + 6, 16, 10), style.PANEL, "rib"))
    # Supply lines from the pylon into the inlet header.
    for x in (-24, 24):
        pieces += [paint(piece, style.PEACH, "coolant_line") for piece in pipe_run([(x, 22, 30), (x, 22, start - 30), (x, 0, start)], 5)]
    return Compound(children=pieces, label="radiator")
