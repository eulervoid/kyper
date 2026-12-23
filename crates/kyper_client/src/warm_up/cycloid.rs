//! The loading screen's animation: a cycloid whose height runs ever further ahead of its
//! length, so its arches lean over, turn upside down and come back.
//!
//! Drawn with tiny-skia into an image node: that takes the same pipeline as the text beside
//! it, so the animation needs none of its own to compile first.

use std::f32::consts::TAU;
use std::time::Duration;

use bevy::prelude::*;
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::icons::ui_image;
use crate::ui::colors;

const ARCHES: u32 = 5;
/// Radius (px) of the circle that rolls the cycloid.
const RADIUS: f32 = 14.0;
/// Room (px) around the curve for the width of its line.
const MARGIN: f32 = 2.0;
/// Size (px) of the node it is drawn in.
pub const SIZE: Vec2 = Vec2::new(
    ARCHES as f32 * TAU * RADIUS + 2.0 * MARGIN,
    2.0 * RADIUS + 2.0 * MARGIN,
);
const SEGMENTS_PER_ARCH: u32 = 48;
/// How long the curve takes to come back to its first shape.
const PERIOD: Duration = Duration::from_secs(6);
/// The most a frame moves it, so that it goes on from where it was after a long one.
const LONGEST_STEP: Duration = Duration::from_millis(100);

/// The curve, at this phase shift (radians) of its height against its length.
#[derive(Component, Default)]
#[require(ImageNode = ImageNode::default().with_color(colors::TEXT))]
pub struct Cycloid {
    shift: f32,
}

pub fn draw_cycloid(
    time: Res<Time<Real>>,
    mut images: ResMut<Assets<Image>>,
    mut cycloids: Query<(&mut Cycloid, &ComputedNode, &mut ImageNode)>,
) {
    for (mut cycloid, node, mut image_node) in &mut cycloids {
        cycloid.shift = next_shift(cycloid.shift, time.delta());
        // Not laid out yet in the first frame.
        let size = node.size().round().as_uvec2();
        let Some(mut pixmap) = Pixmap::new(size.x, size.y) else {
            continue;
        };
        stroke_curve(&mut pixmap, cycloid.shift, size.x as f32 / SIZE.x);
        image_node.image = images.add(ui_image(&pixmap));
    }
}

fn next_shift(shift: f32, frame_time: Duration) -> f32 {
    let step = frame_time.min(LONGEST_STEP).as_secs_f32() / PERIOD.as_secs_f32();
    (shift + step * TAU) % TAU
}

/// The curve at `angle` of the rolling circle, in units of its radius, y down.
fn point(angle: f32, shift: f32) -> Vec2 {
    Vec2::new(angle - angle.sin(), (angle + shift).cos())
}

fn stroke_curve(pixmap: &mut Pixmap, shift: f32, scale: f32) {
    let mut path = PathBuilder::new();
    for segment in 0..=ARCHES * SEGMENTS_PER_ARCH {
        let angle = segment as f32 / SEGMENTS_PER_ARCH as f32 * TAU;
        let position = (point(angle, shift) + Vec2::Y) * RADIUS + MARGIN;
        match segment {
            0 => path.move_to(position.x, position.y),
            _ => path.line_to(position.x, position.y),
        }
    }
    let path = path.finish().expect("the curve has many points");
    let mut paint = Paint::default();
    paint.set_color_rgba8(255, 255, 255, 255);
    let stroke = Stroke {
        width: 1.0,
        line_cap: LineCap::Round,
        line_join: LineJoin::Round,
        ..default()
    };
    let transform = Transform::from_scale(scale, scale);
    pixmap.stroke_path(&path, &paint, &stroke, transform, None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_frame_moves_the_curve_no_further_than_the_longest_step() {
        let after_freeze = next_shift(1.0, Duration::from_secs(5));
        assert_eq!(after_freeze, next_shift(1.0, LONGEST_STEP));
    }

    #[test]
    fn the_curve_stays_within_its_node_at_every_shift() {
        for shift_step in 0..32 {
            let shift = shift_step as f32 / 32.0 * TAU;
            for segment in 0..=ARCHES * SEGMENTS_PER_ARCH {
                let angle = segment as f32 / SEGMENTS_PER_ARCH as f32 * TAU;
                let position = (point(angle, shift) + Vec2::Y) * RADIUS + MARGIN;
                assert!(position.cmpge(Vec2::ZERO).all() && position.cmple(SIZE).all());
            }
        }
    }
}
