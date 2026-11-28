"""The player ship and its turret.

A working spacecraft rather than a fighter: a flat-fronted command module with small
windows, a boxy service module carrying the turret, radiator panels along its flanks,
short truss outriggers ending in thruster pods, and spherical tanks either side of a
compact engine section with twin main engines. The team paint (repainted by the client in
each player's colour) is a restrained livery: stripes and pod caps.

The collider is the convex hull of this outline (`SHIP_HULL` in the sim), and the nozzles
sit where the client draws the thruster flames (`SHIP_THRUSTERS` in
`kyper_client/src/render.rs`).

The turret is its own model: it turns on the ship's centre, mounted at `TURRET_SEAT`. It
is built to read from above: a housing that tapers forward and a broad rail-gun shroud in
team paint (the client uses a light tint of the player's colour there).
"""

from build123d import Axis, Box, Compound, Cone, Cylinder, Location, Plane, Polygon, Pos, Sphere, Vector, chamfer, extrude

from . import parts, style
from .common import MIN_Z, beacon, paint, place, ring, rod, rounded_box

# Height of the turret's mount above the ship's plane (the client's `SHIP_TURRET_SEAT`).
TURRET_SEAT = 240

SERVICE_TOP = 200


def _prism(points, z0, z1):
    return Pos(0, 0, z0) * extrude(Polygon(*points, align=None), z1 - z0, dir=(0, 0, 1))


def _nozzle(origin, direction, radius, length):
    """A small thruster nozzle pointing along `direction`, with a glowing throat."""
    frame = Location(Plane(origin=origin, z_dir=Vector(*direction)))
    shell = Cone(radius * 0.6, radius, length, align=MIN_Z) - Pos(0, 0, length * 0.25) * Cone(radius * 0.4, radius * 0.82, length, align=MIN_Z)
    core = Pos(0, 0, length * 0.25) * Cylinder(radius * 0.42, 4, align=MIN_Z)
    return [paint(frame * shell, style.DARK, "nozzle"), paint(frame * core, style.GLOW, "nozzle_core")]


def _command_module():
    pieces = []
    # Tapered at the front, with a flat nose.
    outline = [(-380, 500), (380, 500), (380, 1130), (240, 1400), (-240, 1400), (-380, 1130)]
    module = Pos(0, 0, -150) * extrude(Polygon(*outline, align=None), 330, dir=(0, 0, 1))
    module = chamfer(module.faces().sort_by(Axis.Z)[-1].edges(), 50)
    pieces.append(paint(module, style.HULL, "command_module"))
    # Windows: a narrow band in the flat nose and a sloped strip just behind it.
    for i in range(4):
        x = -135 + i * 90
        pieces.append(paint(Pos(x, 1398, 60) * Box(70, 16, 60), style.GLASS, "window"))
    pieces.append(paint(Pos(0, 1300, 176) * Box(300, 70, 8, align=MIN_Z), style.GLASS, "window_strip"))
    # Off-centre gear: a docking collar on the left, a sensor dish on the right.
    pieces.append(paint(Pos(-160, 720, 175) * ring(120, 85, 30), style.PANEL, "docking_collar"))
    pieces.append(paint(Pos(-160, 720, 175) * Cylinder(85, 18, align=MIN_Z), style.DARK, "docking_hatch"))
    dish = parts.dish_antenna(radius=85, mast=50, tilt=35)
    place(dish, (200, 900, 175), Vector(0, 0, 1), Vector(0, 1, 0))
    pieces.append(dish)
    pieces.append(paint(rod((260, 640, 175), (330, 560, 420), 7), style.DARK, "antenna"))
    # Seams, and the team livery as two stripes running aft from the nose.
    for y in (580, 1050):
        pieces.append(paint(Pos(0, y, 175) * Box(660, 12, 10, align=MIN_Z), style.DARK, "seam"))
    for x in (-290, 290):
        pieces.append(paint(Pos(x, 820, 175) * Box(40, 560, 10, align=MIN_Z), style.TEAM, "livery"))
    # RCS quads on the tapered corners: a retro forward and a side thruster outward each.
    for side in (-1, 1):
        x = side * 330
        quad = Pos(x, 1250, -40) * Box(110, 110, 110, align=MIN_Z)
        pieces.append(paint(chamfer(quad.edges().filter_by(Axis.Z), 15), style.DARK, "rcs_quad"))
        pieces += _nozzle((x, 1305, 15), (0, 1, 0), 26, 30)
        pieces += _nozzle((side * 385, 1250, 15), (side, 0, 0), 26, 30)
    return pieces


