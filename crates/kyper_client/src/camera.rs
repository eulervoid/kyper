use bevy::{post_process::bloom::Bloom, prelude::*, transform::TransformSystems};

/// Top-down camera that follows a target entity in the XY plane. There is one for the
/// whole session; the menus show over it, and each match points it at the viewed ship.
#[derive(Component, Reflect, Debug)]
#[reflect(Component)]
pub struct FollowCamera {
    /// Stays put without one (between matches).
    pub target: Option<Entity>,
    pub height: f32,
    /// Exponential smoothing rate (1/s). Higher = snappier.
    pub smoothing: f32,
}

pub fn plugin(app: &mut App) {
    app.register_type::<FollowCamera>()
        .add_systems(Startup, spawn_follow_camera)
        .add_systems(
            PostUpdate,
            follow_target.before(TransformSystems::Propagate),
        );
}

fn spawn_follow_camera(mut commands: Commands) {
    let height = 70.0;
    commands
        .spawn((
            Name::new("Camera"),
            Camera3d::default(),
            Bloom::NATURAL,
            Projection::Perspective(PerspectiveProjection {
                fov: 45f32.to_radians(),
                ..default()
            }),
            // Identity rotation looks down -Z with +Y up: a straight top-down view.
            Transform::from_xyz(0.0, 0.0, height),
            FollowCamera {
                target: None,
                height,
                smoothing: 8.0,
            },
        ));
}

fn follow_target(
    time: Res<Time>,
    targets: Query<&Transform, Without<FollowCamera>>,
    mut cameras: Query<(&mut Transform, &FollowCamera)>,
) {
    for (mut cam_tf, follow) in &mut cameras {
        let Some(Ok(target)) = follow.target.map(|target| targets.get(target)) else {
            continue;
        };
        let goal = target.translation.truncate();
        let current = cam_tf.translation.truncate();
        let t = 1.0 - (-follow.smoothing * time.delta_secs()).exp();
        cam_tf.translation = current.lerp(goal, t).extend(follow.height);
        cam_tf.rotation = Quat::IDENTITY;
    }
}
