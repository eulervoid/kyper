//! Sentries: gun emplacements welded to crystal-rich rocks (PLAN §6.6).
//!
//! A sentry stands on a rock's surface, welded on like a canister ([`crate::weld`]). Its
//! searchlight sweeps back and forth across its field of fire. The searchlight is a real
//! [`LightSource`]: whatever it reaches is lit for every observer. The sentry sees ships by
//! the same rule as ships (PLAN §7.3). Once it sees one in range and in its field of fire,
//! it locks on: the searchlight follows the ship, and after a short delay it fires,
//! leading the target, with the ships' projectiles. When it loses sight of the ship, it
//! sweeps a narrow arc around where it expects the ship for a while, then resumes its
//! sweep. It does the same towards a noise in its field of fire whose source it can't see
//! (PLAN §7.5).
//!
//! It goes dead when it is shot down, when its rock breaks or when the weld snaps (the
//! beam pulls it off). Towing the rock moves it along, and it keeps firing, so players can
//! drag one into a rival's mining spot.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::asteroid::Asteroid;
use crate::concealment::Optics;
use crate::crystal::CrystalDeposit;
use crate::health::{Destroyed, Health};
use crate::light::{LightConfig, LightSource, Observable, Sight};
use crate::match_loop::MatchState;
use crate::mine::Prey;
use crate::noise::Noises;
use crate::rng::SimRng;
use crate::slice::CrossSection;
use crate::weapon::{CannonConfig, spawn_projectile};
use crate::weld::{Weld, WeldJoint, Welded};
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct SentryConfig {
    /// At most this many sentries, on the richest rocks.
    pub count: usize,
    pub half_size: Vec2,
    pub density: f32,
    pub max_health: f32,
    /// Force (N) on the weld that breaks the sentry free once it lasts `break_ticks`. A
    /// steady pull (the beam) does; the jolt of a hit doesn't.
    pub break_force: f32,
    pub break_ticks: u32,
    /// Reach (m) of the searchlight and the gun, and how far the sentry sees a ship in
    /// plain view (its `Optics`): it only
    /// locks onto ships within it.
    pub range: f32,
    /// Half opening angle (rad) of the searchlight cone.
    pub searchlight_half_angle: f32,
    /// Radius (m) of the glow around the sentry, which keeps the sentry itself lit.
    pub searchlight_pool_radius: f32,
    /// How far (rad) the sentry turns either side of straight up from its rock.
    pub field_of_fire: f32,
    /// Turn rate (rad/s) while sweeping.
    pub sweep_rate: f32,
    /// Turn rate (rad/s) while following a target.
    pub track_rate: f32,
    /// How long (ticks) it searches for a target it lost before it sweeps again.
    pub search_ticks: u32,
    /// How far (rad) it sweeps either side of where it expects a lost target.
    pub search_arc: f32,
    /// Delay between locking on and the first shot (64 ticks = 1 s).
    pub lock_ticks: u32,
    pub cooldown_ticks: u32,
    /// It fires once its aim is this close (rad) to the lead.
    pub aim_tolerance: f32,
    /// Distance from the sentry centre where projectiles spawn.
    pub muzzle_offset: f32,
}

impl Default for SentryConfig {
    fn default() -> Self {
        Self {
            count: 6,
            half_size: Vec2::new(0.6, 0.5),
            density: 1000.0,
            max_health: 30.0,
            break_force: 30_000.0,
            break_ticks: 8,
            range: 32.0,
            searchlight_half_angle: 0.18,
            searchlight_pool_radius: 1.5,
            field_of_fire: 1.2,
            sweep_rate: 0.6,
            track_rate: 2.5,
            search_ticks: 192,
            search_arc: 0.25,
            lock_ticks: 48,
            cooldown_ticks: 32,
            aim_tolerance: 0.05,
            muzzle_offset: 1.0,
        }
    }
}

#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(Sight, Observable, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub enum Sentry {
    /// Welded on and working. `aim` is the angle (rad) of searchlight and gun from the
    /// sentry's `+Y` (away from its rock), within the field of fire.
    Active {
        mount: SentryMount,
        aim: f32,
        mode: SentryMode,
    },
    /// Shot down or knocked loose: an inert wreck.
    Dead,
}

