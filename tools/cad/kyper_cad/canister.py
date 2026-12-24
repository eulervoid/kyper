"""The canister (PLAN §6.4): a portable buffer for substances, lying along +Y.

It stays inside the sim's collider, a 0.9 × 1.4 m rectangle (`CanisterConfig::half_size`).
Deployed, its foot (-Y) stands on the rock; the tow ring is at the other end. The game
looks at it from above, so it is designed for the top view: a ribbed cylinder with domed
end caps and orange bands, a window along its top whose fill strip (`cargo.0`) the client
grows from the foot end as it fills, and signal lamps the client blinks by its state.
"""

from build123d import Box, Compound, Pos, Rot, Sphere, Torus, scale

from . import style
from .common import MIN_Z, beacon, block, cylinder_y, hazard_strip, paint, pipes, rod

RADIUS = 360
BODY_FRONT, BODY_REAR = 420, -420
# How deep the domed end caps are, as a share of the radius.
CAP_DEPTH = 0.35
RING_Y = 620
FOOT_Y = -640


def canister():
    pieces = []
    # The shell, with flat domed end caps so it reads as a tank, not a pill.
    pieces.append(paint(rod((0, BODY_REAR, 0), (0, BODY_FRONT, 0), RADIUS), style.HULL, "shell"))
    for y, sign in ((BODY_FRONT, 1), (BODY_REAR, -1)):
        dome = Sphere(RADIUS) & Pos(0, sign * RADIUS / 2, 0) * Box(2 * RADIUS, RADIUS, 2 * RADIUS)
        pieces.append(paint(Pos(0, y, 0) * scale(dome, by=(1, CAP_DEPTH, 1)), style.PANEL, "end_cap"))
    # Ribs round the shell: orange bands at the ends, dark ones between.
    for y, material in ((-400, style.PEACH), (-150, style.DARK), (150, style.DARK), (400, style.PEACH)):
        pieces.append(paint(rod((0, y - 35, 0), (0, y + 35, 0), RADIUS + 25), material, "rib"))
    # Pale armour panels between the ribs, standing off the shell.
    for angle in (-58, 58, 122, 238):
        for y in (-275, 0, 275):
            panel = Rot(0, angle, 0) * Pos(0, y, RADIUS + 4) * Box(230, 190 if y else 240, 14)
            pieces.append(paint(panel, style.PLATE, "shell_panel"))
    # Stringers along the flanks, for the beam's grip and a ribbed outline from above.
    for x in (-RADIUS - 20, RADIUS + 20):
        pieces.append(paint(rod((x, BODY_REAR + 40, 0), (x, BODY_FRONT - 40, 0), 40), style.DARK, "stringer"))
    # The window along the top, between the dark ribs, and the fill strip lying in it.
    pieces.append(paint(Pos(0, 0, RADIUS - 30) * Box(150, 600, 60, align=MIN_Z), style.GLASS, "window"))
    pieces.append(paint(Pos(0, 0, RADIUS + 25) * Box(100, 560, 12, align=MIN_Z), style.CARGO[0], "cargo_fill_0"))
    # The gauge's scale beside the window, and a coupling with its valve and lines.
    for i in range(11):
        length = 44 if i % 5 == 0 else 24
        pieces.append(block(-54 - length / 2, -280 + i * 56, RADIUS + 26, length, 8, 6, style.MARK, "graduation"))
    pieces.append(block(0, 380, RADIUS + 18, 200, 60, 30, style.DARK, "coupling", 8))
    pieces += hazard_strip(0, -402, RADIUS + 22, 260, 50, 8)
    for x in (-120, 120):
        pieces += pipes([(x, 330, RADIUS - 6), (x, 470, RADIUS - 60), (x * 0.4, 540, 60)], 17)
    pieces.append(cylinder_y(0, BODY_FRONT + 60, BODY_FRONT + 110, 0, 120, style.PANEL, "neck"))
    # Tow ring at the front, lying flat so it shows from above.
    pieces.append(paint(Pos(0, BODY_FRONT + 90, 0) * Box(80, 180, 80), style.DARK, "ring_mount"))
    pieces.append(paint(Pos(0, RING_Y, 0) * Torus(55, 22), style.PEACH, "tow_ring"))
    # The foot it stands on when deployed: a clamp plate with teeth.
    pieces.append(paint(Pos(0, FOOT_Y + 60, 0) * Box(620, 60, 300), style.DARK, "foot"))
    for x in (-240, 0, 240):
        pieces.append(paint(Pos(x, FOOT_Y + 15, 0) * Box(80, 30, 200), style.DARK, "tooth"))
    # Signal lamps on the shoulders, two at each end.
    for x in (-210, 210):
        for y in (-290, 290):
            pieces += beacon((x, y, 270), style.SIGNAL, 55)
    return Compound(children=pieces, label="canister")
