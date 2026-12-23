"""Bow modules: the front of a ship's spine (`Bow` in `kyper_sim/src/fitting.rs`).

Built round the module's centre, nose along +Y, on the plane, to the footprint of its
`ModuleSpec` (`kyper_sim/src/ship_stats.rs`): the client places it where the sim lays out
the bow (`kyper_client/src/ship_model.rs`), scaled to the spec's size if that is edited.

The ram bow: a blunt, broad wedge (`RAM_WIDTH` × `RAM_LENGTH`, its nose `RAM_NOSE` wide)
clad in armour: a thick plate across the nose with its top edge bevelled into a prow, cheek
plates along the slanted flanks, a raised keel down the middle, and team-paint chevrons on
the deck pointing forwards. Retros sit in the nose's corners and side jets on the cheeks,
where the sim's thrust comes from (`thruster_layout` in the client). Shock absorbers brace
the plate against the deck, so it reads as a ram and not as a cargo ramp.
"""

from build123d import Axis, Box, Compound, Cylinder, Polygon, Pos, Rot, chamfer, extrude

from . import style
from .common import MIN_Z, block, bolts_at, cylinder_y, disc, grille, hazard_strip, paint, plan_profile, side_profile, slab

RAM_WIDTH = 1200.0
RAM_LENGTH = 900.0
RAM_NOSE = 840.0
RAM_HEIGHT = 170.0

FRONT = RAM_LENGTH / 2
BACK = -RAM_LENGTH / 2
PLATE_DEPTH = 90.0


def _flank_x(y):
    """Half the width of the wedge at `y`."""
    share = (y - BACK) / RAM_LENGTH
    return RAM_WIDTH / 2 + (RAM_NOSE - RAM_WIDTH) / 2 * share


def _body():
    outline = [(-RAM_WIDTH / 2, BACK), (RAM_WIDTH / 2, BACK), (RAM_NOSE / 2, FRONT), (-RAM_NOSE / 2, FRONT)]
    body = plan_profile(outline, 0, RAM_HEIGHT)
    body = chamfer(body.faces().sort_by(Axis.Z)[-1].edges(), 18)
    # Panel lines across the deck.
    for y in (-250, -60):
        body -= Pos(0, y, RAM_HEIGHT) * Box(RAM_WIDTH, 5, 6)
    return paint(body, style.HULL, "ram_body")


def _nose_plate():
    """The plate across the nose, standing proud of the deck, its top bevelled forwards."""
    back = FRONT - PLATE_DEPTH
    outline = [(-_flank_x(back) - 12, back), (_flank_x(back) + 12, back), (RAM_NOSE / 2 + 12, FRONT), (-RAM_NOSE / 2 - 12, FRONT)]
    plate = plan_profile(outline, -10, RAM_HEIGHT + 45)
    front_top = plate.edges().filter_by(Axis.X).sort_by(Axis.Z)[-1:].sort_by(Axis.Y)[-1:]
    plate = chamfer(front_top, 60, 40)
    # Grooves across its face, like stacked armour.
    for z in (40, 100):
        plate -= Pos(0, FRONT, z) * Box(RAM_NOSE + 40, 12, 8)
    bolts = bolts_at([(x, back + 25) for x in range(-330, 331, 110)], 9, 6, RAM_HEIGHT + 45)
    return [paint(plate, style.PLATE, "ram_plate"), *[paint(bolt, style.DARK, "ram_bolt") for bolt in bolts]]


