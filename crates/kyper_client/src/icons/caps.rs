//! The buttons in the prompts ([`ButtonCap`]), each in its own shape. They are drawn for lines
//! of the pixel font at 11 px: their letters are the font's own and stand on
//! [`CAP_BASELINE`], level with those around them.

use bevy::prelude::*;
use skrifa::instance::{LocationRef, Size};
use skrifa::outline::{DrawSettings, OutlinePen};
use skrifa::{FontRef, MetadataProvider};
use tiny_skia::PathBuilder;

use super::{Point, Sketch};
use crate::button_labels::{ButtonCap, DPadCap, FaceCap, MouseCap, StickSide, SystemCap};

/// From a cap's top edge to the line its letters stand on.
pub const CAP_BASELINE: f32 = 12.0;
const HEIGHT: f32 = 16.0;
/// The middle of the font's capitals, which are 8 px high.
const MIDDLE: f32 = CAP_BASELINE - 4.0;
/// The middle of the d-pad and the sticks, which are an odd number of px high: so their lines
/// lie on whole pixels too.
const STICK_MIDDLE: f32 = 8.5;
/// How far the font's letters are apart: they all are as wide.
const LETTER_WIDTH: f32 = 7.0;
/// How strong a shape is beside what is printed on it.
const OUTLINE_INK: f32 = 0.7;

const FONT: &[u8] = include_bytes!("../../assets/fonts/DepartureMono-Regular.otf");
/// The font's units per px at 11 px.
const FONT_UNITS: f32 = 50.0;

pub(super) fn size(cap: ButtonCap) -> Vec2 {
    let width = match cap {
        ButtonCap::Key(_)
        | ButtonCap::Keys(_)
        | ButtonCap::Mouse(MouseCap::Button(MouseButton::Other(_))) => {
            text_width(&cap.to_string()) + 6.0
        }
        ButtonCap::Unbound => LETTER_WIDTH + 6.0,
        ButtonCap::Mouse(_) => 13.0,
        ButtonCap::Bumper(name) => text_width(name) + 10.0,
        ButtonCap::Trigger(name) => text_width(name) + 6.0,
        ButtonCap::Face(_)
        | ButtonCap::DPad(_)
        | ButtonCap::Stick(_)
        | ButtonCap::StickClick(_)
        | ButtonCap::System(SystemCap::Home) => 15.0,
        ButtonCap::System(SystemCap::Plus | SystemCap::Minus) => 16.0,
        ButtonCap::System(
            SystemCap::Menu | SystemCap::View | SystemCap::Options | SystemCap::Create,
        ) => 17.0,
    };
    Vec2::new(width, HEIGHT)
}

fn text_width(text: &str) -> f32 {
    text.chars().count() as f32 * LETTER_WIDTH
}

pub(super) fn draw(sketch: &mut Sketch, cap: ButtonCap) {
    let width = size(cap).x;
    let center = (width / 2.0, MIDDLE);
    sketch.ink = OUTLINE_INK;
    match cap {
        ButtonCap::Key(_) | ButtonCap::Keys(_) => key(sketch, width, &cap.to_string()),
        ButtonCap::Unbound => {
            sketch.dash = Some(2.0);
            sketch.polygon(&key_outline(width));
        }
        ButtonCap::Mouse(MouseCap::Button(MouseButton::Other(_))) => {
            key(sketch, width, &cap.to_string());
        }
        ButtonCap::Mouse(part) => mouse(sketch, part),
        ButtonCap::Face(face) => {
            sketch.circle(center, 6.5);
            sketch.ink = 1.0;
            face_mark(sketch, face, center);
        }
        ButtonCap::Bumper(name) => {
            shoulder(sketch, width, 2.5, 4.5);
            sketch.ink = 1.0;
            letters(sketch, name, center.0);
        }
        ButtonCap::Trigger(name) => {
            shoulder(sketch, width, 0.5, 3.0);
            sketch.ink = 1.0;
            letters(sketch, name, center.0);
        }
        ButtonCap::DPad(part) => d_pad(sketch, part),
        ButtonCap::StickClick(side) => {
            let center = (center.0, STICK_MIDDLE);
            sketch.circle(center, 6.5);
            sketch.circle(center, 4.4);
            sketch.ink = 1.0;
            side_letter(sketch, side, center);
        }
        ButtonCap::Stick(side) => {
            let center = (center.0, STICK_MIDDLE);
            sketch.circle(center, 4.4);
            for (x, y) in [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)] {
                let at = |out: f32, across: f32| {
                    (
                        center.0 + x * out + y * across,
                        center.1 + y * out + x * across,
                    )
                };
                sketch.ink = 1.0;
                sketch.fill_polygon(&[at(7.5, 0.0), at(6.0, 1.5), at(6.0, -1.5)]);
            }
            side_letter(sketch, side, center);
        }
        ButtonCap::System(button) => system(sketch, button, center),
    }
}

