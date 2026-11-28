//! Sentries: gun emplacements welded to crystal-rich rocks (PLAN §6.6).
//!
//! A sentry stands on a rock's surface, welded on with a joint like a canister. Its
//! searchlight sweeps back and forth across its field of fire. The searchlight is a real
//! [`LightSource`]: whatever it reaches is lit for every observer. The sentry sees ships by
//! the same rule as ships (PLAN §7.3). Once it sees one in range and in its field of fire,
//! it locks on: the searchlight follows the ship, and after a short delay it fires,
//! leading the target, with the ships' projectiles.
//!
//! It goes dead when it is shot down, when its rock breaks or when the weld snaps (the
//! beam pulls it off). Towing the rock moves it along, and it keeps firing, so players can
//! drag one into a rival's mining spot.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::asteroid::{Asteroid, AsteroidShape};
use crate::crystal::CrystalDeposit;
use crate::health::{Destroyed, Health};
use crate::light::{LightSource, Observable, Sight};
use crate::match_loop::MatchState;
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive};
use crate::weapon::{WeaponConfig, spawn_projectile};
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct SentryConfig {
    /// At most this many sentries, on the richest rocks.
    pub count: usize,
    /// Only rocks with at least this crystal reserve get a sentry.
    pub min_reserve: f32,
    pub half_size: Vec2,
    pub density: f32,
    pub max_health: f32,
    /// Force (N) on the weld that breaks the sentry free once it lasts `break_ticks`. A
    /// steady pull (the beam) does; the jolt of a hit doesn't.
    pub break_force: f32,
    pub break_ticks: u32,
    /// Reach (m) of the searchlight and the gun.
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
            count: 4,
            min_reserve: 120.0,
            half_size: Vec2::new(0.6, 0.5),
            density: 4.0,
            max_health: 30.0,
            break_force: 120.0,
            break_ticks: 8,
            range: 32.0,
            searchlight_half_angle: 0.18,
            searchlight_pool_radius: 1.5,
            field_of_fire: 1.2,
            sweep_rate: 0.6,
            track_rate: 2.5,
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
    Active { mount: SentryMount, aim: f32, mode: SentryMode },
    /// Shot down or knocked loose: an inert wreck.
    Dead,
}

