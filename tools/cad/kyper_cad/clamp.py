"""Clamp arms (PLAN §6.2): the arms a drilling ship unfolds from its bow to grip the rock.

Each arm is two parts the client turns in the plane (XY, Z up), each lying along +Y from
its joint at the origin: the upper arm, from the shoulder on the hull to the elbow
(`UPPER_LENGTH`), and the forearm, from the elbow to where its claw grips (`FOREARM_LENGTH`).
The claw's two fingers spread round that point. The client mirrors a pair for the other
side, so both parts are symmetric across X.
"""

from build123d import Box, Compound, Cylinder, Pos, Rot

from . import style
from .common import MIN_Z, paint, rod

UPPER_LENGTH = 520
FOREARM_LENGTH = 460
# Thick enough to read from above at the game's zoom, slim beside a 1 m bow.
WIDTH, HEIGHT = 70, 60


def upper_arm():
    pieces = []
    pieces.append(paint(Cylinder(62, HEIGHT + 36), style.DARK, "shoulder"))
    beam = Pos(0, UPPER_LENGTH / 2, 0) * Box(WIDTH, UPPER_LENGTH - 60, HEIGHT)
    pieces.append(paint(beam, style.HULL, "upper_arm"))
    # The ram that unfolds it, along its top.
    pieces.append(paint(rod((0, 50, HEIGHT / 2), (0, UPPER_LENGTH - 110, HEIGHT / 2), 18), style.DARK, "ram"))
    # Hazard bands, so a working arm reads as machinery.
    for index in range(3):
        band = Pos(0, 130 + index * 125, -HEIGHT / 2) * Box(WIDTH + 10, 36, HEIGHT, align=MIN_Z)
        pieces.append(paint(band, style.PEACH if index % 2 == 0 else style.DARK, "hazard"))
    pieces.append(paint(Pos(0, UPPER_LENGTH, 0) * Cylinder(50, HEIGHT + 20), style.DARK, "elbow"))
    return Compound(children=pieces, label="clamp_upper_arm")


def forearm():
    pieces = []
    palm_y = FOREARM_LENGTH - 125
    beam = Pos(0, palm_y / 2, 0) * Box(WIDTH * 0.8, palm_y, HEIGHT * 0.85)
    pieces.append(paint(beam, style.PANEL, "forearm"))
    pieces.append(paint(Pos(0, palm_y, 0) * Box(WIDTH * 1.9, 50, HEIGHT), style.DARK, "palm"))
    # Two fingers: out from the palm, then hooked in round the grip point.
    for side in (-1, 1):
        knuckle = (side * 55, palm_y + 15, 0)
        bend = (side * 88, palm_y + 80, 0)
        tip = (side * 66, FOREARM_LENGTH - 14, 0)
        pieces.append(paint(rod(knuckle, bend, 18), style.HULL, "finger"))
        pieces.append(paint(rod(bend, tip, 16), style.HULL, "finger"))
        pieces.append(paint(Pos(*tip) * Rot(0, 0, side * 30) * Box(50, 28, 36), style.PEACH, "fingertip"))
    return Compound(children=pieces, label="clamp_forearm")
