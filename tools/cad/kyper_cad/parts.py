"""Add-on parts. Each is built standing on its mount at the origin, growing along +Z,
with +X along the hull (see `common.py`)."""

import math

from build123d import Axis, Box, Cylinder, Plane, Polygon, Pos, Rectangle, Rot, Sphere, chamfer, fillet, loft, revolve

from . import style
from .common import MIN_Z, assemble, along_x, bolt_circle, bolts_at, paint, pipe_run, rod, rounded_box


def _flange(width, height, thickness=12):
    """Square mounting plate with corner bolts: the interface every part shares."""
    plate = rounded_box(width, height, thickness, 6, top_chamfer=3)
    inset_x, inset_y = width / 2 - 12, height / 2 - 12
    corners = [(sx * inset_x, sy * inset_y) for sx in (-1, 1) for sy in (-1, 1)]
    return [paint(plate, style.PANEL, "flange"), *[paint(b, style.DARK, "bolt") for b in bolts_at(corners, 5, 3, thickness)]]


def cap(size=90):
    """Cover for an unused socket."""
    plate = rounded_box(size, size, 8, 8, top_chamfer=3)
    plate -= Pos(0, 0, 8) * Box(size - 34, 4, 4)
    inset = size / 2 - 11
    corners = [(sx * inset, sy * inset) for sx in (-1, 1) for sy in (-1, 1)]
    return assemble("cap", [paint(plate, style.PANEL, "cap"), *[paint(b, style.DARK, "bolt") for b in bolts_at(corners, 4, 3, 8)]])


def block_engine(width=170, height=150, length=270):
    """Square main engine: boxy housing with radiator fins and a square nozzle."""
    pieces = _flange(width + 30, height + 30)
    housing_length = length * 0.55
    housing = Pos(0, 0, 12) * rounded_box(width, height, housing_length, 14, top_chamfer=8)
    # Panel seams around the housing.
    for z in (12 + housing_length * 0.35, 12 + housing_length * 0.7):
        housing -= Pos(0, 0, z) * (Box(width + 10, height + 10, 4) - Box(width - 8, height - 8, 4))
    pieces.append(paint(housing, style.HULL, "housing"))
    # Radiator fins on both flanks.
    fin_count = 6
    for side in (-1, 1):
        for i in range(fin_count):
            y = -height * 0.35 + i * (height * 0.7 / (fin_count - 1))
            fin = Pos(side * (width / 2 + 9), y, 30) * Box(18, 5, housing_length * 0.75, align=MIN_Z)
            pieces.append(paint(fin, style.DARK, "fin"))
    # Accent band near the flange.
    band = Pos(0, 0, 22) * (Box(width + 6, height + 6, 14, align=MIN_Z) - Box(width - 10, height - 10, 14, align=MIN_Z))
    pieces.append(paint(band, style.TEAL, "band"))
    # Square nozzle: a flared shell with a glowing core inside.
    nozzle_z = 12 + housing_length
    nozzle_length = length - housing_length - 12
    inner_w, inner_h = width * 0.72, height * 0.72
    outer = _frustum(width * 0.8, height * 0.8, width * 0.96, height * 0.96, nozzle_length)
    cavity = Pos(0, 0, 10) * _frustum(inner_w * 0.85, inner_h * 0.85, inner_w * 1.14, inner_h * 1.14, nozzle_length)
    nozzle = Pos(0, 0, nozzle_z) * (outer - cavity)
    pieces.append(paint(nozzle, style.PANEL, "nozzle"))
    core = Pos(0, 0, nozzle_z + 10) * Box(inner_w * 0.85, inner_h * 0.85, 4, align=MIN_Z)
    pieces.append(paint(core, style.GLOW, "core"))
    return assemble("block_engine", pieces)


def _frustum(w0, h0, w1, h1, length):
    """A rectangular frustum from w0×h0 at z = 0 to w1×h1 at z = length."""
    return loft([Rectangle(w0, h0), Pos(0, 0, length) * Rectangle(w1, h1)])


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
    return assemble("bell_engine", pieces)


def tank(length=480, radius=75):
    """Fuel tank on a saddle, lying along +X."""
    pieces = _flange(110, 110)
    axis_z = 12 + 30 + radius
    for x in (-length * 0.3, length * 0.3):
        saddle = Pos(x, 0, 12) * Box(34, radius * 1.5, 30 + radius * 0.8, align=MIN_Z)
        saddle -= Pos(x, 0, axis_z) * along_x(Cylinder(radius + 2, 40))
        saddle = chamfer(saddle.edges().filter_by(Axis.X), 4)
        pieces.append(paint(saddle, style.PANEL, "saddle"))
    # Strut from the flange to the saddles.
    strut = Pos(0, 0, 12) * Box(length * 0.6 + 34, 40, 24, align=MIN_Z)
    pieces.append(paint(chamfer(strut.edges().filter_by(Axis.X), 5), style.DARK, "strut"))
    body = Pos(0, 0, axis_z) * along_x(Cylinder(radius, length))
    body = fillet(body.edges(), radius * 0.55)
    pieces.append(paint(body, style.HULL, "tank"))
    for x in (-length * 0.3, 0, length * 0.3):
        band = Pos(x, 0, axis_z) * along_x(Cylinder(radius + 3, 16) - Cylinder(radius - 4, 16))
        pieces.append(paint(band, style.PEACH if x == 0 else style.DARK, "band"))
    valve = Pos(length / 2 - radius * 0.2, 0, axis_z) * along_x(Cylinder(14, radius * 0.6, align=MIN_Z))
    pipe = Pos(0, radius * 0.75, axis_z + radius * 0.55) * along_x(Cylinder(6, length * 0.7))
    pieces += [paint(valve, style.DARK, "valve"), paint(pipe, style.DARK, "pipe")]
    return assemble("tank", pieces)


