//! Collision assist (`docs/PLAN.md` §3.1): a slow ship brakes by itself before it hits an
//! obstacle ([`crate::obstacle`]).
//!
//! An assist for careful flying near rocks, not an autopilot: it only takes away motion
//! towards an obstacle, so it never steers, and it leaves fast approaches alone. Every tick
//! `fly_ships` asks [`assisted_acceleration`] what its engines should do in place of what the
//! pilot asks for. It keeps no state: the ship may close in on an obstacle no faster than it
//! can still stop from, which holds against thrust and lets it slide along and fly away.

use avian2d::collision::collider::contact_query::time_of_impact;
use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::ai::AiPilot;
use crate::guards::GuardShip;
use crate::obstacle::{Obstacle, Obstacles};
use crate::ship::Ship;

/// Whether a ship brakes by itself before it hits an obstacle. The authority sets it, for
/// players' ships by [`CollisionAssistConfig::player_ships`], so a client predicts every ship
/// as the server flies it.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[reflect(Component)]
pub enum CollisionAssist {
    #[default]
    Off,
    On,
}

impl CollisionAssist {
    /// `on` or `off`.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "on" => Some(CollisionAssist::On),
            "off" => Some(CollisionAssist::Off),
            _ => None,
        }
    }
}

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct CollisionAssistConfig {
    /// The switch for all players' ships. AI pilots and Guards fly without: they have their
    /// own steering.
    pub player_ships: CollisionAssist,
    /// Above this speed (m/s) against an obstacle, the assist does nothing about it. Up to
    /// `ImpactConfig::threshold`, bumps are harmless anyway.
    pub top_speed: f32,
    /// How far (m) before an obstacle the ship stops.
    pub gap: f32,
    /// Share of the brake it plans to stop with (up to 1): the lower, the earlier and the
    /// softer it brakes. The rest is in reserve.
    pub planned_braking: f32,
}

impl Default for CollisionAssistConfig {
    fn default() -> Self {
        Self {
            player_ships: CollisionAssist::On,
            top_speed: 10.0,
            gap: 0.5,
            planned_braking: 0.7,
        }
    }
}

impl CollisionAssistConfig {
    /// The defaults, but for the switch if `KYPER_COLLISION_ASSIST=on|off` is set.
    pub fn from_env() -> Self {
        let mut config = Self::default();
        if let Ok(value) = std::env::var("KYPER_COLLISION_ASSIST") {
            match CollisionAssist::parse(&value) {
                Some(assist) => config.player_ships = assist,
                None => warn!("KYPER_COLLISION_ASSIST: neither on nor off: {value:?}"),
            }
        }
        config
    }
}

/// Follows the switch, also during a match.
pub(crate) fn switch_collision_assist(
    config: Res<CollisionAssistConfig>,
    mut ships: Query<(&mut CollisionAssist, Has<AiPilot>, Has<GuardShip>), With<Ship>>,
) {
    for (mut assist, is_ai, is_guard) in &mut ships {
        assist.set_if_neq(if is_ai || is_guard {
            CollisionAssist::Off
        } else {
            config.player_ships
        });
    }
}

/// A ship about to fly on.
pub(crate) struct AssistedShip<'a> {
    pub collider: &'a Collider,
    pub position: Vec2,
    pub rotation: Rot2,
    pub velocity: Vec2,
    /// What it accelerates with if left alone (m/s²): thrust and brake as the pilot asks.
    pub acceleration: Vec2,
    /// The most it brakes with (m/s²).
    pub full_brake: f32,
}

