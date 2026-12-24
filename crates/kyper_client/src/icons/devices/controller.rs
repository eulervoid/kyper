//! The controllers, seen from the front, with the shoulder buttons folded up over the top edge.

use bevy::prelude::*;

use super::LeaderSide::{Left, Right};
use super::{
    DRAWING_SIZE, DrawnPart, LABEL_GAP, Leader, LeaderSide, Shape, dimension_line, margin, rounded,
};
use crate::bindings::BoundInput;
use crate::button_labels::{ButtonCap, ButtonLayout};
use crate::icons::{Point, Sketch, arc_points, caps, centre_line};

/// From the middle of the controller, in units of [`SCALE`] px.
const MIDDLE: Point = (DRAWING_SIZE.x / 2.0, 178.0);
const SCALE: f32 = 1.1;

const FACE_RADIUS: f32 = 9.0;
/// From the middle of the face buttons to each.
const FACE_SPACING: f32 = 19.0;
const STICK_RADIUS: f32 = 19.0;
/// From the d-pad's middle to the end of an arm, and half an arm's width.
const ARM_LENGTH: f32 = 20.0;
const ARM_HALF_WIDTH: f32 = 6.5;
/// The face buttons and what is across from them are at the same place on all.
const UPPER: Point = (92.0, -14.0);
/// Where the leaders of Select and Start end, above the triggers.
const TOP_LEADER_Y: f32 = 16.0;

/// The right bumper and the right trigger; the left ones are their mirror image.
const BUMPER: [Point; 6] = [
    (60.0, -68.0),
    (62.0, -79.0),
    (94.0, -78.0),
    (113.0, -68.0),
    (108.0, -63.0),
    (92.0, -67.0),
];
const TRIGGER: [Point; 7] = [
    (64.0, -84.0),
    (66.0, -100.0),
    (75.0, -108.0),
    (90.0, -106.0),
    (100.0, -96.0),
    (103.0, -78.0),
    (95.0, -83.0),
];

