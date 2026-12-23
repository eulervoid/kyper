//! The loading screen's animation: a hypocycloid, the closed curve that a point on a circle
//! draws as it rolls around inside a larger one. The phase of its height slowly shifts against
//! that of its width, so it keeps changing its shape, as if it turned in space.
//!
//! Drawn with tiny-skia into an image node: that takes the same pipeline as the text beside
//! it, so the animation needs none of its own to compile first.

use std::f32::consts::TAU;
use std::time::Duration;

use bevy::prelude::*;
use tiny_skia::{LineCap, LineJoin, Paint, PathBuilder, Pixmap, Stroke, Transform};

use crate::icons::ui_image;
use crate::ui::colors;

/// The radii of the fixed circle and of the one that rolls inside it. Without a common
/// divisor: the first is the number of the curve's cusps, the second how often it goes round
/// before it closes. Most other pairs collapse to a thin sliver at some phases.
const FIXED_RADIUS: u32 = 7;
const ROLLING_RADIUS: u32 = 3;
/// Radius (px) of the fixed circle on screen, which the curve never leaves.
const RADIUS: f32 = 80.0;
/// Room (px) around the curve for the width of its line.
const MARGIN: f32 = 2.0;
/// Width and height (px) of the node it is drawn in.
pub const SIZE: f32 = 2.0 * (RADIUS + MARGIN);
const SEGMENTS: u32 = 720;
/// The angle the rolling circle goes round until the curve closes; shifted by as much, the
/// curve has its first shape again.
const FULL_ANGLE: f32 = ROLLING_RADIUS as f32 * TAU;
/// How long the curve takes to come back to its first shape.
const PERIOD: Duration = Duration::from_secs(30);
/// The most a frame moves it, so that it goes on from where it was after a long one.
const LONGEST_STEP: Duration = Duration::from_millis(100);

/// The curve, at this phase shift (radians) of its height against its width.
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
        stroke_curve(&mut pixmap, cycloid.shift, size.x as f32 / SIZE);
        image_node.image = images.add(ui_image(&pixmap));
    }
}

fn next_shift(shift: f32, frame_time: Duration) -> f32 {
    let step = frame_time.min(LONGEST_STEP).as_secs_f32() / PERIOD.as_secs_f32();
    (shift + step * FULL_ANGLE) % FULL_ANGLE
}

/// The curve, within a unit circle, where the rolling circle's centre is at `angle`.
fn point(angle: f32, shift: f32) -> Vec2 {
    let rolling = ROLLING_RADIUS as f32 / FIXED_RADIUS as f32;
    let centre = 1.0 - rolling;
    // How much faster the circle spins than it goes round.
    let spin = centre / rolling;
    let shifted = angle + shift;
    Vec2::new(
        centre * angle.cos() + rolling * (spin * angle).cos(),
        centre * shifted.sin() - rolling * (spin * shifted).sin(),
    )
}

/// The curve's point at the start of `segment`, in px within its node.
fn position(segment: u32, shift: f32) -> Vec2 {
    let angle = segment as f32 / SEGMENTS as f32 * FULL_ANGLE;
    point(angle, shift) * RADIUS + SIZE / 2.0
}

fn stroke_curve(pixmap: &mut Pixmap, shift: f32, scale: f32) {
    let mut path = PathBuilder::new();
    for segment in 0..SEGMENTS {
        let position = position(segment, shift);
        match segment {
            0 => path.move_to(position.x, position.y),
            _ => path.line_to(position.x, position.y),
        }
    }
    path.close();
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
            let shift = shift_step as f32 / 32.0 * FULL_ANGLE;
            for segment in 0..SEGMENTS {
                let position = position(segment, shift);
                assert!(position.min_element() >= 0.0 && position.max_element() <= SIZE);
            }
        }
    }

    #[test]
    fn the_curve_does_not_jump_as_its_shift_starts_over() {
        for segment in 0..SEGMENTS {
            let moved = position(segment, 0.0).distance(position(segment, FULL_ANGLE));
            assert!(moved < 0.1, "segment {segment} moved {moved} px");
        }
    }
}