def solar_panel(span=620, chord=280):
    """Solar array on a pylon, reaching out along +Z, flat in the XZ plane."""
    pieces = _flange(90, 90)
    pylon = Pos(0, 0, 12) * Box(70, 44, 130, align=MIN_Z)
    pylon = chamfer(pylon.edges().filter_by(Axis.Z), 8)
    pieces.append(paint(pylon, style.HULL, "pylon"))
    hinge = Pos(0, 0, 150) * along_x(Cylinder(24, 110))
    pieces.append(paint(hinge, style.DARK, "hinge"))
    # Frame with cell pockets on the top (+Y) face.
    frame_start = 170
    frame = Pos(0, 0, frame_start) * Box(chord, 14, span, align=MIN_Z)
    frame = chamfer(frame.edges().filter_by(Axis.Y), 6)
    columns, rows, gap = 6, 3, 10
    cell_z = (span - gap * (columns + 1)) / columns
    cell_x = (chord - gap * (rows + 1)) / rows
    for column in range(columns):
        for row in range(rows):
            x = -chord / 2 + gap + cell_x / 2 + row * (cell_x + gap)
            z = frame_start + gap + column * (cell_z + gap)
            for face in (1, -1):
                frame -= Pos(x, face * 7, z) * Box(cell_x, 6, cell_z, align=MIN_Z)
                cell = Pos(x, face * 5, z) * Box(cell_x - 2, 2, cell_z - 2, align=MIN_Z)
                pieces.append(paint(cell, style.SOLAR_CELL, "cell"))
    pieces.append(paint(frame, style.PANEL, "frame"))
    tip = Pos(0, 0, frame_start + span) * Box(chord, 18, 12, align=MIN_Z)
    pieces.append(paint(chamfer(tip.edges().filter_by(Axis.Y), 4), style.TEAL, "tip"))
    return assemble("solar_panel", pieces)


def turret(riser=60):
    """Twin-barrel turret on a turning ring, aiming along +X, lifted by `riser` so the
    barrels clear the deck. Records the space it sweeps when turning (`sweeps`)."""
    pieces = []
    base = Cylinder(92, 12, align=MIN_Z)
    base = chamfer(base.faces().sort_by(Axis.Z)[-1].edges(), 3)
    pieces.append(paint(base, style.DARK, "ring"))
    pieces += [paint(b, style.PANEL, "bolt") for b in bolt_circle(82, 12, 4, 3, 12)]
    # Pedestal: a column with cable conduits and a teal band.
    pedestal = Pos(0, 0, 12) * Cylinder(56, riser, align=MIN_Z)
    pieces.append(paint(pedestal, style.HULL, "pedestal"))
    pieces.append(paint(Pos(0, 0, 12 + riser * 0.35) * (Cylinder(58, 10, align=MIN_Z) - Cylinder(50, 10, align=MIN_Z)), style.TEAL, "pedestal_band"))
    for angle in (110, 250):
        conduit = Rot(0, 0, angle) * Pos(60, 0, 12) * Cylinder(7, riser, align=MIN_Z)
        pieces.append(paint(conduit, style.DARK, "conduit"))
    lift = 12 + riser
    table = Pos(0, 0, lift) * Cylinder(72, 26, align=MIN_Z)
    table = chamfer(table.faces().sort_by(Axis.Z)[-1].edges(), 8)
    pieces.append(paint(table, style.PANEL, "turntable"))
    # Housing, sloped at the front.
    top = lift + 24 + 70
    housing = Pos(-10, 0, lift + 24) * rounded_box(160, 116, 70, 16, top_chamfer=10)
    housing -= Pos(70, 0, top) * Rot(0, 30, 0) * Box(80, 140, 60)
    housing -= Pos(-10, 0, top) * Box(110, 4, 6)
    pieces.append(paint(housing, style.HULL, "housing"))
    pieces.append(paint(Pos(-55, 0, top) * Box(30, 100, 2, align=MIN_Z), style.PEACH, "stripe"))
    # Barrels with cooling sleeves and muzzle brakes.
    barrel_z = lift + 64
    reach = 352
    for y in (-30, 30):
        barrel = Pos(40, y, barrel_z) * along_x(Cylinder(11, 300, align=MIN_Z))
        sleeve = Pos(50, y, barrel_z) * along_x(Cylinder(17, 110, align=MIN_Z))
        for i in range(4):
            sleeve -= Pos(70 + i * 22, y, barrel_z + 17) * Box(10, 40, 8)
        brake = Pos(330, y, barrel_z) * Box(44, 30, 30)
        brake = chamfer(brake.edges().filter_by(Axis.X), 4)
        brake -= Pos(330, y, barrel_z) * Box(10, 40, 14)
        pieces += [paint(barrel, style.DARK, "barrel"), paint(sleeve, style.PANEL, "sleeve"), paint(brake, style.TEAL, "muzzle")]
    # Sensor pod on the side with a lens.
    pod = chamfer((Pos(-30, 70, barrel_z - 6) * Box(60, 24, 36)).edges(), 4)
    lens = Pos(0, 70, barrel_z - 6) * along_x(Cylinder(9, 4, align=MIN_Z))
    pieces += [paint(pod, style.PANEL, "sensor"), paint(lens, style.GLASS, "sensor_lens")]
    part = assemble("turret", pieces)
    # (radius, bottom, top) of the cylinders swept when turning, above the mount.
    part.sweeps = [(110, lift, top), (reach + 8, barrel_z - 18, barrel_z + 18)]
    return part


