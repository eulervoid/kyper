//! The solid things ships fly around, and which of them are close: rocks, derelicts, the
//! megastructure and nests. Not ships and transports, nor loose things (pickups, canisters,
//! mines, ...).

use avian2d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::asteroid::Asteroid;
use crate::megastructure::MegastructureSegment;
use crate::salvage::Derelict;
use crate::scavenger::Nest;

/// Query filter for obstacles.
pub(crate) type IsObstacle = Or<(
    With<Asteroid>,
    With<MegastructureSegment>,
    With<Derelict>,
    With<Nest>,
)>;

/// An obstacle as it is this tick.
pub(crate) struct Obstacle<'a> {
    pub collider: &'a Collider,
    pub position: Vec2,
    pub rotation: Rotation,
    velocity: Vec2,
    /// rad/s.
    spin: f32,
}

impl Obstacle<'_> {
    /// How fast the spot of its surface nearest to `point` moves, drift and spin together.
    pub fn surface_velocity_near(&self, point: Vec2) -> Vec2 {
        let (surface, _) = self
            .collider
            .project_point(self.position, self.rotation, point, false);
        self.velocity + self.spin * (surface - self.position).perp()
    }

    /// Where it is in `seconds`, as it drifts and spins now.
    pub fn pose_in(&self, seconds: f32) -> (Vec2, Rotation) {
        (
            self.position + self.velocity * seconds,
            self.rotation * Rotation::radians(self.spin * seconds),
        )
    }

    /// A box round where it is now and in `seconds`, and all between as it drifts.
    pub fn aabb_during(&self, seconds: f32) -> ColliderAabb {
        let (position, rotation) = self.pose_in(seconds);
        self.collider
            .swept_aabb(self.position, self.rotation, position, rotation, 0.0)
    }
}

/// Finds the obstacles near a place.
#[derive(SystemParam)]
pub(crate) struct Obstacles<'w, 's> {
    spatial: SpatialQuery<'w, 's>,
    bodies: Query<
        'w,
        's,
        (
            &'static Position,
            &'static Rotation,
            &'static Collider,
            Option<&'static LinearVelocity>,
            Option<&'static AngularVelocity>,
        ),
        // Ships are written while this is read.
        (IsObstacle, Without<crate::ship::Ship>),
    >,
}

impl Obstacles<'_, '_> {
    /// The obstacles whose bounding boxes touch `area`, but for `ignored`.
    pub fn within(&self, area: ColliderAabb, ignored: Option<Entity>) -> Vec<Obstacle<'_>> {
        let mut obstacles = Vec::new();
        self.spatial
            .aabb_intersections_with_aabb_callback(area, |entity| {
                if Some(entity) != ignored
                    && let Ok((position, rotation, collider, velocity, spin)) =
                        self.bodies.get(entity)
                {
                    obstacles.push(Obstacle {
                        collider,
                        position: position.0,
                        rotation: *rotation,
                        velocity: velocity.map_or(Vec2::ZERO, |velocity| velocity.0),
                        spin: spin.map_or(0.0, |spin| spin.0),
                    });
                }
                true
            });
        obstacles
    }
}
