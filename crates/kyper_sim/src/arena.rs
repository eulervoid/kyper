use avian2d::prelude::*;
use bevy::prelude::*;

use crate::SimSet;

/// Circular arena with a soft boundary: bodies past `radius` are pushed back.
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ArenaConfig {
    pub radius: f32,
    /// Restoring acceleration per metre of overshoot (m/s² per m).
    pub boundary_stiffness: f32,
}

impl Default for ArenaConfig {
    fn default() -> Self {
        Self {
            radius: 225.0,
            boundary_stiffness: 2.0,
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ArenaConfig>()
        .init_resource::<ArenaConfig>()
        .add_systems(
            FixedUpdate,
            soft_boundary
                .in_set(SimSet::Gameplay)
                .after(crate::transport::carry_callers),
        );
}

pub(crate) fn soft_boundary(arena: Res<ArenaConfig>, mut bodies: Query<(&RigidBody, Forces)>) {
    for (body, mut forces) in &mut bodies {
        if !body.is_dynamic() {
            continue;
        }
        let pos = forces.position();
        let overshoot = pos.length() - arena.radius;
        if overshoot > 0.0 {
            forces
                .apply_linear_acceleration(-pos.normalize() * overshoot * arena.boundary_stiffness);
        }
    }
}