def sphere_tank(radius=95, count=1):
    """Spherical tanks on legs, in a row along +X, with fuel lines into the flange."""
    spacing = radius * 2 + 30
    length = spacing * (count - 1)
    pieces = _flange(120 + length, 120)
    if count > 1:
        beam = Pos(0, 0, 12) * Box(length + 60, 44, 22, align=MIN_Z)
        pieces.append(paint(chamfer(beam.edges().filter_by(Axis.X), 5), style.PANEL, "beam"))
    center_z = 12 + 50 + radius
    centers = [-length / 2 + i * spacing for i in range(count)]
    for x in centers:
        pieces.append(paint(Pos(x, 0, center_z) * Sphere(radius), style.HULL, "sphere"))
        band = Pos(x, 0, center_z - 7) * (Cylinder(radius + 4, 14, align=MIN_Z) - Cylinder(radius - 6, 14, align=MIN_Z))
        pieces.append(paint(band, style.TEAL, "equator"))
        # Four legs from the base to just below the equator.
        for angle in (45, 135, 225, 315):
            foot = (x + 40 * math.cos(math.radians(angle)), 40 * math.sin(math.radians(angle)), 12)
            reach = radius * 0.93
            knee = (x + reach * math.cos(math.radians(angle)), reach * math.sin(math.radians(angle)), center_z - radius * 0.35)
            pieces.append(paint(rod(foot, knee, 7), style.DARK, "leg"))
            pieces.append(paint(Pos(*knee) * Box(18, 18, 10), style.PANEL, "leg_pad"))
        # Fuel line from the bottom of the sphere down into the flange, with a valve.
        bottom = center_z - radius
        line = [(x + 22, -26, 12), (x + 22, -26, bottom + 26), (x + 8, -10, bottom + 6)]
        pieces += [paint(piece, style.PEACH, "fuel_line") for piece in pipe_run(line, 6)]
        pieces.append(paint(Pos(x + 22, -26, 30) * Box(22, 22, 20, align=MIN_Z), style.DARK, "valve"))
        # Top fitting.
        pieces.append(paint(Pos(x, 0, center_z + radius - 8) * Cylinder(20, 16, align=MIN_Z), style.PANEL, "fitting"))
    # Crossover pipe between neighbours, over the top.
    for a, b in zip(centers, centers[1:]):
        top = center_z + radius + 4
        run = [(a, 0, top), (a, 0, top + 18), (b, 0, top + 18), (b, 0, top)]
        pieces += [paint(piece, style.PEACH, "crossover") for piece in pipe_run(run, 6)]
    return assemble("sphere_tank" if count == 1 else f"sphere_tank_{count}", pieces)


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
    return assemble("dish_antenna", pieces)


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
    return assemble("lattice_mast", pieces)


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
    return assemble("radiator", pieces)


def sensor_pack():
    """A low sensor block that fits under a turret's sweep: phased array, lenses, vents."""
    pieces = _flange(120, 120)
    body = Pos(0, 0, 12) * rounded_box(200, 150, 34, 12, top_chamfer=6)
    for x in (-70, -55, -40):
        body -= Pos(x, 0, 46) * Box(8, 110, 6)
    pieces.append(paint(body, style.HULL, "body"))
    for row in range(3):
        for column in range(4):
            tile = Pos(10 + column * 22, -33 + row * 22, 46) * Box(18, 18, 3, align=MIN_Z)
            pieces.append(paint(tile, style.GLASS, "array_tile"))
    for y in (-50, 50):
        pieces.append(paint(Pos(-10, y, 46) * Cylinder(12, 8, align=MIN_Z), style.DARK, "lens_mount"))
        pieces.append(paint(Pos(-10, y, 54) * Cylinder(8, 2, align=MIN_Z), style.LENS, "lens"))
    return assemble("sensor_pack", pieces)