def _cheek_plates():
    """Armour along the slanted flanks, from the plate back to near the rear."""
    pieces = []
    y0, y1 = BACK + 70, FRONT - PLATE_DEPTH
    for side in (-1, 1):
        outer = [(side * (_flank_x(y0) + 22), y0), (side * (_flank_x(y1) + 22), y1)]
        inner = [(side * (_flank_x(y1) - 4), y1), (side * (_flank_x(y0) - 4), y0)]
        # Counter-clockwise, so it extrudes upwards.
        points = outer + inner
        if side < 0:
            points.reverse()
        cheek = plan_profile(points, 15, RAM_HEIGHT + 40)
        cheek = chamfer(cheek.edges().filter_by(Axis.Z, reverse=True).sort_by(Axis.Z)[-4:], 8)
        pieces.append(paint(cheek, style.PLATE, "ram_cheek"))
        # A sponson at the middle for the side jets, out to the module's flank.
        sponson = [(side * 480, 150), (side * 596, 100), (side * 596, -100), (side * 480, -150)]
        pieces.append(paint(slab(sponson, 26, 176, 18), style.HULL, "sponson"))
    return pieces


def _keel():
    """A raised keel down the middle of the deck, rising towards the nose plate."""
    profile = [(BACK + 40, RAM_HEIGHT - 2), (FRONT - PLATE_DEPTH, RAM_HEIGHT - 2), (FRONT - PLATE_DEPTH, RAM_HEIGHT + 40), (BACK + 40, RAM_HEIGHT + 18)]
    keel = side_profile(profile, 55)
    keel = chamfer(keel.edges().filter_by(Axis.Y), 10)
    return paint(keel, style.PANEL, "ram_keel")


def _chevrons():
    """Team-paint chevrons on the deck either side of the keel, pointing forwards."""
    pieces = []
    for y in (-300, -100):
        for side in (-1, 1):
            points = [(side * 60, y + 90), (side * 60, y + 180), (side * 400, y), (side * 400, y - 90)]
            # Counter-clockwise, so it extrudes upwards.
            if side > 0:
                points.reverse()
            chevron = Pos(0, 0, RAM_HEIGHT - 2) * extrude(Polygon(*points, align=None), 5)
            pieces.append(paint(chevron, style.TEAM, "ram_chevron"))
    return pieces


def _retros():
    """Retro nozzles in the nose's corners, pushing forwards."""
    pieces = []
    for side in (-1, 1):
        x = side * (RAM_NOSE / 2 - 50)
        nozzle = Pos(x, FRONT - 4, 150) * Rot(-90, 0, 0) * Cylinder(16, 14, align=MIN_Z)
        pieces.append(paint(nozzle, style.DARK, "retro"))
    return pieces


def _absorbers():
    """Two shock absorbers a side between the plate and the deck, and a hazard band along
    the plate's back edge."""
    pieces = hazard_strip(0, FRONT - PLATE_DEPTH - 34, RAM_HEIGHT, 700, 40, 14)
    for x in (-330, -150, 150, 330):
        pieces.append(cylinder_y(x, 90, FRONT - PLATE_DEPTH, RAM_HEIGHT + 14, 17, style.PLATE, "absorber_rod"))
        pieces.append(cylinder_y(x, 60, 220, RAM_HEIGHT + 14, 29, style.DARK, "absorber"))
        pieces.append(cylinder_y(x, 196, 214, RAM_HEIGHT + 14, 34, style.PEACH, "absorber_collar"))
    # Three cameras in an armoured housing on the keel, a grille either side aft of it.
    pieces.append(block(0, 170, RAM_HEIGHT + 20, 190, 84, 24, style.DARK, "camera_housing", 8))
    for x in (-60, 0, 60):
        pieces.append(disc(x, 170, RAM_HEIGHT + 40, 24, 12, style.GLASS, "camera_lens", 4))
    for side in (-1, 1):
        pieces += grille(side * 470, -250, RAM_HEIGHT - 2, 110, 260, 7)
        pieces.append(disc(side * 250, -395, RAM_HEIGHT, 26, 16, style.DARK, "tie_down", 4))
    pieces.append(block(0, BACK + 18, 14, 840, 36, RAM_HEIGHT - 24, style.DARK, "collar"))
    return pieces


def ram_bow():
    pieces = [_body(), *_nose_plate(), *_cheek_plates(), _keel(), *_chevrons(), *_absorbers(), *_retros()]
    return Compound(children=pieces, label="ram_bow")
