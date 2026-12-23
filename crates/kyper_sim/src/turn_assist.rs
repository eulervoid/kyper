//! Turn assist (`docs/PLAN.md` §3.1): a hull that turns towards the thrust by itself doesn't
//! turn into an obstacle ([`crate::obstacle`]). It keeps its heading, pushed on by its
//! engines, until the whole turn is free. A turn under way goes on as long as the hull could
//! still stop before an obstacle; stopped, it waits until all the rest is free. So it doesn't
//! flicker between turning and waiting.
//!
//! Every tick `fly_ships` asks [`check_turn`], which plays the turn ahead along the ship's own
//! motion and looks whether the hull hits something it wouldn't hit without turning. Its only
//! state is the last answer ([`HullTurn`]).

use avian2d::collision::collider::contact_query::contact;
use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::ai::AiPilot;
use crate::guards::GuardShip;
use crate::obstacle::{Obstacle, Obstacles};
use crate::ship::Ship;

/// Whether a hull that turns towards the thrust by itself waits while an obstacle is in its
/// way. The authority sets it, for players' ships by [`TurnAssistConfig::player_ships`], so a
/// client predicts every ship as the server flies it.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[reflect(Component)]
pub enum TurnAssist {
    #[default]
    Off,
    On,
}

impl TurnAssist {
    /// `on` or `off`.
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "on" => Some(TurnAssist::On),
            "off" => Some(TurnAssist::Off),
            _ => None,
        }
    }
}

/// Whether the turn assist held the hull's turn back in the last tick. The next tick's answer
/// depends on it, so it is predicted.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[reflect(Component)]
pub enum HullTurn {
    #[default]
    Free,
    /// An obstacle is in the way: the hull keeps its heading for now.
    Blocked,
}

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct TurnAssistConfig {
    /// The switch for all players' ships. AI pilots and Guards fly without: they have their
    /// own steering.
    pub player_ships: TurnAssist,
    /// How far (m) from every obstacle the hull must stay during a turn for it to start.
    pub clearance_to_start: f32,
    /// The same for a turn under way, as far as the hull turns until it could stop.
    pub clearance_to_continue: f32,
}

impl Default for TurnAssistConfig {
    fn default() -> Self {
        Self {
            player_ships: TurnAssist::On,
            clearance_to_start: 0.2,
            clearance_to_continue: 0.1,
        }
    }
}

impl TurnAssistConfig {
    /// The defaults, but for the switch if `KYPER_TURN_ASSIST=on|off` is set.
    pub fn from_env() -> Self {
        let mut config = Self::default();
        if let Ok(value) = std::env::var("KYPER_TURN_ASSIST") {
            match TurnAssist::parse(&value) {
                Some(assist) => config.player_ships = assist,
                None => warn!("KYPER_TURN_ASSIST: neither on nor off: {value:?}"),
            }
        }
        config
    }
}

/// Follows the switch, also during a match.
pub(crate) fn switch_turn_assist(
    config: Res<TurnAssistConfig>,
    mut ships: Query<(&mut TurnAssist, Has<AiPilot>, Has<GuardShip>), With<Ship>>,
) {
    for (mut assist, is_ai, is_guard) in &mut ships {
        assist.set_if_neq(if is_ai || is_guard {
            TurnAssist::Off
        } else {
            config.player_ships
        });
    }
}

/// Turns a hull: its spin follows a target turn rate, as fast as the ship's turning torque
/// allows for its inertia (with what it carries), so a long ship turns slowly.
#[derive(Debug, Clone, Copy)]
pub(crate) struct TurnController {
    /// See [`crate::ship::ShipConfig::turn_gain`].
    pub turn_gain: f32,
    pub heading_gain: f32,
    /// The most it changes the spin (rad/s²).
    pub max_acceleration: f32,
    /// rad/s.
    pub max_rate: f32,
}

impl TurnController {
    /// The turn rate (rad/s) towards a heading `angle` (rad) away: no faster than it can
    /// still stop there.
    pub fn rate_towards(&self, angle: f32) -> f32 {
        let stopping_rate = (2.0 * self.max_acceleration * angle.abs()).sqrt();
        (self.heading_gain * angle).clamp(-stopping_rate, stopping_rate)
    }

    /// What the gyros and jets add (rad/s²) to reach `target_rate` from `spin`. Off-centre
    /// thrust turns the ship too (`thrust_acceleration`): they make up the difference, as
    /// far as they can.
    pub fn acceleration(&self, target_rate: f32, spin: f32, thrust_acceleration: f32) -> f32 {
        let target_rate = target_rate.clamp(-self.max_rate, self.max_rate);
        (self.turn_gain * (target_rate - spin) - thrust_acceleration)
            .clamp(-self.max_acceleration, self.max_acceleration)
    }
}

