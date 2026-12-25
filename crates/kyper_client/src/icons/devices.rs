//! The player's devices as technical drawings, for the controls screen: each type of controller,
//! or a keyboard with a mouse. Leaders run from what can be pressed to the drawing's margins,
//! where the screen writes what it does ([`Leader`]).
//!
//! They are drawn at the size they show at, like the icons, in two layers: the drawing itself,
//! and the one part that is lit, which the screen tints on its own.

mod controller;
mod keyboard;

use bevy::prelude::*;
use tiny_skia::Pixmap;

use super::{Point, Sketch, ui_image};
use crate::bindings::BoundInput;
use crate::button_labels::ButtonLayout;

/// The size of every drawing (logical px).
pub const DRAWING_SIZE: Vec2 = Vec2::new(580.0, 350.0);
/// How wide a leader's label can be (logical px).
pub const LEADER_LABEL_WIDTH: f32 = 118.0;
/// Between a label and its leader.
const LABEL_GAP: f32 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawnDevice {
    Controller(ButtonLayout),
    KeyboardMouse,
}

/// What a drawing can light up, and what a leader points at. A stick is the button it clicks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrawnPart {
    Input(BoundInput),
    /// The mouse as a whole, moved.
    Mouse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaderSide {
    Left,
    Right,
}

/// A line from a part to its label.
#[derive(Debug, Clone)]
pub struct Leader {
    pub part: DrawnPart,
    /// The side of the leader's end that the label is on.
    pub side: LeaderSide,
    /// From the label's end to the part.
    points: Vec<Point>,
}

impl Leader {
    fn new(part: DrawnPart, side: LeaderSide, points: Vec<Point>) -> Self {
        Self { part, side, points }
    }

    /// The middle of the label's edge that faces the drawing.
    pub fn label_at(&self) -> Vec2 {
        let end = Vec2::from(self.points[0]);
        match self.side {
            LeaderSide::Left => end - Vec2::X * LABEL_GAP,
            LeaderSide::Right => end + Vec2::X * LABEL_GAP,
        }
    }

    fn draw(&self, sketch: &mut Sketch) {
        sketch.polyline(&self.points);
        if let Some(&tip) = self.points.last() {
            sketch.fill_circle(tip, 1.8);
        }
    }
}

/// Where the leaders of the margins end, on either side.
fn margin(side: LeaderSide) -> f32 {
    let inwards = LEADER_LABEL_WIDTH + LABEL_GAP;
    match side {
        LeaderSide::Left => inwards,
        LeaderSide::Right => DRAWING_SIZE.x - inwards,
    }
}

/// The outline of a part.
enum Shape {
    Circle(Point, f32),
    Polygon(Vec<Point>),
}

impl Shape {
    fn stroke(&self, sketch: &mut Sketch) {
        match self {
            Shape::Circle(center, radius) => sketch.circle(*center, *radius),
            Shape::Polygon(points) => sketch.polygon(points),
        }
    }

    fn fill(&self, sketch: &mut Sketch) {
        match self {
            Shape::Circle(center, radius) => sketch.fill_circle(*center, *radius),
            Shape::Polygon(points) => sketch.fill_polygon(points),
        }
    }
}

impl DrawnDevice {
    pub fn leaders(self) -> Vec<Leader> {
        match self {
            DrawnDevice::Controller(layout) => controller::leaders(layout),
            DrawnDevice::KeyboardMouse => keyboard::leaders(),
        }
    }

    /// The drawing. The keys `in_use` stand out from the others.
    pub fn draw(self, in_use: &[KeyCode], ui_scale: f32) -> Image {
        let mut sketch = sheet(ui_scale);
        match self {
            DrawnDevice::Controller(layout) => controller::draw(&mut sketch, layout),
            DrawnDevice::KeyboardMouse => keyboard::draw(&mut sketch, in_use),
        }
        sketch.ink = 0.4;
        for leader in self.leaders() {
            leader.draw(&mut sketch);
        }
        ui_image(&sketch.pixmap)
    }

    /// Only `part`, filled, with its leader. Empty if the drawing doesn't have it.
    pub fn draw_lit(self, part: DrawnPart, ui_scale: f32) -> Image {
        let mut sketch = sheet(ui_scale);
        let shape = match (self, part) {
            (DrawnDevice::Controller(layout), DrawnPart::Input(BoundInput::Pad(button))) => {
                controller::shape(layout, button)
            }
            (DrawnDevice::KeyboardMouse, part) => keyboard::shape(part),
            (DrawnDevice::Controller(_), _) => None,
        };
        if let Some(shape) = shape {
            sketch.ink = 0.45;
            shape.fill(&mut sketch);
            sketch.ink = 1.0;
            sketch.width = 2.0;
            shape.stroke(&mut sketch);
        }
        sketch.width = 1.5;
        for leader in self.leaders() {
            if leader.part == part {
                leader.draw(&mut sketch);
            }
        }
        ui_image(&sketch.pixmap)
    }
}

