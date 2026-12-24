"""The ships' turrets, one per weapon.

Each turns on the ship's centre, its origin on the mount (`CORE_TOP` in `modules.py`),
its barrel along +Y. They share only the turning base and a sight; the rest differs from
the housing up, so a rival's gun reads from its outline:

- the mining laser: a round optics drum with coolant bottles, a slim ribbed emitter and a
  wide focusing hoop held out in front on three rods,
- the cannon: an armoured wedge with ammunition boxes on its shoulders, a perforated
  barrel jacket and a broad muzzle brake,
- the charge cannon: a railgun, twin rails with an open gap between coil blocks, fed by
  capacitor banks splayed out at the back,
- the grenade launcher: a six-chambered revolver drum behind a fat, short barrel,
- the ion cannon: a spindle through four fat rings, each smaller than the one behind it, like
  a fir tree from above, with a glowing ball at its tip.

The barrels are in team paint: the client uses a light tint of the player's colour there,
and makes it glow with the gun's heat or charge. It spawns shots just past each barrel's
end (`muzzle_offset` in `kyper_sim/src/weapon.rs`) and lights the barrel's heat glow over
its middle (`kyper_client/src/gun.rs`).
"""

import math

from build123d import Axis, Box, Compound, Pos, Rot, Sphere, Torus, chamfer

