//! A keyboard, and a mouse in front of it. The keys carry their own names, so only the mouse has
//! leaders.

use bevy::prelude::*;

use super::LeaderSide::{Left, Right};
use super::{DRAWING_SIZE, DrawnPart, Leader, Shape, dimension_line, rounded};
use crate::bindings::BoundInput;
use crate::icons::{Point, Sketch, caps, centre_line};
use crate::input::key_label;

/// The width of a letter key, with the gap to the next one.
const UNIT: f32 = 31.0;
const KEY_GAP: f32 = 3.0;
const TOP: f32 = 8.0;
/// Between the number keys and the row above.
const TOP_ROW_GAP: f32 = 6.0;

/// The keys of each row, with their widths in [`UNIT`]s; one without a code is a gap.
#[rustfmt::skip]
const ROWS: [&[(Option<KeyCode>, f32)]; 6] = {
    use KeyCode::*;
    [
        &[
            (Some(Escape), 1.0), (None, 1.0),
            (Some(F1), 1.0), (Some(F2), 1.0), (Some(F3), 1.0), (Some(F4), 1.0), (None, 0.5),
            (Some(F5), 1.0), (Some(F6), 1.0), (Some(F7), 1.0), (Some(F8), 1.0), (None, 0.5),
            (Some(F9), 1.0), (Some(F10), 1.0), (Some(F11), 1.0), (Some(F12), 1.0),
        ],
        &[
            (Some(Backquote), 1.0), (Some(Digit1), 1.0), (Some(Digit2), 1.0), (Some(Digit3), 1.0),
            (Some(Digit4), 1.0), (Some(Digit5), 1.0), (Some(Digit6), 1.0), (Some(Digit7), 1.0),
            (Some(Digit8), 1.0), (Some(Digit9), 1.0), (Some(Digit0), 1.0), (Some(Minus), 1.0),
            (Some(Equal), 1.0), (Some(Backspace), 2.0), (None, 0.5),
            (Some(Insert), 1.0), (Some(Home), 1.0), (Some(PageUp), 1.0),
        ],
        &[
            (Some(Tab), 1.5), (Some(KeyQ), 1.0), (Some(KeyW), 1.0), (Some(KeyE), 1.0),
            (Some(KeyR), 1.0), (Some(KeyT), 1.0), (Some(KeyY), 1.0), (Some(KeyU), 1.0),
            (Some(KeyI), 1.0), (Some(KeyO), 1.0), (Some(KeyP), 1.0), (Some(BracketLeft), 1.0),
            (Some(BracketRight), 1.0), (Some(Backslash), 1.5), (None, 0.5),
            (Some(Delete), 1.0), (Some(End), 1.0), (Some(PageDown), 1.0),
        ],
        &[
            (Some(CapsLock), 1.75), (Some(KeyA), 1.0), (Some(KeyS), 1.0), (Some(KeyD), 1.0),
            (Some(KeyF), 1.0), (Some(KeyG), 1.0), (Some(KeyH), 1.0), (Some(KeyJ), 1.0),
            (Some(KeyK), 1.0), (Some(KeyL), 1.0), (Some(Semicolon), 1.0), (Some(Quote), 1.0),
            (Some(Enter), 2.25),
        ],
        &[
            (Some(ShiftLeft), 2.25), (Some(KeyZ), 1.0), (Some(KeyX), 1.0), (Some(KeyC), 1.0),
            (Some(KeyV), 1.0), (Some(KeyB), 1.0), (Some(KeyN), 1.0), (Some(KeyM), 1.0),
            (Some(Comma), 1.0), (Some(Period), 1.0), (Some(Slash), 1.0), (Some(ShiftRight), 2.75),
            (None, 1.5), (Some(ArrowUp), 1.0),
        ],
        &[
            (Some(ControlLeft), 1.5), (Some(SuperLeft), 1.25), (Some(AltLeft), 1.25),
            (Some(Space), 6.5), (Some(AltRight), 1.5), (Some(SuperRight), 1.5),
            (Some(ControlRight), 1.5), (None, 0.5),
            (Some(ArrowLeft), 1.0), (Some(ArrowDown), 1.0), (Some(ArrowRight), 1.0),
        ],
    ]
};