fn sheet(ui_scale: f32) -> Sketch {
    let size = (DRAWING_SIZE * ui_scale).round().as_uvec2().max(UVec2::ONE);
    Sketch {
        pixmap: Pixmap::new(size.x, size.y).expect("a drawing is never empty"),
        scale: ui_scale,
        line_scale: 1.0,
        ink: 1.0,
        width: 1.0,
        dash: None,
    }
}

/// A line with a tick at each end and in the middle, as a length is given on a drawing.
fn dimension_line(sketch: &mut Sketch, from: f32, to: f32, y: f32) {
    sketch.line((from, y), (to, y));
    for x in [from, (from + to) / 2.0, to] {
        sketch.line((x - 3.0, y + 3.0), (x + 3.0, y - 3.0));
    }
    for x in [from, to] {
        sketch.line((x, y - 7.0), (x, y + 5.0));
    }
}

/// A rectangle with round corners.
fn rounded(min: Point, max: Point, radius: f32) -> Vec<Point> {
    use std::f32::consts::FRAC_PI_2;
    [
        ((max.0 - radius, min.1 + radius), 0.0),
        ((max.0 - radius, max.1 - radius), 1.0),
        ((min.0 + radius, max.1 - radius), 2.0),
        ((min.0 + radius, min.1 + radius), 3.0),
    ]
    .into_iter()
    .flat_map(|(center, quarter)| {
        let from = quarter * FRAC_PI_2;
        super::arc_points(center, radius, from, from + FRAC_PI_2)
    })
    .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEVICES: [DrawnDevice; 4] = [
        DrawnDevice::Controller(ButtonLayout::Xbox),
        DrawnDevice::Controller(ButtonLayout::PlayStation),
        DrawnDevice::Controller(ButtonLayout::Nintendo),
        DrawnDevice::KeyboardMouse,
    ];

    /// What has a leader can light up, and labels keep off each other and within the drawing.
    #[test]
    fn leaders_point_at_parts_and_have_room() {
        for device in DEVICES {
            let leaders = device.leaders();
            for (index, leader) in leaders.iter().enumerate() {
                let shape = match (device, leader.part) {
                    (
                        DrawnDevice::Controller(layout),
                        DrawnPart::Input(BoundInput::Pad(button)),
                    ) => controller::shape(layout, button),
                    (_, part) => keyboard::shape(part),
                };
                assert!(shape.is_some(), "{device:?} {:?}", leader.part);
                let at = leader.label_at();
                let far = match leader.side {
                    LeaderSide::Left => at.x - LEADER_LABEL_WIDTH,
                    LeaderSide::Right => at.x + LEADER_LABEL_WIDTH,
                };
                assert!((0.0..=DRAWING_SIZE.x).contains(&far), "{:?}", leader.part);
                for other in &leaders[index + 1..] {
                    let near = (other.label_at().y - at.y).abs();
                    assert!(
                        other.side != leader.side || near >= 26.0,
                        "{device:?}: {:?} and {:?}",
                        leader.part,
                        other.part
                    );
                }
            }
        }
    }

    /// `KYPER_DEVICE_SHEET=<file.rgba>`: writes the drawings one below the other at 2×, like the
    /// icons' `icon_sheet`.
    #[test]
    #[ignore = "writes a sheet of the drawings to look at: KYPER_DEVICE_SHEET=<file.rgba> cargo test --workspace device_sheet -- --ignored --nocapture"]
    fn device_sheet() {
        let path =
            std::env::var_os("KYPER_DEVICE_SHEET").expect("KYPER_DEVICE_SHEET names the file");
        let in_use = [KeyCode::KeyW, KeyCode::Space, KeyCode::ShiftLeft];
        let sheet: Vec<u8> = DEVICES
            .into_iter()
            .flat_map(|device| device.draw(&in_use, 2.0).data.expect("drawn on the CPU"))
            .collect();
        std::fs::write(&path, sheet).expect("the sheet is written");
        let size = DRAWING_SIZE * 2.0;
        println!("device sheet: {}x{}", size.x, size.y * DEVICES.len() as f32);
    }
}