from . import style
from .common import (
    MIN_Z,
    block,
    bolt_circle,
    bolts,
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


def _base():
    """The turning base: a bolted ring."""
    pieces = [disc(0, 0, 0, 262, 34, style.DARK, "base", 8)]
    pieces.append(paint(ring(244, 214, 10, 34), style.PLATE, "race"))
    pieces += [paint(bolt, style.DARK, "bolt") for bolt in bolt_circle(229, 16, 8, 8, 42)]
    return pieces


def _sight(x, y, z):
    """A boxed sight, its lens facing forwards."""
    return [
        block(x, y, z, 54, 120, 50, style.DARK, "sight", 8),
        cylinder_y(x, y + 56, y + 74, z + 24, 21, style.PLATE, "sight_ring"),
        cylinder_y(x, y + 58, y + 78, z + 24, 15, style.LENS, "sight_lens"),
    ]


# The mining laser's lens ends here (mm forward of the mount), on this axis.
LASER_END = 1600
LASER_AXIS = 188


def mining_laser_turret():
    z = LASER_AXIS
    pieces = _base()
    # A round optics drum, open on top to its mirror stage.
    pieces.append(disc(0, 0, 34, 236, 140, style.HULL, "drum", 26))
    pieces.append(paint(ring(176, 132, 22, 170), style.PLATE, "drum_rim"))
    pieces.append(disc(0, 0, 172, 132, 8, style.GLASS, "mirror_stage"))
    for angle in (0, 60, 120):
        pieces.append(paint(Pos(0, 0, 178) * Rot(0, 0, angle) * Box(262, 12, 10, align=MIN_Z), style.PANEL, "stage_spider"))
    for i in range(24):
        tick = Rot(0, 0, i * 15) * Pos(206, 0, 172) * Box(30 if i % 6 == 0 else 16, 5, 4, align=MIN_Z)
        pieces.append(paint(tick, style.MARK, "graduation"))
    # Coolant bottles strapped to its back.
    for side in (-1, 1):
        x = side * 262
        pieces.append(cylinder_y(x, -250, 40, 104, 56, style.PLATE, "coolant_bottle"))
        for y in (-190, -30):
            pieces.append(cylinder_y(x, y - 14, y + 14, 104, 62, style.TEAL, "bottle_band"))
        pieces.append(cylinder_y(x, 40, 76, 104, 26, style.DARK, "bottle_valve"))
        pieces += pipes([(x, 76, 104), (side * 200, 240, 130), (side * 80, 330, z)], 14)
    pieces += _sight(0, -226, 110)
    # The emitter: a slim tube in cooling rings, thinning out towards the front.
    pieces.append(block(0, 262, 70, 190, 150, 90, style.PANEL, "cradle", 18))
    pieces.append(cylinder_y(0, 220, LASER_END - 330, z, 52, style.TEAM, "emitter"))
    for i in range(11):
        y = 356 + i * 46
        pieces.append(cylinder_y(0, y, y + 16, z, 112 - i * 3, style.DARK if i % 2 else style.PANEL, "cooling_ring"))
    pieces.append(cylinder_y(0, 900, 960, z, 82, style.PLATE, "collar"))
    pieces.append(cylinder_y(0, LASER_END - 400, LASER_END - 330, z, 74, style.DARK, "aperture"))
    # Three rods out to the focusing hoop, wide enough to read as a crossbar from above.
    hoop_y, hoop = LASER_END - 60, 168
    for angle in (0, 120, 240):
        spread = math.radians(angle + 90)
        near = (70 * math.cos(spread), 930, z + 70 * math.sin(spread))
        far = (hoop * 0.93 * math.cos(spread), hoop_y, z + hoop * 0.93 * math.sin(spread))
        pieces.append(paint(rod(near, far, 13), style.PLATE, "focus_rod"))
    pieces.append(paint(Pos(0, hoop_y, z) * Rot(90, 0, 0) * ring(hoop + 14, hoop - 30, 56, -28), style.DARK, "focus_hoop"))
    pieces.append(paint(Pos(0, hoop_y + 30, z) * Rot(90, 0, 0) * ring(hoop - 4, hoop - 22, 14, -7), style.LENS, "laser_lens"))
    pieces.append(cylinder_y(0, LASER_END - 330, LASER_END, z, 24, style.LENS, "emitter_tip"))
    return Compound(children=pieces, label="mining_laser_turret")


def cannon_turret():
    axis_z = 155
    pieces = _base()
    # An armoured wedge, narrow at the mantlet, in stacked plates.
    outline = [(-190, -290), (190, -290), (262, -170), (262, 60), (150, 300), (-150, 300), (-262, 60), (-262, -170)]
    pieces.append(paint(slab(outline, 34, 170, 26), style.HULL, "housing"))
    armour = [(-120, -210), (120, -210), (166, 30), (104, 262), (-104, 262), (-166, 30)]
    pieces.append(paint(slab(armour, 160, 214, 22), style.PLATE, "armour"))
    pieces += grille(0, -120, 213, 150, 130, 5)
    pieces.append(disc(58, 60, 212, 40, 14, style.PANEL, "hatch", 5))
    pieces += bolts([(sx * x, y) for sx in (-1, 1) for x, y in ((96, -186), (136, 24), (84, 236))], 212)
    # Ammunition boxes on both shoulders, feeding the breech.
    for side in (-1, 1):
        pieces.append(block(side * 284, -70, 56, 112, 250, 118, style.PANEL, "ammo_box", 12))
        for y in (-140, -70, 0):
            pieces.append(block(side * 284, y, 172, 88, 18, 8, style.DARK, "box_rib"))
        pieces += hazard_strip(side * 284, 76, 160, 84, 24, 6)
        pieces += pipes([(side * 270, 50, 130), (side * 200, 170, 160), (side * 90, 250, axis_z)], 28, style.DARK)
        # Recoil cylinders beside the barrel.
        pieces.append(cylinder_y(side * 118, 270, 560, axis_z, 27, style.PLATE, "recoil_cylinder"))
        pieces.append(cylinder_y(side * 118, 560, 640, axis_z, 14, style.DARK, "recoil_rod"))
    pieces += _sight(-170, 172, 164)
    pieces.append(block(0, 320, 74, 290, 110, 160, style.PANEL, "mantlet", 24))
    # The jacket in team paint, perforated; a dark barrel; a two-baffle muzzle brake.
    jacket = Pos(0, 740, axis_z) * Box(172, 760, 116)
    pieces.append(paint(chamfer(jacket.edges().filter_by(Axis.Y), 32), style.TEAM, "barrel_jacket"))
    for i in range(7):
        pieces.append(block(0, 470 + i * 90, axis_z + 52, 92, 38, 9, style.DARK, "jacket_slot"))
    pieces.append(block(0, 648, 90, 256, 34, 124, style.DARK, "barrel_yoke", 8))
    pieces.append(cylinder_y(0, 1100, 1290, axis_z, 48, style.DARK, "barrel"))
    for y in (1168, 1246):
        pieces.append(block(0, y, 96, 286, 46, 118, style.PANEL, "muzzle_baffle", 14))
    pieces.append(block(0, 1207, 112, 130, 120, 86, style.DARK, "muzzle_brake", 8))
    return Compound(children=pieces, label="cannon_turret")


# The railgun's rails end here (mm forward of the mount).
RAIL_END = 1800


def charge_cannon_turret():
    axis_z = 150
    pieces = _base()
    # A narrow keel housing between two capacitor banks that splay out to the back.
    keel = [(-110, -330), (110, -330), (150, 60), (110, 330), (-110, 330), (-150, 60)]
    pieces.append(paint(slab(keel, 34, 214, 24), style.HULL, "housing"))
    pieces.append(block(0, -60, 210, 96, 420, 22, style.PANEL, "dorsal_bus", 8))
    pieces += ticks(-64, -250, 130, 214, 10, side=-1, length=14)
    for side in (-1, 1):
        for i, (root, tip) in enumerate((((150, 90), (196, -330)), ((206, 70), (290, -290)), ((258, 40), (372, -230)))):
            start, end = (side * root[0], root[1], 112), (side * tip[0], tip[1], 112)
            at = lambda share: tuple(a + (b - a) * share for a, b in zip(start, end))
            pieces.append(paint(rod(start, end, 40), style.PANEL, "capacitor"))
            for share in (0.22, 0.5, 0.78):
                pieces.append(paint(rod(at(share - 0.035), at(share + 0.035), 46), style.COPPER, "capacitor_band"))
            pieces.append(paint(rod(at(0.97), at(1.05), 32), style.PLATE, "capacitor_cap"))
        pieces.append(paint(rod((side * 100, 120, 130), (side * 290, 60, 130), 26), style.DARK, "busbar"))
    pieces += _sight(0, 196, 206)
    pieces.append(block(0, 350, 72, 330, 170, 150, style.PANEL, "breech", 26))
    # The rails, with the gap between them left open.
    for side in (-1, 1):
        rail = Pos(side * 78, (380 + RAIL_END) / 2, axis_z) * Box(58, RAIL_END - 380, 92)
        pieces.append(paint(chamfer(rail.edges().filter_by(Axis.Y), 14), style.TEAM, "rail"))
        pieces.append(block(side * 46, (440 + RAIL_END) / 2, axis_z - 22, 8, RAIL_END - 480, 44, style.COPPER, "rail_contact"))
        for i, y in enumerate((540, 690, 850, 1025, 1215, 1420)):
            depth = 104 - i * 6
            pieces.append(block(side * (118 + depth / 2), y, 84, depth, 86, 122, style.DARK, "coil_block", 12))
            pieces.append(block(side * (118 + depth / 2), y, 90, depth + 8, 40, 122, style.COPPER, "coil"))
        pieces.append(block(side * 88, RAIL_END - 26, 88, 96, 52, 124, style.PLATE, "rail_tip", 12))
    for y in (615, 1120, 1580):
        pieces.append(paint(Pos(0, y, 84) * Box(210, 30, 24, align=MIN_Z), style.DARK, "rail_bridge"))
    return Compound(children=pieces, label="charge_cannon_turret")


# The grenade launcher's barrel ends here (mm forward of the mount), on this axis.
LAUNCHER_END = 1050
LAUNCHER_AXIS = 240


def grenade_launcher_turret():
    z = LAUNCHER_AXIS
    pieces = _base()
    # An open cradle: two side frames carrying the drum, and a counterweight behind it.
    pieces.append(block(0, 20, 34, 400, 470, 60, style.PANEL, "cradle_floor", 14))
    frame = [(236, -190), (292, -120), (292, 190), (252, 290), (222, 290), (222, -190)]
    for outline in (frame, mirrored(frame)):
        pieces.append(paint(slab(outline, 34, z + 34, 8), style.HULL, "cradle_side"))
    for side in (-1, 1):
        pieces.append(cylinder_x(side * 286, side * 312, 60, z - 30, 58, style.DARK, "trunnion"))
        pieces += hazard_strip(side * 256, 60, z + 34, 44, 200, 6, along_y=True)
    pieces.append(block(0, -268, 60, 330, 130, 190, style.DARK, "counterweight", 30))
    pieces += grille(0, -268, 248, 220, 70, 4)
    pieces += _sight(-190, 236, 262)
    # The revolver drum along the bore: six chambers bulging out round it.
    pieces.append(cylinder_y(0, -170, 220, z, 138, style.DARK, "drum_core"))
    for i in range(6):
        angle = math.radians(i * 60 + 30)
        x, dz = 118 * math.cos(angle), 118 * math.sin(angle)
        pieces.append(cylinder_y(x, -160, 210, z + dz, 72, style.PLATE, "chamber"))
        pieces.append(cylinder_y(x, -176, -160, z + dz, 50, style.PEACH, "chamber_primer"))
        pieces.append(cylinder_y(x, 60, 92, z + dz, 77, style.PEACH, "chamber_band"))
    pieces.append(cylinder_y(0, 210, 250, z, 206, style.PANEL, "drum_plate"))
    # The barrel: fat, short and ribbed, with a flared muzzle round a wide bore.
    bore = rod((0, LAUNCHER_END - 220, z), (0, LAUNCHER_END + 10, z), 108)
    barrel = rod((0, 250, z), (0, LAUNCHER_END - 60, z), 146) - bore
    pieces.append(paint(barrel, style.TEAM, "launcher_barrel"))
    for y in (300, 470, 640):
        pieces.append(cylinder_y(0, y, y + 44, z, 162, style.DARK, "barrel_band"))
    for side in (-1, 1):
        pieces.append(cylinder_y(side * 176, 250, 660, z - 40, 24, style.PLATE, "recoil_rod"))
        pieces.append(cylinder_y(side * 176, 250, 420, z - 40, 38, style.PANEL, "recoil_sleeve"))
    pieces.append(paint(rod((0, LAUNCHER_END - 130, z), (0, LAUNCHER_END - 40, z), 186) - bore, style.DARK, "muzzle_flare"))
    pieces.append(paint(rod((0, LAUNCHER_END - 40, z), (0, LAUNCHER_END, z), 172) - bore, style.PLATE, "muzzle_ring"))
    pieces.append(cylinder_y(0, LAUNCHER_END - 220, LAUNCHER_END - 205, z, 108, style.DARK, "bore"))
    return Compound(children=pieces, label="grenade_launcher_turret")


# The ion cannon's electrode ends here (mm forward of the mount), on this axis.
ION_END = 1500
ION_AXIS = 250


def ion_cannon_turret():
    z = ION_AXIS
    pieces = _base()
    # A round-shouldered housing between two insulator stacks.
    housing = [(-150, -300), (150, -300), (220, -180), (220, 120), (130, 260), (-130, 260), (-220, 120), (-220, -180)]
    pieces.append(paint(slab(housing, 34, 190, 30), style.HULL, "housing"))
    pieces.append(block(0, -60, 188, 190, 300, 26, style.PANEL, "transformer", 10))
    pieces += grille(0, -60, 212, 130, 220, 7)
    for side in (-1, 1):
        x = side * 268
        for i in range(5):
            pieces.append(cylinder_y(x, -250 + i * 62, -212 + i * 62, 116, 58 if i % 2 == 0 else 40, style.PLATE if i % 2 == 0 else style.DARK, "insulator"))
        pieces += pipes([(x, 40, 116), (side * 220, 190, 150), (side * 90, 300, z)], 16)
    pieces += _sight(-150, 176, 180)
    # The spindle in team paint, and the rings round it.
    pieces.append(cylinder_y(0, 240, ION_END - 90, z, 58, style.TEAM, "spindle"))
    for y, radius in ((420, 200), (660, 168), (880, 136), (1080, 104)):
        pieces.append(paint(Pos(0, y, z) * Rot(90, 0, 0) * Torus(radius, 44), style.COPPER, "accelerator_ring"))
        pieces.append(cylinder_y(0, y - 26, y + 26, z, 84, style.DARK, "ring_hub"))
        for angle in (0, 90, 180, 270):
            spoke = math.radians(angle)
            tip = (radius * math.cos(spoke), y, z + radius * math.sin(spoke))
            pieces.append(paint(rod((0, y, z), tip, 16), style.DARK, "ring_spoke"))
    # The electrode: a glowing ball in a dark cup.
    pieces.append(cylinder_y(0, ION_END - 240, ION_END - 110, z, 78, style.DARK, "electrode_cup"))
    pieces.append(paint(Pos(0, ION_END - 70, z) * Sphere(70), style.GLOW, "electrode"))
    return Compound(children=pieces, label="ion_cannon_turret")
