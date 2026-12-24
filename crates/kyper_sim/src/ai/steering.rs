//! Steering shared by the AI pilots and the Guards: fly a wanted course, round whatever is
//! in the way, clear of mines and out of the sentries' reach.
//!
//! A pilot says where it wants to go ([`FlightCourse`]). [`Airspace::steer`] plays that
//! course forward for a moment, against the rocks as they move, as wide as the hull and as
//! sluggishly as the ship accelerates. If it is clear, the pilot flies it. If not, it does the
//! same with courses to either side, and flies the clear one that turns the least.

use std::f32::consts::{PI, TAU};

use avian2d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use super::AiConfig;
use super::sentries::KnownSentry;
use crate::SimTick;
use crate::asteroid::AsteroidShape;
use crate::geometry::convex_distance;
use crate::guards::GuardScout;
use crate::light::{Sight, blocked_by_cross_section};
use crate::machine::Machine;
use crate::mine::{Mine, MineConfig};
use crate::obstacle::IsObstacle;
use crate::scavenger::Nest;
use crate::sentry::SentryConfig;
use crate::slice::CrossSection;

/// The velocity a pilot wants, and for how long.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FlightCourse {
    /// m/s, world space.
    pub velocity: Vec2,
    /// When it gets where it is going (s) and stops, so what lies behind that isn't in the
    /// way.
    pub arrives_in: f32,
}

impl FlightCourse {
    pub const STOP: FlightCourse = FlightCourse {
        velocity: Vec2::ZERO,
        arrives_in: f32::INFINITY,
    };

    /// To `target` at `speed`, slowing down within `arrival_radius`.
    pub fn towards(here: Vec2, target: Vec2, speed: f32, arrival_radius: f32) -> Self {
        let offset = target - here;
        let distance = offset.length();
        let speed = if arrival_radius > 0.0 {
            speed * (distance / arrival_radius).min(1.0)
        } else {
            speed
        };
        Self {
            velocity: offset.normalize_or_zero() * speed,
            arrives_in: if speed > 1e-3 {
                distance / speed
            } else {
                f32::INFINITY
            },
        }
    }

    /// The same course relative to something that moves at `velocity`.
    pub fn moving_with(self, velocity: Vec2) -> Self {
        Self {
            velocity: self.velocity + velocity,
            ..self
        }
    }
}

/// What steers: a ship or a scout, and what it knows.
pub(crate) struct Craft<'a> {
    pub here: Vec2,
    pub velocity: Vec2,
    /// At full thrust (m/s²).
    pub acceleration: f32,
    /// How far its hull reaches from its centre (m).
    pub radius: f32,
    pub sight: &'a Sight,
    /// The sentries it keeps out of the reach of.
    pub sentries: &'a [KnownSentry],
}

/// Something in the way: it moves on at `velocity`, and the craft's centre keeps `keep_out`
/// from its surface.
struct Obstacle<'a> {
    position: Vec2,
    velocity: Vec2,
    shape: ObstacleShape<'a>,
}

enum ObstacleShape<'a> {
    Body {
        collider: &'a Collider,
        rotation: Rotation,
        /// Round `position`, to skip the exact distance while far away.
        bounding_radius: f32,
    },
    /// A rock the craft neither is in a bay of nor wants into one: its outline (local),
    /// bays filled, so that it flies round the rock rather than into a dead end.
    Rock {
        outline: &'a [Vec2],
        rotation: Rotation,
        bounding_radius: f32,
    },
    /// A mine, to be passed at this distance (m).
    Mine { keep_out: f32 },
}

impl Obstacle<'_> {
    /// How much room (m) a craft's hull of `radius` at `point` has to it `secs` from now,
    /// or a lower bound if that is more than `enough`.
    fn room(&self, point: Vec2, secs: f32, radius: f32, enough: f32) -> f32 {
        let position = self.position + self.velocity * secs;
        let distance = position.distance(point);
        match &self.shape {
            ObstacleShape::Mine { keep_out } => distance - keep_out,
            ObstacleShape::Body {
                collider,
                rotation,
                bounding_radius,
            } => {
                let at_least = distance - bounding_radius - radius;
                if at_least > enough {
                    return at_least;
                }
                collider.distance_to_point(position, *rotation, point, true) - radius
            }
            ObstacleShape::Rock {
                outline,
                rotation,
                bounding_radius,
            } => {
                let at_least = distance - bounding_radius - radius;
                if at_least > enough {
                    return at_least;
                }
                convex_distance(outline, rotation.inverse() * (point - position)) - radius
            }
        }
    }
}

/// How far ahead (s) a craft plays its courses, in how many steps.
const LOOK_AHEAD_SECS: f32 = 1.8;
const LOOK_AHEAD_STEPS: usize = 12;
/// The courses it tries: this many directions all round, and stopping.
const DIRECTIONS: usize = 18;
/// Thrust per m/s of velocity error: gentle on its own course, brisk out of harm's way.
const COURSE_GAIN: f32 = 0.25;
const EVASION_GAIN: f32 = 0.6;
/// The least speed (m/s) at which it gets out of the way of something.
const EVASION_SPEED: f32 = 5.0;