/// What tells the types of controllers apart.
struct Build {
    /// The right half of the body, from the top of its middle to the bottom: the start, then
    /// curves by their two controls and their end.
    outline: (Point, &'static [[Point; 3]]),
    /// The lines between the body and its right grip.
    seam: [Point; 4],
    left_stick: Point,
    right_stick: Point,
    d_pad: Point,
    /// Its left one is Select, its mirror image Start.
    select: Point,
    home: Point,
}

fn build(layout: ButtonLayout) -> Build {
    const LOW_LEFT: Point = (-44.0, 30.0);
    const LOW_RIGHT: Point = (44.0, 30.0);
    let left = (-UPPER.0, UPPER.1);
    match layout {
        ButtonLayout::Xbox => Build {
            outline: (
                (0.0, -62.0),
                &[
                    [(20.0, -62.0), (36.0, -66.0), (56.0, -66.0)],
                    [(82.0, -66.0), (104.0, -60.0), (116.0, -46.0)],
                    [(132.0, -22.0), (146.0, 38.0), (146.0, 76.0)],
                    [(146.0, 104.0), (130.0, 114.0), (114.0, 108.0)],
                    [(94.0, 100.0), (84.0, 62.0), (60.0, 60.0)],
                    [(40.0, 58.0), (20.0, 58.0), (0.0, 58.0)],
                ],
            ),
            seam: [(122.0, -36.0), (116.0, 10.0), (100.0, 40.0), (74.0, 63.0)],
            left_stick: left,
            right_stick: LOW_RIGHT,
            d_pad: LOW_LEFT,
            select: (-26.0, -14.0),
            home: (0.0, -40.0),
        },
        ButtonLayout::Nintendo => Build {
            outline: (
                (0.0, -58.0),
                &[
                    [(24.0, -58.0), (40.0, -66.0), (64.0, -66.0)],
                    [(98.0, -66.0), (118.0, -54.0), (128.0, -30.0)],
                    [(140.0, 0.0), (148.0, 50.0), (144.0, 82.0)],
                    [(140.0, 106.0), (120.0, 108.0), (108.0, 90.0)],
                    [(96.0, 70.0), (84.0, 58.0), (62.0, 58.0)],
                    [(40.0, 58.0), (20.0, 58.0), (0.0, 58.0)],
                ],
            ),
            seam: [(133.0, -16.0), (124.0, 20.0), (112.0, 44.0), (92.0, 68.0)],
            left_stick: left,
            right_stick: LOW_RIGHT,
            d_pad: LOW_LEFT,
            select: (-36.0, -38.0),
            home: (20.0, -14.0),
        },
        ButtonLayout::PlayStation => Build {
            outline: (
                (0.0, -62.0),
                &[
                    [(20.0, -62.0), (44.0, -62.0), (54.0, -62.0)],
                    [(82.0, -68.0), (110.0, -66.0), (120.0, -48.0)],
                    [(136.0, -14.0), (150.0, 50.0), (148.0, 90.0)],
                    [(146.0, 122.0), (122.0, 124.0), (110.0, 100.0)],
                    [(100.0, 80.0), (94.0, 60.0), (76.0, 60.0)],
                    [(50.0, 60.0), (20.0, 60.0), (0.0, 60.0)],
                ],
            ),
            seam: [(56.0, -62.0), (50.0, -10.0), (70.0, 10.0), (90.0, 66.0)],
            left_stick: LOW_LEFT,
            right_stick: LOW_RIGHT,
            d_pad: left,
            select: (-52.0, -46.0),
            home: (0.0, 24.0),
        },
    }
}

fn at((x, y): Point) -> Point {
    (MIDDLE.0 + x * SCALE, MIDDLE.1 + y * SCALE)
}

fn mirrored((x, y): Point) -> Point {
    (-x, y)
}

fn polygon(points: impl IntoIterator<Item = Point>) -> Shape {
    Shape::Polygon(points.into_iter().map(at).collect())
}

/// An arm of the d-pad, up to its middle.
fn arm(middle: Point, direction: Vec2) -> Shape {
    let side = direction.perp() * ARM_HALF_WIDTH;
    let inner = direction * ARM_HALF_WIDTH;
    let outer = direction * ARM_LENGTH;
    let corners = [inner - side, outer - side, outer + side, inner + side];
    polygon(corners.map(|corner| (middle.0 + corner.x, middle.1 + corner.y)))
}

/// The button at a position; `None` for one that these controllers don't have.
pub(super) fn shape(layout: ButtonLayout, button: GamepadButton) -> Option<Shape> {
    let build = build(layout);
    let circle = |center: Point, radius: f32| Shape::Circle(at(center), radius * SCALE);
    let face = |x: f32, y: f32| {
        let center = (UPPER.0 + x * FACE_SPACING, UPPER.1 + y * FACE_SPACING);
        circle(center, FACE_RADIUS)
    };
    let system = |center: Point| match layout {
        ButtonLayout::Xbox | ButtonLayout::Nintendo => circle(center, 6.0),
        ButtonLayout::PlayStation => {
            let (x, y) = at(center);
            Shape::Polygon(rounded((x - 3.5, y - 7.5), (x + 3.5, y + 7.5), 3.4))
        }
    };
    Some(match button {
        GamepadButton::South => face(0.0, 1.0),
        GamepadButton::East => face(1.0, 0.0),
        GamepadButton::North => face(0.0, -1.0),
        GamepadButton::West => face(-1.0, 0.0),
        GamepadButton::RightTrigger => polygon(BUMPER),
        GamepadButton::LeftTrigger => polygon(BUMPER.map(mirrored)),
        GamepadButton::RightTrigger2 => polygon(TRIGGER),
        GamepadButton::LeftTrigger2 => polygon(TRIGGER.map(mirrored)),
        GamepadButton::Select => system(build.select),
        GamepadButton::Start => system(mirrored(build.select)),
        GamepadButton::Mode => circle(build.home, 7.0),
        GamepadButton::LeftThumb => circle(build.left_stick, STICK_RADIUS),
        GamepadButton::RightThumb => circle(build.right_stick, STICK_RADIUS),
        GamepadButton::DPadUp => arm(build.d_pad, Vec2::NEG_Y),
        GamepadButton::DPadDown => arm(build.d_pad, Vec2::Y),
        GamepadButton::DPadLeft => arm(build.d_pad, Vec2::NEG_X),
        GamepadButton::DPadRight => arm(build.d_pad, Vec2::X),
        GamepadButton::C | GamepadButton::Z | GamepadButton::Other(_) => return None,
    })
}

/// How a leader gets from its label's height to the button.
enum Route {
    /// Slanting, from the drawing's margin.
    Slanted,
    /// Straight up or down from the button, then to the margin: past what lies between.
    Square,
}

pub(super) fn leaders(layout: ButtonLayout) -> Vec<Leader> {
    use GamepadButton::*;
    use Route::{Slanted, Square};
    let build = build(layout);
    // From the middle of a thing to the point its leader touches.
    let near = |(x, y): Point, dx: f32, dy: f32| (x + dx, y + dy);
    let (left_stick, right_stick, d_pad) = (build.left_stick, build.right_stick, build.d_pad);
    let up = near(d_pad, -3.0, -15.0);
    let side = near(d_pad, -16.0, 0.0);
    let down = near(d_pad, -3.0, 15.0);
    let across = |dy: f32| near(d_pad, 15.0, dy);
    let on_left: [(GamepadButton, f32, Point, Route); 5] = match layout {
        ButtonLayout::Xbox | ButtonLayout::Nintendo => [
            (LeftThumb, 128.0, near(left_stick, -15.0, -4.0), Slanted),
            (DPadUp, 172.0, up, Slanted),
            (DPadLeft, 206.0, side, Slanted),
            (DPadDown, 240.0, down, Slanted),
            (DPadRight, 274.0, across(3.0), Square),
        ],
        ButtonLayout::PlayStation => [
            (DPadRight, 122.0, across(-3.0), Square),
            (DPadUp, 152.0, up, Slanted),
            (DPadLeft, 182.0, side, Slanted),
            (DPadDown, 212.0, down, Slanted),
            (LeftThumb, 252.0, near(left_stick, -15.0, 6.0), Slanted),
        ],
    };
    let shoulders_and_face = [
        (LeftTrigger2, Left, 46.0, (-90.0, -98.0), Slanted),
        (LeftTrigger, Left, 84.0, (-104.0, -67.0), Slanted),
        (RightTrigger2, Right, 46.0, (90.0, -98.0), Slanted),
        (RightTrigger, Right, 84.0, (104.0, -67.0), Slanted),
        (West, Right, 122.0, near(UPPER, -19.0, -9.0), Square),
        (North, Right, 152.0, near(UPPER, 7.0, -23.0), Slanted),
        (East, Right, 182.0, near(UPPER, 27.0, 2.0), Slanted),
        (South, Right, 212.0, near(UPPER, 7.0, 23.0), Slanted),
        (
            RightThumb,
            Right,
            252.0,
            near(right_stick, 15.0, 6.0),
            Slanted,
        ),
    ];
    let on_left = on_left
        .into_iter()
        .map(|(button, height, tip, route)| (button, Left, height, tip, route));
    let beside = on_left
        .chain(shoulders_and_face)
        .map(|(button, side, height, tip, route)| {
            let (tip, end) = (at(tip), margin(side));
            let knee = match (route, side) {
                (Square, _) => tip.0,
                (Slanted, LeaderSide::Left) => end + 14.0,
                (Slanted, LeaderSide::Right) => end - 14.0,
            };
            leader(button, side, vec![(end, height), (knee, height), tip])
        });
    // Select and Start are in the middle, so theirs go up between the shoulder buttons.
    let above = [
        (Select, Left, build.select),
        (Start, Right, mirrored(build.select)),
    ];
    let above = above.map(|(button, side, center)| {
        let tip = at(near(center, 0.0, -5.0));
        let outwards = match side {
            LeaderSide::Left => -LABEL_GAP,
            LeaderSide::Right => LABEL_GAP,
        };
        let points = vec![(tip.0 + outwards, TOP_LEADER_Y), (tip.0, TOP_LEADER_Y), tip];
        leader(button, side, points)
    });
    beside.chain(above).collect()
}

fn leader(button: GamepadButton, side: LeaderSide, points: Vec<Point>) -> Leader {
    Leader::new(DrawnPart::Input(BoundInput::Pad(button)), side, points)
}

pub(super) fn draw(sketch: &mut Sketch, layout: ButtonLayout) {
    let build = build(layout);
    construction(sketch, &build);
    sketch.ink = 0.9;
    outline(sketch, &build);
    sketch.ink = 0.35;
    for side in [1.0, -1.0] {
        let [from, first, second, to] = build.seam.map(|(x, y)| at((x * side, y)));
        sketch.stroke_path(|path| {
            path.move_to(from.0, from.1);
            path.cubic_to(first.0, first.1, second.0, second.1, to.0, to.1);
        });
    }
    if layout == ButtonLayout::PlayStation {
        // The touchpad.
        let (min, max) = (at((-44.0, -58.0)), at((44.0, -12.0)));
        sketch.ink = 0.5;
        sketch.polygon(&rounded(min, max, 6.0));
    }
    if layout == ButtonLayout::Nintendo {
        // The capture button.
        let (x, y) = at(mirrored(build.home));
        sketch.ink = 0.5;
        sketch.polygon(&rounded((x - 5.0, y - 5.0), (x + 5.0, y + 5.0), 1.5));
    }

    sketch.ink = 0.8;
    for button in [
        GamepadButton::LeftTrigger,
        GamepadButton::RightTrigger,
        GamepadButton::LeftTrigger2,
        GamepadButton::RightTrigger2,
        GamepadButton::LeftThumb,
        GamepadButton::RightThumb,
        GamepadButton::South,
        GamepadButton::East,
        GamepadButton::North,
        GamepadButton::West,
        GamepadButton::Select,
        GamepadButton::Start,
        GamepadButton::Mode,
    ] {
        if let Some(shape) = shape(layout, button) {
            shape.stroke(sketch);
        }
    }
    for stick in [build.left_stick, build.right_stick] {
        sketch.ink = 0.8;
        sketch.circle(at(stick), 13.0 * SCALE);
        sketch.ink = 0.4;
        sketch.circle(at(stick), (STICK_RADIUS + 3.0) * SCALE);
    }
    d_pad(sketch, build.d_pad);
    marks(sketch, layout);
}

/// Centre lines through the body and its sticks, and its width.
fn construction(sketch: &mut Sketch, build: &Build) {
    sketch.ink = 0.22;
    let line = |sketch: &mut Sketch, from: Point, to: Point| {
        centre_line(sketch, at(from), at(to), 5.0);
    };
    line(sketch, (0.0, -76.0), (0.0, 112.0));
    line(sketch, (-150.0, UPPER.1), (150.0, UPPER.1));
    for (x, y) in [build.left_stick, build.right_stick, build.d_pad, UPPER] {
        line(sketch, (x, y - 34.0), (x, y + 34.0));
        line(sketch, (x - 34.0, y), (x + 34.0, y));
    }
    sketch.ink = 0.3;
    let (left, foot) = at((-146.0, 132.0));
    dimension_line(sketch, left, at((146.0, 0.0)).0, foot);
}

fn outline(sketch: &mut Sketch, build: &Build) {
    let (start, curves) = build.outline;
    let ends: Vec<Point> = [start]
        .into_iter()
        .chain(curves.iter().map(|&[.., end]| end))
        .collect();
    sketch.stroke_path(|path| {
        let (x, y) = at(start);
        path.move_to(x, y);
        let mut curve_to = |first: Point, second: Point, end: Point| {
            let (first, second, end) = (at(first), at(second), at(end));
            path.cubic_to(first.0, first.1, second.0, second.1, end.0, end.1);
        };
        for &[first, second, end] in curves {
            curve_to(first, second, end);
        }
        // And back up the other side.
        for (&[first, second, _], &from) in curves.iter().zip(&ends).rev() {
            curve_to(mirrored(second), mirrored(first), mirrored(from));
        }
        path.close();
    });
}

fn d_pad(sketch: &mut Sketch, (x, y): Point) {
    let (long, half) = (ARM_LENGTH, ARM_HALF_WIDTH);
    let cross = [
        (-half, -long),
        (half, -long),
        (half, -half),
        (long, -half),
        (long, half),
        (half, half),
        (half, long),
        (-half, long),
        (-half, half),
        (-long, half),
        (-long, -half),
        (-half, -half),
    ];
    sketch.ink = 0.8;
    sketch.polygon(&cross.map(|(dx, dy)| at((x + dx, y + dy))));
    sketch.ink = 0.4;
    sketch.circle(at((x, y)), (long + 4.0) * SCALE);
    for quarter in 0..4 {
        let direction = Vec2::from_angle(quarter as f32 * std::f32::consts::FRAC_PI_2);
        let tip = |out: f32, aside: f32| {
            let point = direction * out + direction.perp() * aside;
            at((x + point.x, y + point.y))
        };
        sketch.polygon(&[tip(16.0, 0.0), tip(12.0, 3.0), tip(12.0, -3.0)]);
    }
}

/// What is printed on the buttons.
fn marks(sketch: &mut Sketch, layout: ButtonLayout) {
    sketch.ink = 1.0;
    for button in [
        GamepadButton::South,
        GamepadButton::East,
        GamepadButton::North,
        GamepadButton::West,
    ] {
        if let (Some(Shape::Circle(center, _)), ButtonCap::Face(face)) =
            (shape(layout, button), layout.cap(button))
        {
            caps::face_mark(sketch, face, whole(center));
        }
    }
    for (button, center) in [
        (GamepadButton::LeftTrigger2, (-83.0, -93.0)),
        (GamepadButton::RightTrigger2, (83.0, -93.0)),
        (GamepadButton::LeftTrigger, (-84.0, -72.0)),
        (GamepadButton::RightTrigger, (84.0, -72.0)),
    ] {
        if let ButtonCap::Bumper(name) | ButtonCap::Trigger(name) = layout.cap(button) {
            let (x, y) = whole(at(center));
            caps::letters(sketch, name, x, y + 4.0);
        }
    }
    let system = build(layout).select;
    let (left, right) = (at(system), at(mirrored(system)));
    match layout {
        ButtonLayout::Xbox => {
            for y in [-2.0, 0.0, 2.0] {
                sketch.line((right.0 - 3.0, right.1 + y), (right.0 + 3.0, right.1 + y));
            }
            let square = |x: f32, y: f32| rounded((x - 2.5, y - 2.0), (x + 1.5, y + 1.0), 0.1);
            sketch.polygon(&square(left.0, left.1));
            sketch.polygon(&square(left.0 + 1.5, left.1 + 1.5));
        }
        ButtonLayout::Nintendo => {
            for (x, y) in [left, right] {
                sketch.line((x - 3.5, y), (x + 3.5, y));
            }
            sketch.line((right.0, right.1 - 3.5), (right.0, right.1 + 3.5));
        }
        // Theirs are printed beside them, too small to draw.
        ButtonLayout::PlayStation => {}
    }
    // The logo's place.
    sketch.ink = 0.5;
    sketch.polyline(&arc_points(
        at(build(layout).home),
        4.0,
        0.0,
        std::f32::consts::PI,
    ));
}

/// On whole pixels, for the letters of the pixel font.
fn whole((x, y): Point) -> Point {
    (x.round(), y.round())
}