def _service_module():
    pieces = []
    module = Pos(0, 0, -180) * rounded_box(900, 1000, SERVICE_TOP + 180, 40, top_chamfer=30)
    pieces.append(paint(module, style.PANEL, "service_module"))
    for y in (-250, 250):
        pieces.append(paint(Pos(0, y, SERVICE_TOP - 4) * Box(840, 12, 10, align=MIN_Z), style.DARK, "seam"))
    # Equipment on the deck around the turret.
    for x, y, w, l in ((-330, 360, 140, 180), (330, 360, 140, 180), (-330, -380, 160, 140), (330, -380, 160, 140)):
        box = Pos(x, y, SERVICE_TOP - 5) * rounded_box(w, l, 70, 15)
        pieces.append(paint(box, style.HULL, "equipment"))
    for i in range(4):
        pieces.append(paint(Pos(-330, -380 - 45 + i * 30, SERVICE_TOP + 63) * Box(120, 12, 6, align=MIN_Z), style.DARK, "louvre"))
    # Livery stripes along the deck edges.
    for side in (-1, 1):
        pieces.append(paint(Pos(side * 425, 0, SERVICE_TOP - 6) * Box(40, 900, 10, align=MIN_Z), style.TEAM, "livery"))
    # Turret ring.
    pieces.append(paint(Pos(0, 0, SERVICE_TOP) * Cylinder(250, TURRET_SEAT - SERVICE_TOP, align=MIN_Z), style.DARK, "turret_ring"))
    # Radiator panels along both flanks, ribbed.
    for side in (-1, 1):
        x0, x1 = side * 455, side * 880
        panel = Pos((x0 + x1) / 2, -40, -10) * Box(abs(x1 - x0), 520, 24, align=MIN_Z)
        pieces.append(paint(panel, style.PANEL, "radiator"))
        for i in range(6):
            rib_x = x0 + side * (40 + i * 70)
            pieces.append(paint(Pos(rib_x, -40, 14) * Box(14, 500, 14, align=MIN_Z), style.DARK, "radiator_rib"))
        pieces.append(paint(Pos(x1, -40, -15) * Box(24, 540, 40, align=MIN_Z), style.HULL, "radiator_edge"))
    return pieces


def _outriggers():
    pieces = []
    y = -430
    for side in (-1, 1):
        # A short truss from the service module out to the pod.
        root, tip = side * 450, side * 950
        for dy, dz in ((-50, -40), (50, -40), (0, 60)):
            pieces.append(paint(rod((root, y + dy, dz), (tip, y + dy, dz), 22), style.HULL, "boom"))
        for i in range(4):
            x0 = root + side * i * 125
            x1 = root + side * (i + 1) * 125
            pieces.append(paint(rod((x0, y - 50, -40), (x1, y + 50, -40), 12), style.DARK, "brace"))
            pieces.append(paint(rod((x0, y + 50, -40), (x1, y, 60), 12), style.DARK, "brace"))
        # Thruster pod: side thruster outward, one forward, one aft, team cap, nav light.
        x = side * 1050
        pod = Pos(x, y, -120) * rounded_box(220, 260, 240, 50, top_chamfer=25)
        pieces.append(paint(pod, style.HULL, "pod"))
        pieces.append(paint(Pos(x, y + 20, 120) * Box(160, 130, 8, align=MIN_Z), style.TEAM, "pod_cap"))
        pieces += _nozzle((side * 1160, y, 0), (side, 0, 0), 45, 50)
        pieces += _nozzle((x, y + 130, 0), (0, 1, 0), 32, 35)
        pieces += _nozzle((x, y - 130, 0), (0, -1, 0), 32, 35)
        pieces += beacon((x, y - 75, 120), style.NAV_RED if side < 0 else style.NAV_GREEN, 32)
    return pieces