/// What steering looks at.
#[derive(SystemParam)]
pub(crate) struct Airspace<'w, 's> {
    tick: Res<'w, SimTick>,
    config: Res<'w, AiConfig>,
    mine_config: Res<'w, MineConfig>,
    sentry_config: Res<'w, SentryConfig>,
    spatial: SpatialQuery<'w, 's>,
    sections: Query<'w, 's, (), With<CrossSection>>,
    /// In plain view wherever they are, and nests and machines, which have to be seen.
    bodies: Query<
        'w,
        's,
        (
            &'static Position,
            &'static Rotation,
            &'static Collider,
            &'static ColliderAabb,
            Option<&'static LinearVelocity>,
            Option<&'static AsteroidShape>,
            Has<Nest>,
            Has<Machine>,
        ),
        (Or<(IsObstacle, With<Machine>)>, Without<GuardScout>),
    >,
    mines: Query<'w, 's, &'static Position, (With<Mine>, Without<GuardScout>)>,
}

/// How a course turns out over the look-ahead.
#[derive(Default)]
struct Outlook {
    /// The first thing it runs into: when (s), and how fast it closes in on it (m/s).
    collision: Option<(f32, f32)>,
    /// Share of the look-ahead spent in a sentry's reach (0..1).
    exposed: f32,
}

impl Outlook {
    fn is_clear(&self) -> bool {
        self.collision.is_none() && self.exposed == 0.0
    }

    /// Running into something is worse than any detour, the sooner and the faster the
    /// worse; a sentry's reach is worth a wide one.
    fn cost(&self) -> f32 {
        let collision = self.collision.map_or(0.0, |(secs, speed)| {
            3.0 + 3.0 * (1.0 - secs / LOOK_AHEAD_SECS) + speed * 0.1
        });
        collision + self.exposed * 2.0
    }
}

impl Airspace<'_, '_> {
    /// The thrust (world space, length `<= 1`) that flies `craft` along `course`, or along
    /// the clear course nearest to it.
    pub fn steer(&self, craft: &Craft, course: FlightCourse) -> Vec2 {
        let keep_out = self.mine_config.trigger_radius + self.config.mine_margin;
        let mines: Vec<Vec2> = craft
            .sight
            .visible
            .iter()
            .filter_map(|&entity| self.mines.get(entity).ok())
            .map(|position| position.0)
            .collect();
        // Within a mine's keep-out it may go off any moment: get away, whatever it wanted.
        let course = match mines
            .iter()
            .copied()
            .find(|mine| mine.distance(craft.here) < keep_out)
        {
            Some(mine) => FlightCourse {
                velocity: (craft.here - mine).normalize_or(Vec2::X) * self.config.cruise_speed,
                arrives_in: f32::INFINITY,
            },
            None => course,
        };

        let speed = course.velocity.length();
        let reach = speed.max(craft.velocity.length()).max(EVASION_SPEED) * LOOK_AHEAD_SECS
            + craft.radius
            + self.config.rock_margin;
        let mut obstacles = self.bodies_within(craft, course, reach);
        obstacles.extend(
            mines
                .iter()
                .filter(|mine| mine.distance(craft.here) < reach + keep_out)
                .map(|&position| Obstacle {
                    position,
                    velocity: Vec2::ZERO,
                    shape: ObstacleShape::Mine { keep_out },
                }),
        );
        let sentries: Vec<&KnownSentry> = craft
            .sentries
            .iter()
            .filter(|sentry| {
                sentry.position(*self.tick).distance(craft.here) < self.sentry_config.range + reach
            })
            .collect();

        let outlook = self.outlook(craft, course, &obstacles, &sentries);
        if outlook.is_clear() {
            return thrust_towards(craft, course.velocity, COURSE_GAIN);
        }

        let wanted = Dir2::new(course.velocity)
            .or(Dir2::new(craft.velocity))
            .unwrap_or(Dir2::X);
        let evasion_speed = speed.max(EVASION_SPEED);
        // Its own course costs only what it runs into; every other, how far it turns away
        // too. Turning towards where it is going already breaks ties, so it doesn't waver.
        let turn_cost = |direction: Vec2| {
            let turn = wanted.angle_to(direction).abs() / PI;
            let swerve = Dir2::new(craft.velocity)
                .map_or(0.0, |heading| heading.angle_to(direction).abs() / PI);
            0.05 + turn + 0.2 * swerve
        };
        let mut best = (course.velocity, outlook.cost());
        let mut consider = |velocity: Vec2, own_cost: f32| {
            if own_cost >= best.1 {
                return;
            }
            let evasion = FlightCourse {
                velocity,
                arrives_in: f32::INFINITY,
            };
            let cost = own_cost + self.outlook(craft, evasion, &obstacles, &sentries).cost();
            if cost < best.1 {
                best = (velocity, cost);
            }
        };
        // Nearest to the wanted course first, so the cheap ones rule the others out.
        for step in 1..=DIRECTIONS / 2 {
            let turn = step as f32 * TAU / DIRECTIONS as f32;
            for side in [turn, -turn] {
                let direction = Rot2::radians(side) * *wanted;
                consider(direction * evasion_speed, turn_cost(direction));
            }
        }
        consider(Vec2::ZERO, 0.6);
        thrust_towards(craft, best.0, EVASION_GAIN)
    }