/// What the engines do to a ship, by its heading.
pub(crate) struct EnginePush {
    /// m/s².
    pub acceleration: Vec2,
    /// rad/s², from thrust off the centre of mass.
    pub spin_acceleration: f32,
}

/// A ship whose hull is to turn towards `direction`.
pub(crate) struct TurningShip<'a> {
    pub collider: &'a Collider,
    pub position: Vec2,
    pub rotation: Rot2,
    pub velocity: Vec2,
    /// rad/s.
    pub spin: f32,
    /// Ship-local: what it turns about.
    pub center_of_mass: Vec2,
    /// How far (m) the hull reaches from its position.
    pub hull_reach: f32,
    pub controller: TurnController,
    pub direction: Dir2,
    /// As of the last tick.
    pub hull_turn: HullTurn,
    /// How far (m) before an obstacle the ship stops if it flies at one: the collision
    /// assist's gap.
    pub stopping_gap: f32,
}

/// A moment of the turn played ahead.
struct Moment {
    /// Seconds from now.
    time: f32,
    center_of_mass: Vec2,
    velocity: Vec2,
    rotation: Rot2,
}

/// Whether `ship` can turn all the way to its direction, pushed by `engines` meanwhile.
/// `ignored` is not in its way.
pub(crate) fn check_turn(
    config: &TurnAssistConfig,
    obstacles: &Obstacles,
    ship: &TurningShip,
    engines: impl Fn(Rot2) -> EnginePush,
    ignored: Option<Entity>,
    dt: f32,
) -> HullTurn {
    /// Spin (rad/s) towards the direction that counts as a turn under way.
    const TURNING_SPIN: f32 = 0.1;
    let angle_left = (ship.rotation * Vec2::Y).angle_to(*ship.direction);
    let is_under_way =
        ship.hull_turn == HullTurn::Free && ship.spin * angle_left.signum() > TURNING_SPIN;
    let (clearance, look_ahead) = if is_under_way {
        /// How much longer (s) it looks ahead than the hull takes to stop.
        const RESERVE: f32 = 0.05;
        let time_to_stop = ship.spin.abs() / ship.controller.max_acceleration.max(1e-6);
        (config.clearance_to_continue, time_to_stop + RESERVE)
    } else {
        /// Longer (s) than a heavy ship takes to turn round.
        const WHOLE_TURN: f32 = 3.0;
        (config.clearance_to_start, WHOLE_TURN)
    };
    let turn = ship.play_turn(engines, look_ahead, dt);
    let Some(last) = turn.last() else {
        return HullTurn::Free;
    };
    /// How far (m) from the ship's way it looks for obstacles that drift into it.
    const OBSTACLE_TRAVEL: f32 = 8.0;
    let reach = ship.hull_reach + ship.center_of_mass.length() + config.clearance_to_start;
    let way = turn
        .iter()
        .map(|moment| ColliderAabb::new(moment.center_of_mass, Vec2::splat(reach)))
        .fold(
            ColliderAabb::new(ship.position, Vec2::splat(reach)),
            ColliderAabb::merged,
        );
    let near: Vec<_> = obstacles
        .within(way.grow(Vec2::splat(OBSTACLE_TRAVEL)), ignored)
        .into_iter()
        .filter(|obstacle| obstacle.aabb_during(last.time).intersects(&way))
        .map(|obstacle| NearObstacle::new(ship, obstacle, clearance))
        .collect();
    if near.is_empty() {
        return HullTurn::Free;
    }

    // Flying into an obstacle isn't the turn's fault, and the ship stops or bumps there
    // anyway. So its way is that of a hull that doesn't turn, pushed off what it runs into,
    // where it loses its speed towards it.
    let mut pushed_off = Vec2::ZERO;
    let mut lost_velocity = Vec2::ZERO;
    let mut last_time = 0.0;
    for moment in &turn {
        pushed_off -= lost_velocity * (moment.time - last_time);
        last_time = moment.time;
        for obstacle in &near {
            let position = ship.position_at(moment, ship.rotation) + pushed_off;
            if let Some((distance, normal)) =
                obstacle.contact(ship, position, ship.rotation, moment)
                && distance < obstacle.stopping_gap
            {
                pushed_off += normal * (obstacle.stopping_gap - distance);
                let surface_velocity = obstacle.obstacle.surface_velocity_near(position);
                let velocity = moment.velocity - lost_velocity - surface_velocity;
                lost_velocity += normal * velocity.dot(normal).min(0.0);
            }
        }
        let position = ship.position_at(moment, moment.rotation) + pushed_off;
        if near.iter().any(|obstacle| {
            obstacle
                .contact(ship, position, moment.rotation, moment)
                .is_some_and(|(distance, _)| distance < obstacle.clearance)
        }) {
            return HullTurn::Blocked;
        }
    }
    HullTurn::Free
}