def _engine_section():
    pieces = []
    block = Pos(0, -725, -160) * rounded_box(640, 450, 330, 40, top_chamfer=25)
    pieces.append(paint(block, style.HULL, "engine_section"))
    for i in range(5):
        pieces.append(paint(Pos(0, -560 - i * 60, 166) * Box(420, 24, 8, align=MIN_Z), style.DARK, "vent"))
    # Spherical tanks either side, strapped to the engine section.
    for side in (-1, 1):
        center = (side * 480, -720, 0)
        pieces.append(paint(Pos(*center) * Sphere(225), style.HULL, "tank"))
        pieces.append(paint(Pos(*center) * Pos(0, 0, -20) * ring(232, 190, 40), style.DARK, "tank_band"))
        pieces.append(paint(rod((side * 320, -720, 0), (side * 270, -720, 0), 60), style.DARK, "tank_mount"))
        pieces.append(paint(Pos(side * 480, -720, 222) * Cylinder(45, 20, align=MIN_Z), style.PEACH, "valve"))
    for x in (-170, 170):
        engine = parts.bell_engine(radius=135, length=220)
        place(engine, (x, -950, -10), Vector(0, -1, 0), Vector(1, 0, 0))
        pieces.append(engine)
    return pieces


def ship():
    pieces = [*_command_module(), *_service_module(), *_outriggers(), *_engine_section()]
    pieces.append(paint(Pos(0, 1410, -80) * Box(80, 20, 40), style.LENS, "headlight"))
    return Compound(children=pieces, label="ship")


def turret():
    """Turns on the ship's centre; its origin is the mount, the barrel along +Y."""
    pieces = []
    base = Cylinder(240, 40, align=MIN_Z)
    pieces.append(paint(chamfer(base.faces().sort_by(Axis.Z)[-1].edges(), 10), style.DARK, "turret_base"))
    # Housing tapering forward, so the turret points even without its barrel.
    outline = [(-220, -250), (220, -250), (250, 40), (150, 280), (-150, 280), (-250, 40)]
    housing = _prism(outline, 40, 200)
    pieces.append(paint(chamfer(housing.faces().sort_by(Axis.Z)[-1].edges(), 30), style.HULL, "turret_housing"))
    # Power unit at the back.
    pieces.append(paint(Pos(0, -210, 200) * rounded_box(260, 110, 50, 15), style.DARK, "power_unit"))
    # Rail-gun shroud in team paint, slotted on top, with a dark muzzle.
    shroud = Pos(0, 750, 155) * Box(190, 1000, 110)
    pieces.append(paint(chamfer(shroud.edges().filter_by(Axis.Y), 20), style.TEAM, "barrel_shroud"))
    for i in range(6):
        pieces.append(paint(Pos(0, 400 + i * 120, 208) * Box(120, 40, 6, align=MIN_Z), style.DARK, "barrel_slot"))
    pieces.append(paint(Pos(0, 1265, 155) * Box(150, 50, 90), style.DARK, "muzzle"))
    # Sight on the side of the housing.
    pieces.append(paint(Pos(-215, 120, 150) * Box(50, 110, 50), style.DARK, "sight"))
    pieces.append(paint(Pos(-215, 178, 150) * Box(34, 8, 34), style.LENS, "sight_lens"))
    return Compound(children=pieces, label="turret")