fn key_outline(width: f32) -> [Point; 4] {
    [
        (0.5, 2.5),
        (width - 0.5, 2.5),
        (width - 0.5, 13.5),
        (0.5, 13.5),
    ]
}

fn key(sketch: &mut Sketch, width: f32, name: &str) {
    sketch.polygon(&key_outline(width));
    sketch.ink = 1.0;
    letters(sketch, name, width / 2.0);
}

/// `text` in the pixel font, centred on `middle`.
fn letters(sketch: &mut Sketch, text: &str, middle: f32) {
    let font = FontRef::new(FONT).expect("the font is one of the game's assets");
    let (characters, outlines) = (font.charmap(), font.outline_glyphs());
    let mut left = middle - text_width(text) / 2.0;
    for character in text.chars() {
        let glyph = characters
            .map(character)
            .and_then(|glyph| outlines.get(glyph));
        if let Some(glyph) = glyph {
            sketch.fill_path(|path| {
                let mut pen = LetterPen { path, left };
                let settings = DrawSettings::unhinted(Size::unscaled(), LocationRef::default());
                // A letter that can't be drawn is left out, like one the font doesn't have.
                let _ = glyph.draw(settings, &mut pen);
            });
        }
        left += LETTER_WIDTH;
    }
}

/// Draws a letter of the font standing on [`CAP_BASELINE`] from `left` on.
struct LetterPen<'a> {
    path: &'a mut PathBuilder,
    left: f32,
}

impl LetterPen<'_> {
    fn at(&self, x: f32, y: f32) -> Point {
        (self.left + x / FONT_UNITS, CAP_BASELINE - y / FONT_UNITS)
    }
}

impl OutlinePen for LetterPen<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.move_to(x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        let (x, y) = self.at(x, y);
        self.path.line_to(x, y);
    }

    fn quad_to(&mut self, control_x: f32, control_y: f32, x: f32, y: f32) {
        let (control, to) = (self.at(control_x, control_y), self.at(x, y));
        self.path.quad_to(control.0, control.1, to.0, to.1);
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        let (first, second, to) = (self.at(x1, y1), self.at(x2, y2), self.at(x, y));
        self.path
            .cubic_to(first.0, first.1, second.0, second.1, to.0, to.1);
    }

    fn close(&mut self) {
        self.path.close();
    }
}

fn face_mark(sketch: &mut Sketch, face: FaceCap, (x, y): Point) {
    match face {
        FaceCap::Letter(letter) => letters(sketch, letter.encode_utf8(&mut [0; 4]), x),
        FaceCap::Cross => {
            sketch.line((x - 2.8, y - 2.8), (x + 2.8, y + 2.8));
            sketch.line((x + 2.8, y - 2.8), (x - 2.8, y + 2.8));
        }
        FaceCap::Circle => sketch.circle((x, y), 3.0),
        FaceCap::Square => sketch.polygon(&[
            (x - 2.5, y - 2.5),
            (x + 2.5, y - 2.5),
            (x + 2.5, y + 2.5),
            (x - 2.5, y + 2.5),
        ]),
        FaceCap::Triangle => {
            sketch.polygon(&[(x, y - 3.6), (x + 3.3, y + 2.0), (x - 3.3, y + 2.0)]);
        }
    }
}