impl TurningShip<'_> {
    /// The turn as if nothing were in its way, in steps small enough to look for obstacles
    /// at each, for at most `look_ahead` seconds. Empty if the hull points there already.
    fn play_turn(
        &self,
        engines: impl Fn(Rot2) -> EnginePush,
        look_ahead: f32,
        dt: f32,
    ) -> Vec<Moment> {
        /// The turn is done this close (rad) to the direction.
        const DONE: f32 = 0.01;
        /// The most the hull turns (rad) and moves (m) from one moment to the next.
        const ANGLE_STEP: f32 = 0.12;
        const WAY_STEP: f32 = 1.0;

        let mut moments = Vec::new();
        let mut time = 0.0;
        let mut angle_left = (self.rotation * Vec2::Y).angle_to(*self.direction);
        let start_angle = angle_left;
        let mut center_of_mass = self.position + self.rotation * self.center_of_mass;
        let mut velocity = self.velocity;
        let mut spin = self.spin;
        let mut last_angle = angle_left;
        let mut last_center = center_of_mass;
        while angle_left.abs() > DONE && time < look_ahead {
            let rotation = self.rotation * Rot2::radians(start_angle - angle_left);
            let push = engines(rotation);
            let target_rate = self.controller.rate_towards(angle_left);
            let turning = self
                .controller
                .acceleration(target_rate, spin, push.spin_acceleration);
            spin += (push.spin_acceleration + turning) * dt;
            angle_left -= spin * dt;
            velocity += push.acceleration * dt;
            center_of_mass += velocity * dt;
            time += dt;
            if (angle_left - last_angle).abs() >= ANGLE_STEP
                || center_of_mass.distance_squared(last_center) >= WAY_STEP * WAY_STEP
                || angle_left.abs() <= DONE
                || time >= look_ahead
            {
                moments.push(Moment {
                    time,
                    center_of_mass,
                    velocity,
                    rotation: self.rotation * Rot2::radians(start_angle - angle_left),
                });
                last_angle = angle_left;
                last_center = center_of_mass;
            }
        }
        moments
    }

    /// Where the ship is at `moment` if it has turned to `rotation` by then.
    fn position_at(&self, moment: &Moment, rotation: Rot2) -> Vec2 {
        moment.center_of_mass - rotation * self.center_of_mass
    }
}

struct NearObstacle<'a> {
    obstacle: Obstacle<'a>,
    /// How far (m) before it the ship stops if it flies at it.
    stopping_gap: f32,
    /// How far (m) from it the hull must stay as it turns.
    clearance: f32,
}

impl<'a> NearObstacle<'a> {
    fn new(ship: &TurningShip, obstacle: Obstacle<'a>, clearance: f32) -> Self {
        /// How much closer (m) than now counts as no closer.
        const TOLERANCE: f32 = 0.02;
        // A ship that is closer already, or touches it, may still turn away from it.
        let distance = distance_to(
            ship,
            ship.position,
            ship.rotation,
            &obstacle,
            obstacle.position,
            obstacle.rotation,
            ship.stopping_gap.max(clearance + TOLERANCE),
        )
        .map_or(f32::INFINITY, |(distance, _)| distance);
        Self {
            stopping_gap: ship.stopping_gap.min(distance),
            clearance: clearance.min(distance - TOLERANCE),
            obstacle,
        }
    }

    /// How far (m) the hull at `position` and `rotation` is from the obstacle at `moment`,
    /// negative inside it, and the way straight off it; `None` if that is out of reach.
    fn contact(
        &self,
        ship: &TurningShip,
        position: Vec2,
        rotation: Rot2,
        moment: &Moment,
    ) -> Option<(f32, Vec2)> {
        let (obstacle_position, obstacle_rotation) = self.obstacle.pose_in(moment.time);
        distance_to(
            ship,
            position,
            rotation,
            &self.obstacle,
            obstacle_position,
            obstacle_rotation,
            self.stopping_gap.max(self.clearance).max(0.0),
        )
    }
}

/// How far (m) apart the two are, negative if they overlap, and the direction from the
/// obstacle to the ship; `None` beyond `most`.
fn distance_to(
    ship: &TurningShip,
    position: Vec2,
    rotation: Rot2,
    obstacle: &Obstacle,
    obstacle_position: Vec2,
    obstacle_rotation: Rotation,
    most: f32,
) -> Option<(f32, Vec2)> {
    let contact = contact(
        ship.collider,
        position,
        rotation,
        obstacle.collider,
        obstacle_position,
        obstacle_rotation,
        most,
    )
    .ok()
    .flatten()?;
    Some((
        -contact.penetration,
        obstacle_rotation * contact.local_normal2,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_switch_reads_on_and_off() {
        assert_eq!(TurnAssist::parse("on"), Some(TurnAssist::On));
        assert_eq!(TurnAssist::parse("off"), Some(TurnAssist::Off));
        assert_eq!(TurnAssist::parse("1"), None);
    }
}