/// The acceleration that keeps `ship` from running into an obstacle in the next `dt`
/// seconds, or `None` if what the pilot asks for is fine. `ignored` is not in its way.
pub(crate) fn assisted_acceleration(
    config: &CollisionAssistConfig,
    obstacles: &Obstacles,
    ship: &AssistedShip,
    ignored: Option<Entity>,
    dt: f32,
) -> Option<Vec2> {
    /// Obstacles it brakes for at once: enough for a corner, with a second look at each side.
    const MOST_CORRECTIONS: usize = 4;
    let reach = config.reach(ship, dt);
    let hull = ship.collider.aabb(ship.position, ship.rotation, reach);
    let near = obstacles.within(hull, ignored);

    let mut acceleration = ship.acceleration;
    let mut corrected = false;
    for _ in 0..MOST_CORRECTIONS {
        // The obstacle that needs the hardest braking first: that may do for the others.
        let Some(correction) = near
            .iter()
            .filter_map(|obstacle| config.correction(ship, acceleration, obstacle, dt))
            .max_by(|a, b| a.length_squared().total_cmp(&b.length_squared()))
        else {
            break;
        };
        acceleration += correction;
        corrected = true;
    }
    // Braking and thrusting sideways at once takes no more than the engines have.
    let limit = ship.full_brake.max(ship.acceleration.length());
    corrected.then(|| acceleration.clamp_length_max(limit))
}

impl CollisionAssistConfig {
    /// How far (m) from the hull an obstacle can matter: the way it needs to stop from the
    /// top speed, the gap, and what it covers until it looks again.
    fn reach(&self, ship: &AssistedShip, dt: f32) -> f32 {
        let planned_brake = (self.planned_braking * ship.full_brake).max(1e-3);
        self.top_speed * self.top_speed / (2.0 * planned_brake)
            + self.gap
            + 2.0 * self.top_speed * dt
    }

    /// What to add to `acceleration` (m/s²) so that the ship can still stop before
    /// `obstacle`, straight away from its surface; `None` if it can, or shouldn't.
    fn correction(
        &self,
        ship: &AssistedShip,
        acceleration: Vec2,
        obstacle: &Obstacle,
        dt: f32,
    ) -> Option<Vec2> {
        let surface_velocity = obstacle.surface_velocity_near(ship.position);
        let velocity = ship.velocity - surface_velocity;
        if velocity.length() > self.top_speed {
            return None;
        }
        // Where the pilot takes it, seen from the obstacle.
        let next_velocity = velocity + acceleration * dt;
        let course = Dir2::new(next_velocity).ok()?;
        /// How far (m) along its course it looks for a close obstacle: well beyond where it
        /// brakes, or it would creep up to a face it slides along.
        const COURSE_LENGTH: f32 = 20.0;
        let impact = time_of_impact(
            ship.collider,
            ship.position,
            ship.rotation,
            *course,
            obstacle.collider,
            obstacle.position,
            obstacle.rotation,
            Vec2::ZERO,
            COURSE_LENGTH,
        )
        .ok()
        .flatten()?;
        // Out of the obstacle.
        let normal = obstacle.rotation * impact.normal2;
        let closing_speed = -next_velocity.dot(normal);
        if closing_speed <= 0.0 {
            return None;
        }
        // At a speed of one, the time to the impact is the way there.
        let distance = -course.dot(normal) * impact.time_of_impact;
        // Too late to stop: a fast approach that slowed down only now, or already touching.
        let current_closing_speed = (-velocity.dot(normal)).max(0.0);
        let stopping_distance =
            current_closing_speed * current_closing_speed / (2.0 * ship.full_brake.max(1e-3));
        if stopping_distance >= distance {
            return None;
        }
        // The speed it can still stop from at the planned braking once this tick is flown.
        let step = self.planned_braking * ship.full_brake * dt;
        let room = (distance - self.gap).max(0.0);
        let allowed_speed =
            (step * step + 2.0 * self.planned_braking * ship.full_brake * room).sqrt() - step;
        // Throttles what pushes it there, and brakes with what the brake has.
        let most = ship.full_brake - acceleration.dot(normal);
        let correction = ((closing_speed - allowed_speed) / dt).min(most);
        /// Less (m/s²) isn't worth another look.
        const LEAST: f32 = 1e-2;
        (correction > LEAST).then(|| normal * correction)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_on_and_off() {
        assert_eq!(CollisionAssist::parse("on"), Some(CollisionAssist::On));
        assert_eq!(CollisionAssist::parse("off"), Some(CollisionAssist::Off));
        assert_eq!(CollisionAssist::parse("1"), None);
    }
}