/// How a sentry is welded to its rock.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SentryMount {
    pub weld: Weld,
    /// Ticks in a row the weld has been pulled harder than `SentryConfig::break_force`.
    pub strain_ticks: u32,
}

impl Welded for Sentry {
    fn weld(&self) -> Option<&Weld> {
        match self {
            Sentry::Active { mount, .. } => Some(&mount.weld),
            Sentry::Dead => None,
        }
    }
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SentryMode {
    /// No target: the searchlight sweeps towards one end of the field of fire.
    Sweeping { turning: Turning },
    /// Locked onto `target`; the next shot (the first one after the lock-on delay) at
    /// `next_shot_tick`.
    Tracking { target: Entity, next_shot_tick: u64 },
    /// Lost its target: the searchlight sweeps `search_arc` either side of `point`, where
    /// it expects the target, until `until_tick`.
    Searching {
        point: Vec2,
        until_tick: u64,
        turning: Turning,
    },
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Turning {
    CounterClockwise,
    Clockwise,
}

impl MapEntities for Sentry {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match self {
            Sentry::Active { mount, mode, .. } => {
                mount.weld.map_entities(mapper);
                match mode {
                    SentryMode::Tracking { target, .. } => *target = mapper.get_mapped(*target),
                    SentryMode::Sweeping { .. } | SentryMode::Searching { .. } => {}
                }
            }
            Sentry::Dead => {}
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<SentryConfig>()
        .register_type::<Sentry>()
        .init_resource::<SentryConfig>()
        .add_observer(set_optics)
        .add_systems(
            FixedUpdate,
            (
                choose_targets.run_if(is_authoritative),
                aim_and_fire,
                point_searchlights,
            )
                .chain()
                .in_set(SimSet::Hazards),
        )
        .add_systems(
            FixedUpdate,
            shoot_down_sentries
                .in_set(SimSet::Destruction)
                .run_if(is_authoritative),
        )
        .add_systems(FixedUpdate, release_sentries.in_set(SimSet::Gameplay));
}

fn set_optics(trigger: On<Add<Sentry>>, config: Res<SentryConfig>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(Optics {
        range: config.range,
    });
}

/// Physics of a sentry. Network clients add this to replicated sentries.
pub fn sentry_physics(config: &SentryConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::rectangle(config.half_size.x * 2.0, config.half_size.y * 2.0),
        ColliderDensity(config.density),
    )
}

/// Spawns a sentry welded onto `asteroid` (at `rock_position`, `rock_rotation`, with this
/// cross-section), where the surface faces `direction` (world space) from the rock's centre.
pub fn spawn_sentry(
    commands: &mut Commands,
    config: &SentryConfig,
    asteroid: Entity,
    rock_position: Vec2,
    rock_rotation: Rot2,
    rock: &CrossSection,
    direction: Vec2,
) -> Option<Entity> {
    let (surface, normal) = surface_towards(rock, rock_rotation.inverse() * direction)?;
    // Stand on the surface, bottom (-Y) towards the rock.
    let position = rock_position + rock_rotation * (surface + normal * (config.half_size.y + 0.05));
    let rotation = Rot2::radians(Vec2::Y.angle_to(rock_rotation * normal));
    let weld = Weld::new(
        asteroid,
        Isometry2d::new(rock_position, rock_rotation),
        Isometry2d::new(position, rotation),
    );
    let sentry = commands
        .spawn((
            Name::new("Sentry"),
            Sentry::Active {
                mount: SentryMount {
                    weld,
                    strain_ticks: 0,
                },
                aim: 0.0,
                mode: SentryMode::Sweeping {
                    turning: Turning::CounterClockwise,
                },
            },
            sentry_physics(config),
            Health::new(config.max_health),
            Position(position),
            Rotation::from(rotation),
            Transform::from_translation(position.extend(0.0))
                .with_rotation(Quat::from_rotation_z(rotation.as_radians())),
        ))
        .id();
    Some(sentry)
}

/// Sentries on the rocks with the most valuable deposits, at a random spot of each one's surface. Authoritative;
/// runs when a match starts, after the asteroid field exists.
pub(crate) fn place_sentries(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<SentryConfig>,
    asteroids: Query<(Entity, &Position, &Rotation, &CrossSection, &CrystalDeposit)>,
) {
    // The most valuable deposits first; equal ones by position, as a query's order differs
    // between runs (see `SimRng`).
    let mut rich: Vec<_> = asteroids.iter().collect();
    let worth = |deposit: &CrystalDeposit| deposit.richness * deposit.kind.credits() as f32;
    rich.sort_by(|(_, a, .., a_deposit), (_, b, .., b_deposit)| {
        worth(b_deposit)
            .total_cmp(&worth(a_deposit))
            .then(a.x.total_cmp(&b.x))
            .then(a.y.total_cmp(&b.y))
    });
    for (asteroid, position, rotation, section, _) in rich.into_iter().take(config.count) {
        let direction = Vec2::from_angle(rng.random_range(0.0..TAU));
        spawn_sentry(
            &mut commands,
            &config,
            asteroid,
            position.0,
            Rot2::from(*rotation),
            section,
            direction,
        );
    }
}

/// Where a ray from the origin along `direction` last leaves the rock, and the outward
/// normal there.
fn surface_towards(rock: &CrossSection, direction: Vec2) -> Option<(Vec2, Vec2)> {
    let farthest = rock
        .surface()
        .iter()
        .filter_map(|&[start, end]| {
            let edge = end - start;
            let denominator = direction.perp_dot(edge);
            if denominator.abs() < 1e-6 {
                return None;
            }
            let along_ray = start.perp_dot(edge) / denominator;
            let along_edge = start.perp_dot(direction) / denominator;
            ((0.0..=1.0).contains(&along_edge) && along_ray > 0.0).then_some(along_ray)
        })
        .max_by(f32::total_cmp)?;
    rock.nearest_surface(direction * farthest)
}

/// Angle (rad) of `world_direction` from a sentry's `+Y`.
fn local_angle(rotation: &Rotation, world_direction: Vec2) -> f32 {
    Vec2::Y.angle_to(rotation.inverse() * world_direction)
}

/// World direction of a sentry's searchlight and gun.
fn aim_direction(rotation: &Rotation, aim: f32) -> Vec2 {
    *rotation * (Rot2::radians(aim) * Vec2::Y)
}

/// Sentries keep a target they still see in range and in their field of fire, otherwise
/// lock onto the nearest such ship. One that sees none searches where it lost its target,
/// or where it hears a noise in its field of fire that it can't see the source of (PLAN
/// §7.5). Reads last tick's `Sight`. Authoritative; clients get the choice through replication.
fn choose_targets(
    tick: Res<SimTick>,
    config: Res<SentryConfig>,
    light_config: Res<LightConfig>,
    noises: Res<Noises>,
    mut sentries: Query<(Entity, &mut Sentry, &Position, &Rotation, &Sight)>,
    ships: Query<&Position, Prey>,
) {
    for (entity, mut sentry, position, rotation, sight) in &mut sentries {
        let Sentry::Active { mount, aim, mode } = *sentry else {
            continue;
        };
        let distance_if_in_reach = |ship: Entity| {
            let offset = ships.get(ship).ok()?.0 - position.0;
            let in_reach = offset.length() <= config.range
                && local_angle(rotation, offset).abs() <= config.field_of_fire
                && sight.visible.contains(&ship);
            in_reach.then_some(offset.length())
        };
        if let SentryMode::Tracking { target, .. } = mode
            && distance_if_in_reach(target).is_some()
        {
            continue;
        }
        let nearest = sight
            .visible
            .iter()
            .filter_map(|&ship| Some((ship, distance_if_in_reach(ship)?)))
            .min_by(|a, b| a.1.total_cmp(&b.1));
        // It can only turn to noises in its field of fire.
        let heard = noises
            .heard_last_tick(entity, position.0, sight, *tick)
            .filter(|noise| {
                local_angle(rotation, noise.position - position.0).abs() <= config.field_of_fire
            })
            .map(|noise| SentryMode::Searching {
                point: noise.position,
                until_tick: tick.0 + config.search_ticks as u64,
                turning: Turning::CounterClockwise,
            });
        let next = match (nearest, mode) {
            (Some((target, _)), _) => SentryMode::Tracking {
                target,
                next_shot_tick: tick.0 + config.lock_ticks as u64,
            },
            (None, SentryMode::Tracking { target, .. }) => match sight.contact(target) {
                Some(contact) => SentryMode::Searching {
                    point: contact.search_point(&light_config),
                    until_tick: tick.0 + config.search_ticks as u64,
                    turning: Turning::CounterClockwise,
                },
                None => heard.unwrap_or(SentryMode::Sweeping {
                    turning: Turning::CounterClockwise,
                }),
            },
            (None, SentryMode::Sweeping { .. } | SentryMode::Searching { .. }) => match heard {
                Some(search) => search,
                None => continue,
            },
        };
        *sentry = Sentry::Active {
            mount,
            aim,
            mode: next,
        };
    }
}

/// Sweep, search, or follow the target's lead and fire once on it. Runs on every role, like the
/// ships' guns, so clients predict the shots.
fn aim_and_fire(
    mut commands: Commands,
    tick: Res<SimTick>,
    time: Res<Time>,
    config: Res<SentryConfig>,
    weapon: Res<CannonConfig>,
    mut sentries: Query<(Entity, &mut Sentry, &Position, &Rotation, &LinearVelocity)>,
    targets: Query<(&Position, &LinearVelocity), Prey>,
) {
    let dt = time.delta_secs();
    for (entity, mut sentry, position, rotation, velocity) in &mut sentries {
        let Sentry::Active { aim, mode, .. } = &mut *sentry else {
            continue;
        };
        match mode {
            SentryMode::Sweeping { turning } => {
                sweep(
                    aim,
                    turning,
                    -config.field_of_fire,
                    config.field_of_fire,
                    config.sweep_rate * dt,
                );
            }
            SentryMode::Searching {
                until_tick,
                turning,
                ..
            } if tick.0 >= *until_tick => {
                *mode = SentryMode::Sweeping { turning: *turning };
            }
            SentryMode::Searching { point, turning, .. } => {
                let fof = config.field_of_fire;
                let centre = local_angle(rotation, *point - position.0).clamp(-fof, fof);
                let (from, to) = (
                    (centre - config.search_arc).max(-fof),
                    (centre + config.search_arc).min(fof),
                );
                sweep(aim, turning, from, to, config.sweep_rate * dt);
            }
            SentryMode::Tracking {
                target,
                next_shot_tick,
            } => {
                let Ok((target_position, target_velocity)) = targets.get(*target) else {
                    continue;
                };
                // Shots inherit the sentry's velocity, so lead in its frame.
                let lead = lead_direction(
                    target_position.0 - position.0,
                    target_velocity.0 - velocity.0,
                    weapon.muzzle_speed,
                );
                let wanted =
                    local_angle(rotation, lead).clamp(-config.field_of_fire, config.field_of_fire);
                *aim = turn_towards(*aim, wanted, config.track_rate * dt);
                if tick.0 < *next_shot_tick || (wanted - *aim).abs() > config.aim_tolerance {
                    continue;
                }
                *next_shot_tick = tick.0 + config.cooldown_ticks as u64;
                let barrel = aim_direction(rotation, *aim);
                let muzzle = position.0 + barrel * config.muzzle_offset;
                let shot_velocity = velocity.0 + barrel * weapon.muzzle_speed;
                spawn_projectile(
                    &mut commands,
                    weapon.bolt(entity, *tick),
                    muzzle,
                    shot_velocity,
                );
            }
        }
    }
}

/// `aim` turned by at most `max_step` towards the end of `from..=to` it is `turning`
/// towards, turning back once there.
fn sweep(aim: &mut f32, turning: &mut Turning, from: f32, to: f32, max_step: f32) {
    let end = match turning {
        Turning::CounterClockwise => to,
        Turning::Clockwise => from,
    };
    *aim = turn_towards(*aim, end, max_step);
    if *aim == end {
        *turning = match turning {
            Turning::CounterClockwise => Turning::Clockwise,
            Turning::Clockwise => Turning::CounterClockwise,
        };
    }
}

/// `from` turned towards `to` by at most `max_step`.
fn turn_towards(from: f32, to: f32, max_step: f32) -> f32 {
    from + (to - from).clamp(-max_step, max_step)
}

/// Direction to fire a shot at `speed` so it meets a target at `offset` moving at
/// `velocity` (both relative to the shooter). Straight at the target if the shot can't
/// catch it.
fn lead_direction(offset: Vec2, velocity: Vec2, speed: f32) -> Vec2 {
    // Solve |offset + velocity t| = speed t for the earliest t > 0.
    let a = velocity.length_squared() - speed * speed;
    let b = 2.0 * offset.dot(velocity);
    let c = offset.length_squared();
    let time = if a.abs() < 1e-6 {
        (b < 0.0).then(|| -c / b)
    } else {
        let discriminant = b * b - 4.0 * a * c;
        (discriminant >= 0.0)
            .then(|| {
                let root = discriminant.sqrt();
                [(-b - root) / (2.0 * a), (-b + root) / (2.0 * a)]
                    .into_iter()
                    .filter(|&t| t > 0.0)
                    .min_by(f32::total_cmp)
            })
            .flatten()
    };
    let meeting_point = offset + velocity * time.unwrap_or(0.0);
    meeting_point.try_normalize().unwrap_or(Vec2::Y)
}

/// Working sentries carry their searchlight as a [`LightSource`].
pub(crate) fn point_searchlights(
    mut commands: Commands,
    config: Res<SentryConfig>,
    mut sentries: Query<(Entity, &Sentry, &Rotation, Option<&mut LightSource>)>,
) {
    for (entity, sentry, rotation, light) in &mut sentries {
        let Sentry::Active { aim, .. } = *sentry else {
            if light.is_some() {
                commands.entity(entity).remove::<LightSource>();
            }
            continue;
        };
        let wanted = LightSource {
            pool_radius: config.searchlight_pool_radius,
            cone_direction: aim_direction(rotation, aim),
            cone_range: config.range,
            cone_half_angle: config.searchlight_half_angle,
        };
        match light {
            Some(mut light) => {
                light.set_if_neq(wanted);
            }
            None => {
                commands.entity(entity).insert(wanted);
            }
        }
    }
}

/// Shot-down sentries go dead and drop off their rock.
fn shoot_down_sentries(mut destroyed: MessageReader<Destroyed>, mut sentries: Query<&mut Sentry>) {
    for event in destroyed.read() {
        let Ok(mut sentry) = sentries.get_mut(event.entity) else {
            continue;
        };
        if let Sentry::Active { .. } = *sentry {
            *sentry = Sentry::Dead;
        }
    }
}

/// Sentries go dead when the weld is pulled too hard for too long, when their rock is
/// gone (broken up) or when a chip took the rock under them. The joint goes with the weld
/// ([`crate::weld`]).
fn release_sentries(
    config: Res<SentryConfig>,
    mut sentries: Query<(&mut Sentry, Option<&WeldJoint>)>,
    asteroids: Query<&CrossSection, With<Asteroid>>,
    joints: Query<&JointForces>,
) {
    for (mut sentry, joint) in &mut sentries {
        let Sentry::Active { mount, .. } = &mut *sentry else {
            continue;
        };
        let strained = joint
            .and_then(|joint| joints.get(joint.joint()).ok())
            .is_some_and(|forces| forces.force().length() > config.break_force);
        mount.strain_ticks = if strained { mount.strain_ticks + 1 } else { 0 };
        let held = asteroids
            .get(mount.weld.asteroid)
            .is_ok_and(|rock| mount.weld.is_held_by(rock, config.half_size.y));
        if mount.strain_ticks >= config.break_ticks || !held {
            *sentry = Sentry::Dead;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lead_meets_a_crossing_target() {
        let offset = Vec2::new(0.0, 30.0);
        let velocity = Vec2::new(10.0, 0.0);
        let direction = lead_direction(offset, velocity, 60.0);
        // Shot and target arrive at the same point at the same time.
        let time = 30.0 / (direction.y * 60.0);
        let shot = direction * 60.0 * time;
        assert!(
            shot.distance(offset + velocity * time) < 1e-3,
            "{shot} vs {}",
            offset + velocity * time
        );
    }

    #[test]
    fn surface_of_a_square() {
        let square = [
            Vec2::new(-1.0, -1.0),
            Vec2::new(1.0, -1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(-1.0, 1.0),
        ];
        let (point, normal) = surface_towards(&CrossSection::convex(&square), Vec2::X).unwrap();
        assert!(
            point.distance(Vec2::X) < 1e-5 && normal.distance(Vec2::X) < 1e-5,
            "{point} {normal}"
        );
    }
}
