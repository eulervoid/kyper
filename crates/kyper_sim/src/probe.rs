//! Probes (PLAN §7.6): items a ship launches along its aim to find ships hiding behind
//! rocks and in shadows. A probe scans every so often: each other active ship within its
//! scan range that no rock hides from it is pinged, and the ship that launched the probe
//! tracks it for a while ([`Track`]): wherever it goes, it is a [`Contact`] of the
//! launcher's (unless the launcher sees it), not sight. Light and fog don't matter to the
//! scan, only rocks.
//!
//! - A **basic probe** is shot out like a slow round and flies straight on until its
//!   battery dies.
//! - A **drone probe** flies itself: out along the aim to a point at its range, round the
//!   rocks in its way, then holds there until its battery dies.
//!
//! Launching exposes the ship like firing. A probe is a small body others can see (it is
//! [`Observable`]), shoot down or grab with the beam. Probes are spawned and retired by the
//! authority; clients predict their flight.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::asteroid::Asteroid;
use crate::breakup::Breakable;
use crate::decoy::Decoy;
use crate::health::{Destroyed, Health};
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::light::{Contact, ContactKind, Exposure, LightConfig, Observable, Sight};
use crate::match_loop::MatchState;
use crate::ship::{Propulsion, Ship, ShipInactive, Turret};
use crate::ship_stats::ShipStats;
use crate::slice::CrossSection;
use crate::{SimSet, SimTick, TICK_HZ, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ProbeConfig {
    pub radius: f32,
    pub density: f32,
    pub max_health: f32,
    /// How far (m) a probe finds ships, if no rock is in between.
    pub scan_range: f32,
    /// Ticks from one scan to the next: each scan pings what it finds anew.
    pub scan_interval_ticks: u32,
    /// How long (ticks) a ping tracks a ship.
    pub track_ticks: u32,
    /// How fast (m/s) a basic probe leaves the ship, on top of the ship's own velocity. It
    /// keeps that speed.
    pub basic_launch_speed: f32,
    pub basic_battery_ticks: u32,
    /// How fast (m/s) a drone probe leaves the ship.
    pub drone_launch_speed: f32,
    /// How far (m) out along the aim a drone probe flies before it holds.
    pub drone_range: f32,
    pub drone_cruise_speed: f32,
    /// Most force (N) its thrusters push with.
    pub drone_thrust_force: f32,
    /// How quickly (1/s) it steers its velocity towards the one it wants.
    pub drone_steering_rate: f32,
    /// Within this distance (m) of its goal it holds.
    pub drone_arrival_radius: f32,
    /// How far ahead (s at its speed, plus a little) it looks for rocks in its way, and the
    /// gap (m) it keeps from them.
    pub drone_lookahead_secs: f32,
    pub drone_clearance: f32,
    pub drone_battery_ticks: u32,
}

impl Default for ProbeConfig {
    fn default() -> Self {
        Self {
            radius: 0.25,
            density: 500.0,
            max_health: 5.0,
            scan_range: 40.0,
            scan_interval_ticks: TICK_HZ as u32 / 2,
            track_ticks: 10 * TICK_HZ as u32,
            basic_launch_speed: 35.0,
            // About 350 m (from a still ship): across the arena.
            basic_battery_ticks: 10 * TICK_HZ as u32,
            drone_launch_speed: 8.0,
            drone_range: 60.0,
            drone_cruise_speed: 12.0,
            drone_thrust_force: 2000.0,
            drone_steering_rate: 3.0,
            drone_arrival_radius: 2.0,
            drone_lookahead_secs: 0.8,
            drone_clearance: 0.8,
            drone_battery_ticks: 25 * TICK_HZ as u32,
        }
    }
}

impl ProbeConfig {
    pub fn battery_ticks(&self, kind: &ProbeKind) -> u32 {
        match kind {
            ProbeKind::Basic => self.basic_battery_ticks,
            ProbeKind::Drone { .. } => self.drone_battery_ticks,
        }
    }
}

/// A launched probe: whose it is, and when it was launched (its battery runs from then).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(Observable, Breakable = Breakable::Probe, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Probe {
    /// The ship that launched it, which its pings go to.
    pub owner: Entity,
    pub launched_tick: u64,
    pub kind: ProbeKind,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ProbeKind {
    Basic,
    /// Flies to `goal` (round the rocks in its way) and holds there.
    Drone {
        goal: Vec2,
    },
}

impl ProbeKind {
    /// The item a probe of this kind is launched from.
    pub fn item(&self) -> ItemKind {
        match self {
            ProbeKind::Basic => ItemKind::BasicProbe,
            ProbeKind::Drone { .. } => ItemKind::DroneProbe,
        }
    }
}

/// The owner is an entity reference, which differs between server and client worlds.
impl MapEntities for Probe {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        self.owner = mapper.get_mapped(self.owner);
    }
}