/// Every key with its corners.
fn keys() -> impl Iterator<Item = (KeyCode, Point, Point)> {
    let width = 18.5 * UNIT - KEY_GAP;
    let start = ((DRAWING_SIZE.x - width) / 2.0).floor() + 0.5;
    ROWS.into_iter().enumerate().flat_map(move |(row, keys)| {
        let gap = if row == 0 { 0.0 } else { TOP_ROW_GAP };
        let top = TOP + 0.5 + row as f32 * UNIT + gap;
        keys.iter()
            .scan(start, |left, &(key, units)| {
                let from = *left;
                *left += units * UNIT;
                Some((key, from, *left - KEY_GAP))
            })
            .filter_map(move |(key, left, right)| {
                Some((key?, (left, top), (right, top + UNIT - KEY_GAP)))
            })
    })
}

/// The mouse's body.
const MOUSE_MIN: Point = (251.5, 218.5);
const MOUSE_MAX: Point = (328.5, 336.5);
const MOUSE_MIDDLE: f32 = 290.0;
/// Where its buttons end, and how round it is.
const MOUSE_SPLIT: f32 = 266.5;
const MOUSE_RADIUS: f32 = 34.0;

fn mouse_button(left: f32, right: f32, is_left: bool) -> Shape {
    // The body's outline as far as the button goes.
    let body = rounded(MOUSE_MIN, MOUSE_MAX, MOUSE_RADIUS);
    let on_side = |&(x, y): &Point| (x < MOUSE_MIDDLE) == is_left && y < MOUSE_SPLIT;
    let mut points: Vec<Point> = body.into_iter().filter(on_side).collect();
    match is_left {
        true => points.extend([
            (right, MOUSE_MIN.1),
            (right, MOUSE_SPLIT),
            (left, MOUSE_SPLIT),
        ]),
        false => points.extend([
            (right, MOUSE_SPLIT),
            (left, MOUSE_SPLIT),
            (left, MOUSE_MIN.1),
        ]),
    }
    Shape::Polygon(points)
}

/// `None` for a key or button that isn't on the drawing.
pub(super) fn shape(part: DrawnPart) -> Option<Shape> {
    let rectangle = |min, max| Some(Shape::Polygon(rounded(min, max, 3.0)));
    match part {
        DrawnPart::Mouse => Some(Shape::Polygon(rounded(MOUSE_MIN, MOUSE_MAX, MOUSE_RADIUS))),
        DrawnPart::Input(BoundInput::Key(wanted)) => {
            let (_, min, max) = keys().find(|&(key, ..)| key == wanted)?;
            rectangle(min, max)
        }
        DrawnPart::Input(BoundInput::Mouse(button)) => match button {
            MouseButton::Left => Some(mouse_button(MOUSE_MIN.0, MOUSE_MIDDLE, true)),
            MouseButton::Right => Some(mouse_button(MOUSE_MIDDLE, MOUSE_MAX.0, false)),
            MouseButton::Middle => rectangle((285.5, 230.5), (294.5, 252.5)),
            // The thumb's, forward before back.
            MouseButton::Forward => rectangle((247.5, 274.5), (255.5, 290.5)),
            MouseButton::Back => rectangle((247.5, 294.5), (255.5, 310.5)),
            MouseButton::Other(_) => None,
        },
        DrawnPart::Input(BoundInput::Pad(_)) => None,
    }
}