/// A shoulder button from the front, its upper corners rounded by `radius`.
fn shoulder(sketch: &mut Sketch, width: f32, top: f32, radius: f32) {
    let (left, right, bottom) = (0.5, width - 0.5, 13.5);
    sketch.stroke_path(|path| {
        path.move_to(left, bottom);
        path.line_to(left, top + radius);
        path.quad_to(left, top, left + radius, top);
        path.line_to(right - radius, top);
        path.quad_to(right, top, right, top + radius);
        path.line_to(right, bottom);
        path.close();
    });
}

fn d_pad(sketch: &mut Sketch, part: DPadCap) {
    // The outer edges, and those of the arms.
    let (left, right, top, bottom) = (1.5, 13.5, 2.5, 14.5);
    let (arm_left, arm_right, arm_top, arm_bottom) = (5.5, 9.5, 6.5, 10.5);
    sketch.polygon(&[
        (arm_left, top),
        (arm_right, top),
        (arm_right, arm_top),
        (right, arm_top),
        (right, arm_bottom),
        (arm_right, arm_bottom),
        (arm_right, bottom),
        (arm_left, bottom),
        (arm_left, arm_bottom),
        (left, arm_bottom),
        (left, arm_top),
        (arm_left, arm_top),
    ]);
    // Out to the outside of the outline.
    let (from, to) = match part {
        DPadCap::Up => ((5.0, 2.0), (10.0, 7.0)),
        DPadCap::Down => ((5.0, 10.0), (10.0, 15.0)),
        DPadCap::Left => ((1.0, 6.0), (6.0, 11.0)),
        DPadCap::Right => ((9.0, 6.0), (14.0, 11.0)),
        DPadCap::Whole => return,
    };
    sketch.ink = 1.0;
    sketch.fill_polygon(&[from, (to.0, from.1), to, (from.0, to.1)]);
}

/// L or R, smaller than the font's to fit into a stick.
fn side_letter(sketch: &mut Sketch, side: StickSide, (x, y): Point) {
    let rows: [&str; 5] = match side {
        StickSide::Left => ["#  ", "#  ", "#  ", "#  ", "###"],
        StickSide::Right => ["## ", "# #", "## ", "# #", "# #"],
    };
    for (row, pixels) in rows.into_iter().enumerate() {
        for (column, _) in pixels.match_indices('#') {
            let (left, top) = (x - 1.5 + column as f32, y - 2.5 + row as f32);
            sketch.fill_polygon(&[
                (left, top),
                (left + 1.0, top),
                (left + 1.0, top + 1.0),
                (left, top + 1.0),
            ]);
        }
    }
}

fn system(sketch: &mut Sketch, button: SystemCap, (x, y): Point) {
    match button {
        SystemCap::Plus | SystemCap::Minus => {
            sketch.circle((x, y), 6.5);
            sketch.ink = 1.0;
            sketch.width = 2.0;
            sketch.line((x - 3.5, y), (x + 3.5, y));
            if button == SystemCap::Plus {
                sketch.line((x, y - 3.5), (x, y + 3.5));
            }
        }
        SystemCap::Home => {
            sketch.circle((x, y), 6.5);
            sketch.ink = 1.0;
            sketch.polygon(&[
                (x - 2.5, y + 3.0),
                (x - 2.5, y - 0.5),
                (x, y - 3.2),
                (x + 2.5, y - 0.5),
                (x + 2.5, y + 3.0),
            ]);
        }
        SystemCap::Menu | SystemCap::Options => {
            pill(sketch);
            for line in [5.5, 8.5, 11.5] {
                sketch.line((x - 3.5, line), (x + 3.5, line));
            }
        }
        SystemCap::View => {
            pill(sketch);
            sketch.polygon(&[
                (x - 3.0, 5.5),
                (x + 1.0, 5.5),
                (x + 1.0, 8.5),
                (x - 3.0, 8.5),
            ]);
            sketch.polyline(&[
                (x + 1.0, 7.5),
                (x + 3.0, 7.5),
                (x + 3.0, 11.5),
                (x - 1.0, 11.5),
                (x - 1.0, 8.5),
            ]);
        }
        SystemCap::Create => {
            pill(sketch);
            sketch.line((x, 5.5), (x, 11.5));
            sketch.line((x - 4.0, 6.5), (x - 2.0, 11.5));
            sketch.line((x + 4.0, 6.5), (x + 2.0, 11.5));
        }
    }
}