    fn bodies_within(&self, craft: &Craft, course: FlightCourse, reach: f32) -> Vec<Obstacle<'_>> {
        let destination = course
            .arrives_in
            .is_finite()
            .then(|| craft.here + course.velocity * course.arrives_in);
        let area = ColliderAabb::new(craft.here, Vec2::splat(reach));
        self.spatial
            .aabb_intersections_with_aabb(area)
            .into_iter()
            .filter_map(|entity| {
                let (position, rotation, collider, aabb, velocity, rock, is_nest, is_machine) =
                    self.bodies.get(entity).ok()?;
                if (is_nest || is_machine) && !craft.sight.visible.contains(&entity) {
                    return None;
                }
                // The box may lie off the body's origin, so to its farthest corner.
                let bounding_radius = (aabb.max - position.0)
                    .abs()
                    .max((aabb.min - position.0).abs())
                    .length();
                // With its hull clear of the outline it can't be in a bay.
                let is_clear_of = |outline: &[Vec2], point: Vec2| {
                    convex_distance(outline, rotation.inverse() * (point - position.0))
                        > craft.radius
                };
                let shape = match rock {
                    Some(rock)
                        if is_clear_of(&rock.vertices, craft.here)
                            && destination.is_none_or(|to| is_clear_of(&rock.vertices, to)) =>
                    {
                        ObstacleShape::Rock {
                            outline: &rock.vertices,
                            rotation: *rotation,
                            bounding_radius,
                        }
                    }
                    Some(_) | None => ObstacleShape::Body {
                        collider,
                        rotation: *rotation,
                        bounding_radius,
                    },
                };
                Some(Obstacle {
                    position: position.0,
                    velocity: velocity.map_or(Vec2::ZERO, |velocity| velocity.0),
                    shape,
                })
            })
            .collect()
    }

    /// Plays `course` forward: the craft turns its velocity to it as fast as it can.
    fn outlook(
        &self,
        craft: &Craft,
        course: FlightCourse,
        obstacles: &[Obstacle],
        sentries: &[&KnownSentry],
    ) -> Outlook {
        let step_secs = LOOK_AHEAD_SECS / LOOK_AHEAD_STEPS as f32;
        let margin = self.config.rock_margin;
        // The room it has now: less than the margin is fine as long as it doesn't shrink.
        let rooms: Vec<f32> = obstacles
            .iter()
            .map(|obstacle| obstacle.room(craft.here, 0.0, craft.radius, margin))
            .collect();
        let mut outlook = Outlook::default();
        let (mut point, mut velocity) = (craft.here, craft.velocity);
        for step in 1..=LOOK_AHEAD_STEPS {
            let secs = step as f32 * step_secs;
            let wanted = if secs <= course.arrives_in {
                course.velocity
            } else {
                Vec2::ZERO
            };
            velocity += (wanted - velocity).clamp_length_max(craft.acceleration * step_secs);
            point += velocity * step_secs;
            if outlook.collision.is_none() {
                for (obstacle, room_now) in obstacles.iter().zip(&rooms) {
                    let closing = (velocity - obstacle.velocity).length();
                    // Slowly it may nudge up to things, to pick something off a rock.
                    let needed = margin * (closing / self.config.cruise_speed).min(1.0);
                    let needed = needed.min(room_now - 0.05);
                    if obstacle.room(point, secs, craft.radius, needed) < needed {
                        outlook.collision = Some((secs, closing));
                        break;
                    }
                }
            }
            // Every third step: a sentry's reach is wide, and looking for cover costs a ray.
            if step % 3 == 0
                && sentries
                    .iter()
                    .any(|sentry| self.is_exposed_to(sentry, point, secs))
            {
                outlook.exposed += 3.0 / LOOK_AHEAD_STEPS as f32;
            }
        }
        outlook
    }

    /// Whether `sentry` can shoot at `point` `secs` from now: in its reach, no rock between.
    fn is_exposed_to(&self, sentry: &KnownSentry, point: Vec2, secs: f32) -> bool {
        let filter = SpatialQueryFilter::from_excluded_entities([sentry.entity]);
        sentry.reaches(&self.sentry_config, *self.tick, point, secs)
            && !blocked_by_cross_section(
                &self.spatial,
                &self.sections,
                sentry.position(*self.tick),
                point,
                &filter,
            )
    }
}

fn thrust_towards(craft: &Craft, velocity: Vec2, gain: f32) -> Vec2 {
    // Too little to matter would still turn the hull.
    const LEAST: f32 = 0.02;
    let thrust = ((velocity - craft.velocity) * gain).clamp_length_max(1.0);
    if thrust.length() < LEAST {
        Vec2::ZERO
    } else {
        thrust
    }
}
