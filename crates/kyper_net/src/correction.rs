//! Smooth rollbacks: only what a prediction got wrong is eased out, not the body's motion.
//!
//! When it rolls back, lightyear keeps the pose each body was last drawn at
//! ([`PreviousVisual`]), takes the gap to the pose it draws next as the prediction's error, and
//! eases that out. But the kept pose is a frame old: the gap also holds the frame's own
//! motion, so with every rollback a body stands still for a frame and then catches up. This
//! moves the kept pose on by that motion before lightyear measures the gap.

use avian2d::prelude::*;
use bevy::prelude::*;
use lightyear::frame_interpolation::FrameInterpolationSystems;
use lightyear::prediction::correction::PreviousVisual;

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        // Before the interpolation, after which lightyear measures the gap and drops the
        // kept pose: so every one seen here was kept in this frame.
        advance_previous_visuals.before(FrameInterpolationSystems::Interpolate),
    );
}

fn advance_previous_visuals(
    time: Res<Time<Virtual>>,
    mut positions: Query<(&mut PreviousVisual<Position>, &LinearVelocity)>,
    mut rotations: Query<(&mut PreviousVisual<Rotation>, &AngularVelocity)>,
) {
    let frame = time.delta_secs();
    for (mut previous, velocity) in &mut positions {
        previous.0.0 += velocity.0 * frame;
    }
    for (mut previous, velocity) in &mut rotations {
        previous.0 *= Rotation::radians(velocity.0 * frame);
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_kept_pose_moves_on_by_the_frame() {
        let mut app = App::new();
        let mut time = Time::<Virtual>::default();
        time.advance_by(Duration::from_millis(20));
        app.insert_resource(time)
            .add_systems(Update, advance_previous_visuals);
        let body = app
            .world_mut()
            .spawn((
                PreviousVisual(Position(Vec2::new(1.0, 2.0))),
                PreviousVisual(Rotation::radians(0.5)),
                LinearVelocity(Vec2::new(10.0, -5.0)),
                AngularVelocity(2.0),
            ))
            .id();

        app.update();

        let position = app.world().get::<PreviousVisual<Position>>(body).unwrap();
        assert!(position.0.distance(Vec2::new(1.2, 1.9)) < 1e-5);
        let rotation = app.world().get::<PreviousVisual<Rotation>>(body).unwrap();
        assert!((rotation.0.as_radians() - 0.54).abs() < 1e-5);
    }
}
