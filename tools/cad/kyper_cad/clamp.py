"""Clamp arms (PLAN §6.2): the arms a drilling ship swings out from under its hull to grip the rock.

Each arm is two parts the client turns in the plane (XY, Z up), each lying along +Y from
its joint at the origin: the upper arm, from the shoulder under the hull to the elbow
(`UPPER_LENGTH`), and the forearm, from the elbow to where its claw grips (`FOREARM_LENGTH`).
The claw's two fingers spread round that point. The client mirrors a pair for the other
side, so both parts are symmetric across X.

Each part about as long as the bow and almost white (`style.CLAMP`), as they must read at a
glance from the follow camera, where 300 mm is about five pixels: so dark is only at the
joints, to show how they bend, and the fingertips are orange. The beams' broad bevels catch
the low star, which only grazes a flat top. Folded, they lie under the hull, so no part may
reach higher than `TOP` over the joints.
"""

from build123d import Box, Compound, Pos, Rot, Sphere

from . import style
from .common import block, disc, paint, rod, slab

UPPER_LENGTH = 1150
FOREARM_LENGTH = 1050
WIDTH, HEIGHT = 300, 150
TOP = 95


def _beam(y0, y1, width0, width1, label):
    """A tapering beam, bevelled broadly along its top."""
    outline = [(-width0 / 2, y0), (width0 / 2, y0), (width1 / 2, y1), (-width1 / 2, y1)]
    return paint(slab(outline, -HEIGHT / 2, HEIGHT / 2, 90), style.CLAMP, label)


def _joint(y, radius, label):
    """A dark drum the parts turn on, with a pale cap."""
    return [
        disc(0, y, -HEIGHT / 2 - 10, radius, HEIGHT + 20, style.DARK, label, 10),
        disc(0, y, HEIGHT / 2 + 10, radius * 0.72, TOP - HEIGHT / 2 - 10, style.CLAMP, "pivot", 6),
    ]


def upper_arm():
    pieces = [_beam(80, UPPER_LENGTH - 80, WIDTH * 1.05, WIDTH, "upper_arm")]
    pieces += _joint(0, 170, "shoulder")
    pieces += _joint(UPPER_LENGTH, 185, "elbow")
    # One hazard band, so a working arm reads as machinery.
    pieces.append(block(0, 330, -HEIGHT / 2 - 4, WIDTH + 14, 70, HEIGHT + 8, style.HAZARD, "hazard", 30))
    return Compound(children=pieces, label="clamp_upper_arm")


def forearm():
    palm_y = FOREARM_LENGTH - 330
    pieces = [_beam(90, palm_y, WIDTH, WIDTH * 0.85, "forearm")]
    pieces.append(block(0, palm_y, -HEIGHT / 2, 430, 120, HEIGHT, style.DARK, "palm", 24))
    # Two fingers: out from the palm, then hooked in round the grip point.
    for side in (-1, 1):
        knuckle = (side * 165, palm_y + 30, 0)
        bend = (side * 235, palm_y + 190, 0)
        tip = (side * 150, FOREARM_LENGTH - 40, 0)
        pieces.append(disc(side * 165, palm_y, HEIGHT / 2, 52, 16, style.CLAMP, "knuckle", 6))
        pieces.append(paint(rod(knuckle, bend, 66), style.CLAMP, "finger"))
        pieces.append(paint(Pos(*bend) * Sphere(66), style.CLAMP, "finger"))
        pieces.append(paint(rod(bend, tip, 60), style.CLAMP, "finger"))
        pieces.append(paint(Pos(*tip) * Rot(0, 0, side * 24) * Box(130, 96, 130), style.PEACH, "fingertip"))
    return Compound(children=pieces, label="clamp_forearm")
