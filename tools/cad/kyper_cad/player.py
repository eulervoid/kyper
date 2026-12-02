"""The player ship and its turret.

A working spacecraft rather than a fighter: a flat-fronted command module with small
windows, a boxy service module carrying the turret, cargo pods along its flanks (three a
side, each with a window the client fills with crystal glow as the hold fills),
short truss outriggers ending in thruster pods, and spherical tanks either side of a
compact engine section with twin main engines. The team paint (repainted by the client in
each player's colour) is a restrained livery: stripes and pod caps.

The collider is the convex hull of this outline (`SHIP_HULL` in the sim), and the nozzles
sit where the client draws the thruster flames (`SHIP_THRUSTERS` in
`kyper_client/src/render.rs`).

The turret is its own model: it turns on the ship's centre, mounted at `TURRET_SEAT`. There
is one per weapon, so a rival's gun reads at a glance; all share the mount, the housing
and the sight, and differ in the barrel, which is in team paint (the client uses a light
tint of the player's colour there, and makes it glow with the gun's heat or charge):

- the cannon: a broad, slotted shroud,
- the charge cannon: a long railgun, twin rails with a gap between them, coil blocks
  along them,
- the grenade launcher: a thick, short barrel with a wide bore and a drum magazine at
  the back.

The client spawns shots just past each barrel's end (`muzzle_offset` in
`kyper_sim/src/weapon.rs`) and lights the barrel's heat glow over its middle
(`kyper_client/src/gun.rs`).
"""

from build123d import Axis, Box, Compound, Cone, Cylinder, Location, Plane, Polygon, Pos, Sphere, Vector, chamfer, extrude, fillet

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
    pieces += _cargo_pods()
    return pieces


def _cargo_pods():
    """Three pods a side, lying outboard from the service module. Each has a dark window
    along its top with a fill strip (`cargo.<n>`) in it, which the client grows from the
    inboard end as the pod fills. They fill front to back, a pair at a time."""
    pieces = []
    radius, inner, outer = 75, 470, 870
    axis_z = 60
    for row, y in enumerate((130, -40, -210)):
        for side_index, side in enumerate((-1, 1)):
            center_x = side * (inner + outer) / 2
            pod = Pos(center_x, y, axis_z) * Cylinder(radius, outer - inner, rotation=(0, 90, 0))
            pod = fillet(pod.edges(), radius * 0.45)
            pieces.append(paint(pod, style.HULL, "cargo_pod"))
            for x in (inner + 60, outer - 60):
                band = Pos(side * x, y, axis_z) * Cylinder(radius + 4, 18, rotation=(0, 90, 0))
                pieces.append(paint(band, style.DARK, "cargo_band"))
            # The window, and the fill strip lying in it.
            window_length = outer - inner - 170
            top = axis_z + radius
            pieces.append(paint(Pos(center_x, y, top - 12) * Box(window_length + 20, 56, 16, align=MIN_Z), style.GLASS, "cargo_window"))
            fill = Pos(center_x, y, top - 4) * Box(window_length, 38, 10, align=MIN_Z)
            pieces.append(paint(fill, style.CARGO[row * 2 + side_index], f"cargo_fill_{row * 2 + side_index}"))
            # Strapped to the service module's side.
            pieces.append(paint(Pos(side * (inner - 20), y, axis_z - 30) * Box(50, 90, 60), style.DARK, "cargo_mount"))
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


def _turret_mount(power_unit=True):
    """The parts every turret shares: base, housing, sight and, unless something else
    sits there, the power unit at the back."""
    pieces = []
    base = Cylinder(240, 40, align=MIN_Z)
    pieces.append(paint(chamfer(base.faces().sort_by(Axis.Z)[-1].edges(), 10), style.DARK, "turret_base"))
    # Housing tapering forward, so the turret points even without its barrel.
    outline = [(-220, -250), (220, -250), (250, 40), (150, 280), (-150, 280), (-250, 40)]
    housing = _prism(outline, 40, 200)
    pieces.append(paint(chamfer(housing.faces().sort_by(Axis.Z)[-1].edges(), 30), style.HULL, "turret_housing"))
    if power_unit:
        pieces.append(paint(Pos(0, -210, 200) * rounded_box(260, 110, 50, 15), style.DARK, "power_unit"))
    # Sight on the side of the housing.
    pieces.append(paint(Pos(-215, 120, 150) * Box(50, 110, 50), style.DARK, "sight"))
    pieces.append(paint(Pos(-215, 178, 150) * Box(34, 8, 34), style.LENS, "sight_lens"))
    return pieces


# The mining laser's lens ends here (mm forward of the mount).
LASER_END = 1600