/// The rock a sentry is welded to, and the weld (a `FixedJoint` entity).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SentryMount {
    pub asteroid: Entity,
    pub joint: Entity,
    /// Ticks in a row the weld has been pulled harder than `SentryConfig::break_force`.
    pub strain_ticks: u32,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum SentryMode {
    /// No target: the searchlight sweeps towards one end of the field of fire.
    Sweeping { turning: Turning },
    /// Locked onto `target`; the next shot (the first one after the lock-on delay) at
    /// `next_shot_tick`.
    Tracking { target: Entity, next_shot_tick: u64 },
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
                mount.asteroid = mapper.get_mapped(mount.asteroid);
                mount.joint = mapper.get_mapped(mount.joint);
                match mode {
                    SentryMode::Tracking { target, .. } => *target = mapper.get_mapped(*target),
                    SentryMode::Sweeping { .. } => {}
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
        .add_systems(
            FixedUpdate,
            (choose_targets.run_if(is_authoritative), aim_and_fire, point_searchlights)
                .chain()
                .in_set(SimSet::Hazards),
        )
        .add_systems(FixedUpdate, shoot_down_sentries.in_set(SimSet::Destruction).run_if(is_authoritative))
        .add_systems(FixedUpdate, release_sentries.in_set(SimSet::Gameplay));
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
/// `outline`), where the surface faces `direction` (world space) from the rock's centre.
pub fn spawn_sentry(
    commands: &mut Commands,
    config: &SentryConfig,
    asteroid: Entity,
    rock_position: Vec2,
    rock_rotation: Rot2,
    outline: &[Vec2],
    direction: Vec2,
) -> Option<Entity> {
    let (surface, normal) = surface_towards(outline, rock_rotation.inverse() * direction)?;
    // Stand on the surface, bottom (-Y) towards the rock.
    let position = rock_position + rock_rotation * (surface + normal * (config.half_size.y + 0.05));
    let rotation = Rot2::radians(Vec2::Y.angle_to(rock_rotation * normal));
    // The body exists before the weld, so the joint finds it.
    let sentry = commands
        .spawn((
            Name::new("Sentry"),
            sentry_physics(config),
            Health::new(config.max_health),
            Position(position),
            Rotation::from(rotation),
            Transform::from_translation(position.extend(0.0))
                .with_rotation(Quat::from_rotation_z(rotation.as_radians())),
        ))
        .id();
    // Weld frame in the asteroid's space, matching the sentry's current pose.
    let anchor = rock_rotation.inverse() * (position - rock_position);
    let relative = Rot2::radians(rotation.as_radians() - rock_rotation.as_radians());
    let joint = commands
        .spawn((
            Name::new("Sentry weld"),
            DespawnOnExit(MatchState::Running),
            FixedJoint::new(asteroid, sentry).with_local_frame1(Isometry2d::new(anchor, relative)),
            JointForces::new(),
            JointCollisionDisabled,
        ))
        .id();
    commands.entity(sentry).insert(Sentry::Active {
        mount: SentryMount { asteroid, joint, strain_ticks: 0 },
        aim: 0.0,
        mode: SentryMode::Sweeping { turning: Turning::CounterClockwise },
    });
    Some(sentry)
}

/// Sentries on the richest rocks, at a random spot of each one's surface. Authoritative;
/// runs when a match starts, after the asteroid field exists.
pub(crate) fn place_sentries(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<SentryConfig>,
    asteroids: Query<(Entity, &Position, &Rotation, &AsteroidShape, &CrystalDeposit)>,
) {
    let mut rich: Vec<_> = asteroids
        .iter()
        .filter(|(.., deposit)| deposit.reserve >= config.min_reserve)
        .collect();
    rich.sort_by(|a, b| b.4.reserve.total_cmp(&a.4.reserve));
    for (asteroid, position, rotation, shape, _) in rich.into_iter().take(config.count) {
        let direction = Vec2::from_angle(rng.random_range(0.0..TAU));
        spawn_sentry(&mut commands, &config, asteroid, position.0, Rot2::from(*rotation), &shape.vertices, direction);
    }
}

/// Where a ray from the origin along `direction` leaves a convex, counter-clockwise
/// outline around the origin, and the outward normal there.
fn surface_towards(outline: &[Vec2], direction: Vec2) -> Option<(Vec2, Vec2)> {
    (0..outline.len()).find_map(|i| {
        let start = outline[i];
        let edge = outline[(i + 1) % outline.len()] - start;
        let denominator = direction.perp_dot(edge);
        if denominator.abs() < 1e-6 {
            return None;
        }
        let along_ray = start.perp_dot(edge) / denominator;
        let along_edge = start.perp_dot(direction) / denominator;
        ((0.0..=1.0).contains(&along_edge) && along_ray > 0.0)
            .then(|| (direction * along_ray, Vec2::new(edge.y, -edge.x).normalize()))
    })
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
/// lock onto the nearest such ship. Reads last tick's `Sight`. Authoritative; clients get
/// the choice through replication.
fn choose_targets(
    tick: Res<SimTick>,
    config: Res<SentryConfig>,
    mut sentries: Query<(&mut Sentry, &Position, &Rotation, &Sight)>,
    ships: Query<&Position, (With<Ship>, Without<ShipInactive>)>,
) {
    for (mut sentry, position, rotation, sight) in &mut sentries {
        let Sentry::Active { mount, aim, mode } = *sentry else { continue };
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
        let next = match (nearest, mode) {
            (Some((target, _)), _) => {
                SentryMode::Tracking { target, next_shot_tick: tick.0 + config.lock_ticks as u64 }
            }
            (None, SentryMode::Tracking { .. }) => SentryMode::Sweeping { turning: Turning::CounterClockwise },
            (None, SentryMode::Sweeping { .. }) => continue,
        };
        *sentry = Sentry::Active { mount, aim, mode: next };
    }
}

/// Sweep, or follow the target's lead and fire once on it. Runs on every role, like the
/// ships' guns, so clients predict the shots.
fn aim_and_fire(
    mut commands: Commands,
    tick: Res<SimTick>,
    time: Res<Time>,
    config: Res<SentryConfig>,
    weapon: Res<WeaponConfig>,
    mut sentries: Query<(Entity, &mut Sentry, &Position, &Rotation, &LinearVelocity)>,
    targets: Query<(&Position, &LinearVelocity), (With<Ship>, Without<ShipInactive>)>,
) {
    let dt = time.delta_secs();
    for (entity, mut sentry, position, rotation, velocity) in &mut sentries {
        let Sentry::Active { aim, mode, .. } = &mut *sentry else { continue };
        match mode {
            SentryMode::Sweeping { turning } => {
                let end = match turning {
                    Turning::CounterClockwise => config.field_of_fire,
                    Turning::Clockwise => -config.field_of_fire,
                };
                *aim = turn_towards(*aim, end, config.sweep_rate * dt);
                if *aim == end {
                    *turning = match turning {
                        Turning::CounterClockwise => Turning::Clockwise,
                        Turning::Clockwise => Turning::CounterClockwise,
                    };
                }
            }
            SentryMode::Tracking { target, next_shot_tick } => {
                let Ok((target_position, target_velocity)) = targets.get(*target) else { continue };
                // Shots inherit the sentry's velocity, so lead in its frame.
                let lead = lead_direction(
                    target_position.0 - position.0,
                    target_velocity.0 - velocity.0,
                    weapon.muzzle_speed,
                );
                let wanted = local_angle(rotation, lead).clamp(-config.field_of_fire, config.field_of_fire);
                *aim = turn_towards(*aim, wanted, config.track_rate * dt);
                if tick.0 < *next_shot_tick || (wanted - *aim).abs() > config.aim_tolerance {
                    continue;
                }
                *next_shot_tick = tick.0 + config.cooldown_ticks as u64;
                let barrel = aim_direction(rotation, *aim);
                let muzzle = position.0 + barrel * config.muzzle_offset;
                let shot_velocity = velocity.0 + barrel * weapon.muzzle_speed;
                spawn_projectile(&mut commands, *tick, &weapon, entity, muzzle, shot_velocity);
            }
        }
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
fn shoot_down_sentries(
    mut commands: Commands,
    mut destroyed: MessageReader<Destroyed>,
    mut sentries: Query<&mut Sentry>,
) {
    for event in destroyed.read() {
        let Ok(mut sentry) = sentries.get_mut(event.entity) else { continue };
        if let Sentry::Active { mount, .. } = *sentry {
            kill(&mut commands, &mut sentry, mount);
        }
    }
}

/// Sentries go dead when the weld is pulled too hard for too long, or when their rock is
/// gone (broken up).
fn release_sentries(
    mut commands: Commands,
    config: Res<SentryConfig>,
    mut sentries: Query<&mut Sentry>,
    asteroids: Query<(), With<Asteroid>>,
    joints: Query<&JointForces>,
) {
    for mut sentry in &mut sentries {
        let Sentry::Active { mount, .. } = &mut *sentry else { continue };
        let strained = joints
            .get(mount.joint)
            .is_ok_and(|forces| forces.force().length() > config.break_force);
        mount.strain_ticks = if strained { mount.strain_ticks + 1 } else { 0 };
        let mount = *mount;
        if mount.strain_ticks >= config.break_ticks || !asteroids.contains(mount.asteroid) {
            kill(&mut commands, &mut sentry, mount);
        }
    }
}

fn kill(commands: &mut Commands, sentry: &mut Sentry, mount: SentryMount) {
    if let Ok(mut joint) = commands.get_entity(mount.joint) {
        joint.despawn();
    }
    *sentry = Sentry::Dead;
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
        assert!(shot.distance(offset + velocity * time) < 1e-3, "{shot} vs {}", offset + velocity * time);
    }

    #[test]
    fn surface_of_a_square() {
        let square = [Vec2::new(-1.0, -1.0), Vec2::new(1.0, -1.0), Vec2::new(1.0, 1.0), Vec2::new(-1.0, 1.0)];
        let (point, normal) = surface_towards(&square, Vec2::X).unwrap();
        assert!(point.distance(Vec2::X) < 1e-5 && normal.distance(Vec2::X) < 1e-5, "{point} {normal}");
    }
}