pub(super) fn leaders() -> Vec<Leader> {
    let button = |button| DrawnPart::Input(BoundInput::Mouse(button));
    [
        (button(MouseButton::Left), Left, 228.0, (268.0, 246.0)),
        (button(MouseButton::Forward), Left, 268.0, (251.0, 282.0)),
        (button(MouseButton::Back), Left, 302.0, (251.0, 302.0)),
        (button(MouseButton::Middle), Right, 218.0, (290.0, 236.0)),
        (button(MouseButton::Right), Right, 256.0, (314.0, 250.0)),
        (DrawnPart::Mouse, Right, 302.0, (300.0, 302.0)),
    ]
    .into_iter()
    .map(|(part, side, height, tip)| {
        let (end, knee) = match side {
            Left => (190.0, 214.0),
            Right => (390.0, 366.0),
        };
        Leader::new(part, side, vec![(end, height), (knee, height), tip])
    })
    .collect()
}

/// What a key's label is on the drawing, where many are narrower than their names.
fn printed(key: KeyCode) -> String {
    let short = match key {
        KeyCode::Backspace => "BKSP",
        KeyCode::CapsLock => "CAPS",
        KeyCode::ShiftRight => "SHIFT",
        KeyCode::ControlRight => "CTRL",
        KeyCode::AltRight => "ALT",
        KeyCode::SuperLeft | KeyCode::SuperRight => "OS",
        KeyCode::Insert => "INS",
        KeyCode::Home => "HOM",
        KeyCode::PageUp => "PGU",
        KeyCode::PageDown => "PGD",
        KeyCode::Delete => "DEL",
        _ => return key_label(key),
    };
    short.into()
}

pub(super) fn draw(sketch: &mut Sketch, in_use: &[KeyCode]) {
    use std::f32::consts::{FRAC_PI_2, PI};
    for (key, min, max) in keys() {
        let used = in_use.contains(&key);
        sketch.ink = if used { 0.85 } else { 0.2 };
        sketch.polygon(&rounded(min, max, 3.0));
        sketch.ink = if used { 1.0 } else { 0.3 };
        let middle = ((min.0 + max.0) / 2.0, (min.1 + max.1) / 2.0);
        let arrow = match key {
            KeyCode::ArrowUp => Some(0.0),
            KeyCode::ArrowRight => Some(FRAC_PI_2),
            KeyCode::ArrowDown => Some(PI),
            KeyCode::ArrowLeft => Some(-FRAC_PI_2),
            _ => None,
        };
        match arrow {
            Some(angle) => {
                let out = Vec2::new(angle.sin(), -angle.cos());
                let at = |ahead: f32, aside: f32| {
                    let point = Vec2::from(middle) + out * ahead + out.perp() * aside;
                    (point.x, point.y)
                };
                sketch.line(at(-5.0, 0.0), at(5.0, 0.0));
                sketch.polyline(&[at(1.0, 4.0), at(5.0, 0.0), at(1.0, -4.0)]);
            }
            None => caps::letters(
                sketch,
                &printed(key),
                middle.0.round(),
                middle.1.round() + 4.0,
            ),
        }
    }

    sketch.ink = 0.22;
    centre_line(sketch, (MOUSE_MIDDLE, 208.0), (MOUSE_MIDDLE, 346.0), 5.0);
    centre_line(sketch, (238.0, MOUSE_SPLIT), (342.0, MOUSE_SPLIT), 5.0);
    sketch.ink = 0.3;
    dimension_line(sketch, MOUSE_MIN.0, MOUSE_MAX.0, 343.0);
    sketch.ink = 0.85;
    for part in [
        DrawnPart::Mouse,
        DrawnPart::Input(BoundInput::Mouse(MouseButton::Middle)),
        DrawnPart::Input(BoundInput::Mouse(MouseButton::Forward)),
        DrawnPart::Input(BoundInput::Mouse(MouseButton::Back)),
    ] {
        if let Some(shape) = shape(part) {
            shape.stroke(sketch);
        }
    }
    sketch.line((MOUSE_MIN.0, MOUSE_SPLIT), (MOUSE_MAX.0, MOUSE_SPLIT));
    sketch.line((MOUSE_MIDDLE, MOUSE_MIN.1), (MOUSE_MIDDLE, 230.5));
    sketch.line((MOUSE_MIDDLE, 252.5), (MOUSE_MIDDLE, MOUSE_SPLIT));
}