/// The outline of Start and Select; what is on it comes at full strength.
fn pill(sketch: &mut Sketch) {
    let (left, right, top, bottom, radius) = (0.5, 16.5, 2.5, 14.5, 6.0);
    let mut outline = super::arc_points(
        (right - radius, top + radius),
        radius,
        0.0,
        std::f32::consts::PI,
    );
    outline.extend(super::arc_points(
        (left + radius, bottom - radius),
        radius,
        std::f32::consts::PI,
        std::f32::consts::TAU,
    ));
    sketch.polygon(&outline);
    sketch.ink = 1.0;
}

fn mouse(sketch: &mut Sketch, part: MouseCap) {
    let (left, right, top, bottom, middle) = (1.5, 11.5, 1.5, 14.5, 6.5);
    // Where the buttons end.
    let split = 7.5;
    let radius = 4.0;
    let half = |path: &mut PathBuilder, side: f32| {
        path.move_to(middle, top);
        path.line_to(side + (middle - side).signum() * radius, top);
        path.quad_to(side, top, side, top + radius);
        path.line_to(side, split);
        path.line_to(middle, split);
        path.close();
    };
    sketch.stroke_path(|path| {
        path.move_to(left + radius, top);
        path.line_to(right - radius, top);
        path.quad_to(right, top, right, top + radius);
        path.line_to(right, bottom - radius);
        path.quad_to(right, bottom, right - radius, bottom);
        path.line_to(left + radius, bottom);
        path.quad_to(left, bottom, left, bottom - radius);
        path.line_to(left, top + radius);
        path.quad_to(left, top, left + radius, top);
        path.close();
    });
    sketch.line((left, split), (right, split));
    let wheel = [(5.0, 3.0), (8.0, 3.0), (8.0, 7.0), (5.0, 7.0)];
    match part {
        MouseCap::Move => sketch.line((middle, top), (middle, split)),
        MouseCap::Button(MouseButton::Left | MouseButton::Right) => {
            sketch.line((middle, top), (middle, split));
            sketch.ink = 1.0;
            let side = match part {
                MouseCap::Button(MouseButton::Left) => left,
                _ => right,
            };
            sketch.fill_path(|path| half(path, side));
        }
        MouseCap::Button(MouseButton::Middle) => {
            sketch.ink = 1.0;
            sketch.fill_polygon(&wheel);
        }
        MouseCap::Wheel => {
            sketch.ink = 1.0;
            sketch.fill_polygon(&[(6.5, 2.4), (8.5, 4.6), (4.5, 4.6)]);
            sketch.fill_polygon(&[(6.5, 13.0), (8.5, 10.8), (4.5, 10.8)]);
            sketch.line((middle, 4.6), (middle, 10.8));
        }
        // The thumb's, on the left side: forward before back.
        MouseCap::Button(MouseButton::Forward) => {
            sketch.ink = 1.0;
            sketch.fill_polygon(&[(0.0, 5.0), (3.0, 5.0), (3.0, 8.0), (0.0, 8.0)]);
        }
        MouseCap::Button(MouseButton::Back) => {
            sketch.ink = 1.0;
            sketch.fill_polygon(&[(0.0, 9.0), (3.0, 9.0), (3.0, 12.0), (0.0, 12.0)]);
        }
        // Drawn as a key with its number.
        MouseCap::Button(MouseButton::Other(_)) => {}
    }
}