def mining_laser_turret():
    """A slim emitter tube in team paint, cooled by a stack of dark fins near the housing,
    with a wide focusing head and a lens at its tip."""
    pieces = _turret_mount()
    axis_z = 160
    pieces.append(paint(rod((0, 200, axis_z), (0, LASER_END - 230, axis_z), 62), style.TEAM, "emitter"))
    # Cooling fins: thin discs, wider than the tube, so they read as a ribbed block from above.
    for i in range(5):
        y = 380 + i * 75
        pieces.append(paint(rod((0, y, axis_z), (0, y + 28, axis_z), 115), style.DARK, "cooling_fin"))
    # Collar and focusing head, then the lens.
    pieces.append(paint(rod((0, 980, axis_z), (0, 1030, axis_z), 85), style.DARK, "collar"))
    head = rod((0, LASER_END - 240, axis_z), (0, LASER_END - 40, axis_z), 95)
    pieces.append(paint(head, style.DARK, "focusing_head"))
    pieces.append(paint(rod((0, LASER_END - 40, axis_z), (0, LASER_END, axis_z), 60), style.LENS, "laser_lens"))
    # Power feed from the housing along the underside.
    pieces.append(paint(Pos(0, 300, 95) * rounded_box(160, 200, 70, 20), style.PANEL, "emitter_cradle"))
    return Compound(children=pieces, label="mining_laser_turret")


def cannon_turret():
    """Turns on the ship's centre; its origin is the mount, the barrel along +Y."""
    pieces = _turret_mount()
    # Rail-gun shroud in team paint, slotted on top, with a dark muzzle.
    shroud = Pos(0, 750, 155) * Box(190, 1000, 110)
    pieces.append(paint(chamfer(shroud.edges().filter_by(Axis.Y), 20), style.TEAM, "barrel_shroud"))
    for i in range(6):
        pieces.append(paint(Pos(0, 400 + i * 120, 208) * Box(120, 40, 6, align=MIN_Z), style.DARK, "barrel_slot"))
    pieces.append(paint(Pos(0, 1265, 155) * Box(150, 50, 90), style.DARK, "muzzle"))
    return Compound(children=pieces, label="cannon_turret")


# The railgun's rails end here (mm forward of the mount).
RAIL_END = 1800


def charge_cannon_turret():
    """A long railgun: two rails in team paint with a clear gap between them, held by coil
    blocks along their outsides and a few bridges over the top, from a breech on the
    housing."""
    pieces = _turret_mount()
    breech = Pos(0, 330, 95) * rounded_box(300, 220, 130, 30, top_chamfer=20)
    pieces.append(paint(breech, style.PANEL, "breech"))
    for side in (-1, 1):
        rail = Pos(side * 70, (300 + RAIL_END) / 2, 150) * Box(55, RAIL_END - 300, 80)
        pieces.append(paint(chamfer(rail.edges().filter_by(Axis.Y), 12), style.TEAM, "rail"))
        # Coil blocks along the outside, closer together towards the breech.
        for y in (520, 720, 940, 1180, 1440):
            coil = Pos(side * 135, y, 105) * rounded_box(70, 110, 95, 12)
            pieces.append(paint(coil, style.DARK, "coil"))
        pieces.append(paint(Pos(side * 70, RAIL_END - 20, 150) * Box(75, 40, 95), style.DARK, "rail_tip"))
    # Bridges over the gap, low enough that it reads as open from above.
    for y in (620, 1060, 1560):
        pieces.append(paint(Pos(0, y, 190) * Box(200, 45, 25, align=MIN_Z), style.DARK, "rail_bridge"))
    return Compound(children=pieces, label="charge_cannon_turret")


# The grenade launcher's barrel ends here (mm forward of the mount).
LAUNCHER_END = 1050


def grenade_launcher_turret():
    """A thick, short barrel in team paint with a wide dark bore and a muzzle ring, fed by
    a drum magazine on the back of the housing."""
    pieces = _turret_mount(power_unit=False)
    axis_z = 240
    bore = rod((0, LAUNCHER_END - 200, axis_z), (0, LAUNCHER_END + 10, axis_z), 105)
    barrel = rod((0, 150, axis_z), (0, LAUNCHER_END - 60, axis_z), 140) - bore
    pieces.append(paint(barrel, style.TEAM, "launcher_barrel"))
    # Reinforcing bands, and a heavy ring at the muzzle round the wide bore.
    for y in (380, 640):
        pieces.append(paint(rod((0, y, axis_z), (0, y + 50, axis_z), 152), style.DARK, "barrel_band"))
    muzzle = rod((0, LAUNCHER_END - 90, axis_z), (0, LAUNCHER_END, axis_z), 165)
    pieces.append(paint(muzzle - bore, style.DARK, "muzzle_ring"))
    pieces.append(paint(rod((0, LAUNCHER_END - 200, axis_z), (0, LAUNCHER_END - 190, axis_z), 105), style.DARK, "bore"))
    # The barrel's cradle on the housing.
    pieces.append(paint(Pos(0, 260, 120) * rounded_box(240, 260, 100, 25), style.PANEL, "cradle"))
    # Drum magazine lying flat on the back of the housing: round from above.
    drum = Pos(0, -120, 200) * Cylinder(200, 130, align=MIN_Z)
    pieces.append(paint(chamfer(drum.faces().sort_by(Axis.Z)[-1].edges(), 25), style.PANEL, "drum"))
    pieces.append(paint(Pos(0, -120, 330) * Cylinder(70, 15, align=MIN_Z), style.DARK, "drum_hub"))
    pieces.append(paint(Pos(0, -120, 200) * ring(206, 190, 30, z=50), style.DARK, "drum_band"))
    pieces.append(paint(Pos(0, 40, 250) * Box(90, 160, 70), style.DARK, "feed"))
    return Compound(children=pieces, label="grenade_launcher_turret")