impl Probe {
    /// Whether the scan runs this tick.
    fn scans(&self, tick: u64, config: &ProbeConfig) -> bool {
        (tick - self.launched_tick).is_multiple_of(config.scan_interval_ticks.max(1) as u64)
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ProbeConfig>()
        .register_type::<Probe>()
        .init_resource::<ProbeConfig>()
        .add_systems(
            FixedUpdate,
            (launch_probes.run_if(is_authoritative), fly_drone_probes)
                .chain()
                .in_set(SimSet::Control)
                .after(crate::item::use_items)
                .after(crate::light::update_exposure),
        )
        .add_systems(
            FixedUpdate,
            retire_probes
                .in_set(SimSet::Destruction)
                .run_if(is_authoritative),
        )
        // After sight, so a ping skips ships the owner already sees.
        .add_systems(
            FixedUpdate,
            (scan_probes, follow_tracks)
                .chain()
                .in_set(SimSet::Gameplay)
                .after(crate::light::update_sight),
        );
}

/// Physics of a probe. Network clients add this to replicated probes.
/// Undamped: a basic probe flies on, a drone brakes with its thrusters.
pub fn probe_physics(config: &ProbeConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::circle(config.radius),
        ColliderDensity(config.density),
        LinearDamping(0.0),
        Propulsion::default(),
    )
}

/// Pressing a probe's use button launches one from the hold along the turret, if the ship
/// carries one.
pub(crate) fn launch_probes(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<ProbeConfig>,
    light: Res<LightConfig>,
    mut ships: Query<
        (
            Entity,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &LinearVelocity,
            &Turret,
            &ShipStats,
            &mut Hold,
            &mut Exposure,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (ship, input, previous, position, velocity, turret, stats, mut hold, mut exposure) in
        &mut ships
    {
        let Some(item) = pressed_item(input, previous) else {
            continue;
        };
        let direction = turret.direction();
        let (kind, speed) = match item {
            ItemKind::BasicProbe => (ProbeKind::Basic, config.basic_launch_speed),
            ItemKind::DroneProbe => (
                ProbeKind::Drone {
                    goal: position.0 + direction * config.drone_range,
                },
                config.drone_launch_speed,
            ),
            ItemKind::ShieldCharge
            | ItemKind::RepairKit
            | ItemKind::Rocket
            | ItemKind::EmpRocket
            | ItemKind::EmpMine
            | ItemKind::Mine
            | ItemKind::Flare
            | ItemKind::Smoke
            | ItemKind::Decoy
            | ItemKind::MiningRig
            | ItemKind::WarpBeacon => continue,
        };
        if !hold.remove_item(item) {
            continue;
        }
        let start = position.0 + direction * (stats.hull_reach() + config.radius + 0.2);
        commands.spawn((
            Name::new("Probe"),
            Probe {
                owner: ship,
                launched_tick: tick.0,
                kind,
            },
            probe_physics(&config),
            Health::new(config.max_health),
            Position(start),
            Rotation::IDENTITY,
            LinearVelocity(velocity.0 + direction * speed),
            Transform::from_translation(start.extend(0.0)),
        ));
        exposure.until_tick = exposure
            .until_tick
            .max(tick.0 + light.exposure_ticks as u64);
    }
}

/// Drone probes steer towards their goal, round the rocks in their way, and hold there.
/// Each looks along the way it wants to go; if a rock is in the way, it tries ever wider
/// angles to either side, and takes the first clear one, on the side it is already moving
/// towards. With no way clear, it stops.
pub(crate) fn fly_drone_probes(
    config: Res<ProbeConfig>,
    spatial: SpatialQuery,
    asteroids: Query<(), With<Asteroid>>,
    mut probes: Query<(
        Entity,
        &Probe,
        &Position,
        &ComputedMass,
        &mut Propulsion,
        Forces,
    )>,
) {
    const ANGLES: [f32; 7] = [0.0, 0.35, 0.7, 1.05, 1.4, 1.75, 2.1];
    let probe_shape = Collider::circle(config.radius + config.drone_clearance);
    for (entity, probe, position, mass, mut propulsion, mut forces) in &mut probes {
        let ProbeKind::Drone { goal } = probe.kind else {
            continue;
        };
        let velocity = forces.linear_velocity();
        let to_goal = goal - position.0;
        let distance = to_goal.length();
        let wanted = match Dir2::new(to_goal) {
            Ok(towards) if distance > config.drone_arrival_radius => {
                // Slow enough to stop at the goal.
                let braking = config.drone_thrust_force / mass.value().max(1e-3) * 0.5;
                let speed = config
                    .drone_cruise_speed
                    .min((2.0 * braking * distance).sqrt());
                let lookahead = (speed * config.drone_lookahead_secs + 1.0).min(distance);
                let filter = SpatialQueryFilter::from_excluded_entities([entity]);
                let clear = |direction: Vec2| {
                    let Ok(direction) = Dir2::new(direction) else {
                        return false;
                    };
                    let cast = ShapeCastConfig {
                        max_distance: lookahead,
                        ignore_origin_penetration: true,
                        ..default()
                    };
                    spatial
                        .cast_shape_predicate(
                            &probe_shape,
                            position.0,
                            Rotation::IDENTITY,
                            direction,
                            &cast,
                            &filter,
                            &|hit| asteroids.contains(hit),
                        )
                        .is_none()
                };
                ANGLES
                    .iter()
                    .find_map(|&angle| {
                        let sides =
                            [angle, -angle].map(|angle| towards.rotate(Vec2::from_angle(angle)));
                        // The side it already moves towards first, so it doesn't dither.
                        let [first, second] = if sides[0].dot(velocity) >= sides[1].dot(velocity) {
                            sides
                        } else {
                            [sides[1], sides[0]]
                        };
                        [first, second].into_iter().find(|&side| clear(side))
                    })
                    .map_or(Vec2::ZERO, |direction| direction * speed)
            }
            // Arrived (or right on it): hold.
            _ => Vec2::ZERO,
        };
        let force = ((wanted - velocity) * config.drone_steering_rate * mass.value())
            .clamp_length_max(config.drone_thrust_force);
        forces.apply_force(force);
        propulsion.set_if_neq(Propulsion {
            linear: force / config.drone_thrust_force.max(1e-6),
            angular: 0.0,
        });
    }
}

/// Every scan interval, each probe pings the other active ships within its scan range that
/// no rock hides from it, and other ships' decoys, which pass for ships: the probe's owner
/// tracks each ([`follow_tracks`]).
fn scan_probes(
    tick: Res<SimTick>,
    config: Res<ProbeConfig>,
    spatial: SpatialQuery,
    sections: Query<(), With<CrossSection>>,
    probes: Query<(Entity, &Probe, &Position)>,
    ships: Query<(Entity, &Position), (With<Ship>, Without<ShipInactive>)>,
    decoys: Query<(Entity, &Position, &Decoy)>,
    mut sights: Query<&mut Sight, With<Ship>>,
) {
    let range_squared = config.scan_range * config.scan_range;
    for (entity, probe, here) in &probes {
        if !probe.scans(tick.0, &config) {
            continue;
        }
        let Ok(mut sight) = sights.get_mut(probe.owner) else {
            continue;
        };
        let others = decoys
            .iter()
            .filter(|(.., decoy)| decoy.owner != probe.owner)
            .map(|(decoy, position, _)| (decoy, position));
        for (ship, position) in ships.iter().chain(others) {
            if ship == probe.owner || position.0.distance_squared(here.0) > range_squared {
                continue;
            }
            let filter = SpatialQueryFilter::from_excluded_entities([entity, ship]);
            if crate::light::blocked_by_cross_section(
                &spatial, &sections, here.0, position.0, &filter,
            ) {
                continue;
            }
            sight.track(ship, tick.0 + config.track_ticks as u64);
        }
    }
}

/// Each tracked ship the observer doesn't see is a contact where it is now; tracks of ships
/// that are gone (destroyed, extracted, a decoy run down) or that ran out end.
pub(crate) fn follow_tracks(
    tick: Res<SimTick>,
    ships: Query<(&Position, &LinearVelocity), (With<Ship>, Without<ShipInactive>)>,
    decoys: Query<(&Position, &LinearVelocity), With<Decoy>>,
    mut sights: Query<&mut Sight>,
) {
    for mut sight in &mut sights {
        if sight.tracks.is_empty() {
            continue;
        }
        let Sight {
            visible,
            contacts,
            tracks,
            ..
        } = &mut *sight;
        tracks.retain(|track| {
            let Ok((position, velocity)) = ships.get(track.ship).or(decoys.get(track.ship)) else {
                return false;
            };
            if tick.0 >= track.until_tick {
                return false;
            }
            if !visible.contains(&track.ship) {
                contacts.retain(|known| known.ship != track.ship);
                contacts.push(Contact {
                    ship: track.ship,
                    position: position.0,
                    velocity: velocity.0,
                    tick: tick.0,
                    kind: ContactKind::Tracked,
                });
            }
            true
        });
    }
}

/// Probes whose battery is flat or that were shot down are gone.
fn retire_probes(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<ProbeConfig>,
    mut destroyed: MessageReader<Destroyed>,
    probes: Query<(Entity, &Probe)>,
) {
    let shot: Vec<Entity> = destroyed.read().map(|event| event.entity).collect();
    for (entity, probe) in &probes {
        let flat = tick.0 >= probe.launched_tick + config.battery_ticks(&probe.kind) as u64;
        if flat || shot.contains(&entity) {
            commands.entity(entity).despawn();
        }
    }
}
