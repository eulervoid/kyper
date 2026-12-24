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
//! - A **prospector** flies the same way, from rock to rock, and scans each for crystals
//!   instead of looking for ships ([`ProspectorTask`]). What it finds goes into its owner's
//!   [`Survey`]. After a while it flies back to its owner, where it switches off and is an
//!   ordinary pickup again, as it is wherever its battery dies.
//!
//! Launching exposes the ship like firing. A probe is a small body others can see (it is
//! [`Observable`]), shoot down or grab with the beam. Probes are spawned and retired by the
//! authority; clients predict their flight.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::asteroid::{Asteroid, AsteroidShape};
use crate::breakup::Breakable;
use crate::crystal::RockContents;
use crate::decoy::Decoy;
use crate::health::{Destroyed, Health};
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::light::{Contact, ContactKind, Exposure, LightConfig, Observable, Sight};
use crate::match_loop::MatchState;
use crate::megastructure::MegastructureSegment;
use crate::pickup::{Pickup, PickupConfig, spawn_pickup};
use crate::ship::{Propulsion, Ship, ShipInactive, Turret};
use crate::ship_stats::ShipStats;
use crate::slice::CrossSection;
use crate::survey::Survey;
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
    /// How long (ticks) a prospector goes from rock to rock before it flies back, and how long
    /// its battery lasts, the way back included.
    pub prospector_search_ticks: u32,
    pub prospector_battery_ticks: u32,
    /// The first rock it scans is the one nearest to this far (m) along the aim, then always
    /// the one nearest to itself.
    pub prospector_first_reach: f32,
    /// How far (m) off a rock it hovers to scan it, and how long (ticks) that takes.
    pub prospector_hover_gap: f32,
    pub prospector_scan_ticks: u32,
    /// After this long (ticks) on the way to a rock it gives that rock up.
    pub prospector_leg_ticks: u32,
    /// It leaves out rocks smaller than this (m²), which hold too little.
    pub prospector_min_rock_area: f32,
    /// How close (m) to its owner's hull it comes before it switches off.
    pub prospector_return_gap: f32,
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
            prospector_search_ticks: 60 * TICK_HZ as u32,
            prospector_battery_ticks: 90 * TICK_HZ as u32,
            prospector_first_reach: 25.0,
            prospector_hover_gap: 2.5,
            prospector_scan_ticks: 3 * TICK_HZ as u32 / 2,
            prospector_leg_ticks: 12 * TICK_HZ as u32,
            // The smallest rocks that hold a deposit (radius 4 m) come down to 22 m².
            prospector_min_rock_area: 20.0,
            prospector_return_gap: 1.5,
        }
    }
}

impl ProbeConfig {
    pub fn battery_ticks(&self, kind: &ProbeKind) -> u32 {
        match kind {
            ProbeKind::Basic => self.basic_battery_ticks,
            ProbeKind::Drone { .. } => self.drone_battery_ticks,
            ProbeKind::Prospector { .. } => self.prospector_battery_ticks,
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
    /// Flies from rock to rock and scans them for crystals.
    Prospector {
        task: ProspectorTask,
    },
}

/// What a prospector is at. The authority sends it on; its flight is predicted.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ProspectorTask {
    FlyingTo {
        rock: Entity,
        give_up_tick: u64,
    },
    /// Hovers beside the rock.
    Scanning {
        rock: Entity,
        done_tick: u64,
    },
    /// To its owner, to be picked up.
    Returning,
}

impl ProspectorTask {
    /// The rock it is at or on its way to.
    pub fn rock(&self) -> Option<Entity> {
        match *self {
            ProspectorTask::FlyingTo { rock, .. } | ProspectorTask::Scanning { rock, .. } => {
                Some(rock)
            }
            ProspectorTask::Returning => None,
        }
    }
}

impl ProbeKind {
    /// The rock a prospector is at or on its way to.
    pub fn prospected_rock(&self) -> Option<Entity> {
        match self {
            ProbeKind::Basic | ProbeKind::Drone { .. } => None,
            ProbeKind::Prospector { task } => task.rock(),
        }
    }

    /// The item a probe of this kind is launched from.
    pub fn item(&self) -> ItemKind {
        match self {
            ProbeKind::Basic => ItemKind::BasicProbe,
            ProbeKind::Drone { .. } => ItemKind::DroneProbe,
            ProbeKind::Prospector { .. } => ItemKind::Prospector,
        }
    }
}

/// The owner and a prospector's rock are entity references, which differ between server and client worlds.
impl MapEntities for Probe {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        self.owner = mapper.get_mapped(self.owner);
        if let ProbeKind::Prospector {
            task: ProspectorTask::FlyingTo { rock, .. } | ProspectorTask::Scanning { rock, .. },
        } = &mut self.kind
        {
            *rock = mapper.get_mapped(*rock);
        }
    }
}

impl Probe {
    /// Whether it scans for ships this tick.
    fn scans(&self, tick: u64, config: &ProbeConfig) -> bool {
        let looks_for_ships = match self.kind {
            ProbeKind::Basic | ProbeKind::Drone { .. } => true,
            ProbeKind::Prospector { .. } => false,
        };
        looks_for_ships
            && (tick - self.launched_tick).is_multiple_of(config.scan_interval_ticks.max(1) as u64)
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ProbeConfig>()
        .register_type::<Probe>()
        .init_resource::<ProbeConfig>()
        .add_systems(
            FixedUpdate,
            (
                (launch_probes, direct_prospectors)
                    .chain()
                    .run_if(is_authoritative),
                fly_drone_probes,
            )
                .chain()
                .in_set(SimSet::Control)
                .after(crate::item::use_items)
                .after(crate::light::update_exposure),
        )
        .add_systems(
            FixedUpdate,
            retire_probes
                .in_set(SimSet::Destruction)
                .after(crate::explosion::apply_blasts)
                .before(crate::ship_end::destroy_ships)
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
/// carries one. A prospector stays in the hold when there is no rock left for it to scan.
pub(crate) fn launch_probes(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<ProbeConfig>,
    light: Res<LightConfig>,
    rocks: ScannableRocks,
    probes: Query<&Probe>,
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
            &Survey,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (
        ship,
        input,
        previous,
        position,
        velocity,
        turret,
        stats,
        mut hold,
        mut exposure,
        survey,
    ) in &mut ships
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
            ItemKind::Prospector => {
                let from = position.0 + direction * config.prospector_first_reach;
                let Some(task) =
                    next_rock(from, tick.0, ship, survey, &rocks, probes.iter(), &config)
                else {
                    continue;
                };
                (ProbeKind::Prospector { task }, config.drone_launch_speed)
            }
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
            | ItemKind::CompressingRig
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

/// The rocks prospectors scan, with what is in them.
type ScannableRocks<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static AsteroidShape,
        &'static Position,
        RockContents,
    ),
    (With<Asteroid>, Without<Ship>),
>;

/// On to the rock a prospector of `owner` scans next: the nearest to `from` that is neither in
/// the owner's survey nor another of its drones' next. `None` when none is left.
fn next_rock<'a>(
    from: Vec2,
    tick: u64,
    owner: Entity,
    survey: &Survey,
    rocks: &ScannableRocks,
    probes: impl Iterator<Item = &'a Probe> + Clone,
    config: &ProbeConfig,
) -> Option<ProspectorTask> {
    rocks
        .iter()
        .filter(|(rock, shape, ..)| {
            let is_taken = probes
                .clone()
                .any(|probe| probe.owner == owner && probe.kind.prospected_rock() == Some(*rock));
            shape.area() >= config.prospector_min_rock_area && !survey.covers(*rock) && !is_taken
        })
        .map(|(rock, shape, position, _)| (rock, position.distance(from) - shape.reach()))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(rock, _)| ProspectorTask::FlyingTo {
            rock,
            give_up_tick: tick + config.prospector_leg_ticks as u64,
        })
}

/// Sends prospectors from rock to rock, notes what they find in their owner's [`Survey`], and
/// switches those off that are back at their owner.
fn direct_prospectors(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<ProbeConfig>,
    pickup_config: Res<PickupConfig>,
    rocks: ScannableRocks,
    mut owners: Query<
        (&Position, &LinearVelocity, &ShipStats, &mut Survey),
        (With<Ship>, Without<ShipInactive>),
    >,
    mut probes: Query<(Entity, &mut Probe, &Position), Without<Ship>>,
) {
    let mut under_way: Vec<Probe> = probes.iter().map(|(_, probe, _)| *probe).collect();
    for (entity, mut probe, here) in &mut probes {
        let ProbeKind::Prospector { task } = probe.kind else {
            continue;
        };
        let Ok((owner_position, owner_velocity, stats, mut survey)) = owners.get_mut(probe.owner)
        else {
            // Nobody to report to or to come back to: it stays put until its battery dies.
            probe.set_if_neq(Probe {
                kind: ProbeKind::Prospector {
                    task: ProspectorTask::Returning,
                },
                ..*probe
            });
            continue;
        };
        // Whether it needs something new to do.
        let is_done = match task {
            ProspectorTask::FlyingTo { rock, give_up_tick } => match rocks.get(rock) {
                Ok((_, shape, position, _)) => {
                    let gap = position.distance(here.0) - shape.reach();
                    if gap <= config.prospector_hover_gap + config.drone_arrival_radius {
                        probe.kind = ProbeKind::Prospector {
                            task: ProspectorTask::Scanning {
                                rock,
                                done_tick: tick.0 + config.prospector_scan_ticks as u64,
                            },
                        };
                        false
                    } else if tick.0 >= give_up_tick {
                        survey.record(rock, None);
                        true
                    } else {
                        false
                    }
                }
                Err(_) => true,
            },
            ProspectorTask::Scanning { rock, done_tick } => match rocks.get(rock) {
                Ok((.., contents)) => {
                    let done = tick.0 >= done_tick;
                    if done {
                        survey.record(rock, contents.deposit());
                    }
                    done
                }
                Err(_) => true,
            },
            ProspectorTask::Returning => {
                let gap = owner_position.distance(here.0) - stats.hull_reach();
                if gap <= config.prospector_return_gap {
                    commands.entity(entity).despawn();
                    let pickup = Pickup::Item(ItemKind::Prospector);
                    let velocity = owner_velocity.0;
                    spawn_pickup(&mut commands, &pickup_config, pickup, here.0, velocity);
                }
                continue;
            }
        };
        let search_over = tick.0 >= probe.launched_tick + config.prospector_search_ticks as u64;
        // It finishes the scan it is at.
        let turns_back = search_over && matches!(task, ProspectorTask::FlyingTo { .. });
        if turns_back || is_done {
            let task = if search_over {
                ProspectorTask::Returning
            } else {
                next_rock(
                    here.0,
                    tick.0,
                    probe.owner,
                    &survey,
                    &rocks,
                    under_way.iter(),
                    &config,
                )
                .unwrap_or(ProspectorTask::Returning)
            };
            probe.kind = ProbeKind::Prospector { task };
            under_way.push(*probe);
        }
    }
}

/// Where a drone flies to: a drone probe to its point, a prospector to beside its rock or its
/// owner. `None` with nowhere to go: it holds where it is.
fn drone_goal(
    kind: &ProbeKind,
    owner: Entity,
    here: Vec2,
    rocks: &Query<(&AsteroidShape, &Position), With<Asteroid>>,
    ships: &Query<&Position, (With<Ship>, Without<ShipInactive>)>,
    config: &ProbeConfig,
) -> Option<Vec2> {
    match kind {
        ProbeKind::Basic => None,
        ProbeKind::Drone { goal } => Some(*goal),
        ProbeKind::Prospector { task } => match task.rock() {
            Some(rock) => {
                let (shape, position) = rocks.get(rock).ok()?;
                let outwards = (here - position.0).normalize_or(Vec2::Y);
                Some(position.0 + outwards * (shape.reach() + config.prospector_hover_gap))
            }
            None => ships.get(owner).ok().map(|position| position.0),
        },
    }
}

/// Drones steer towards their goal ([`drone_goal`]), round the rocks and the megastructure in
/// their way, and hold there.
/// Each looks along the way it wants to go; if a rock is in the way, it tries ever wider
/// angles to either side, and takes the first clear one, on the side it is already moving
/// towards. With no way clear, it stops.
pub(crate) fn fly_drone_probes(
    config: Res<ProbeConfig>,
    spatial: SpatialQuery,
    obstacles: Query<(), Or<(With<Asteroid>, With<MegastructureSegment>)>>,
    rocks: Query<(&AsteroidShape, &Position), With<Asteroid>>,
    ships: Query<&Position, (With<Ship>, Without<ShipInactive>)>,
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
        match probe.kind {
            ProbeKind::Basic => continue,
            ProbeKind::Drone { .. } | ProbeKind::Prospector { .. } => {}
        }
        let velocity = forces.linear_velocity();
        let goal = drone_goal(
            &probe.kind,
            probe.owner,
            position.0,
            &rocks,
            &ships,
            &config,
        )
        .unwrap_or(position.0);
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
                            &|hit| obstacles.contains(hit),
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

/// Probes whose battery is flat or that were shot down are gone. A prospector with a flat
/// battery is a pickup from then on.
fn retire_probes(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<ProbeConfig>,
    pickup_config: Res<PickupConfig>,
    mut destroyed: MessageReader<Destroyed>,
    probes: Query<(Entity, &Probe, &Position, &LinearVelocity)>,
) {
    let shot: Vec<Entity> = destroyed.read().map(|event| event.entity).collect();
    for (entity, probe, position, velocity) in &probes {
        let flat = tick.0 >= probe.launched_tick + config.battery_ticks(&probe.kind) as u64;
        let is_shot = shot.contains(&entity);
        if !flat && !is_shot {
            continue;
        }
        commands.entity(entity).despawn();
        if let ProbeKind::Prospector { .. } = probe.kind
            && !is_shot
        {
            let pickup = Pickup::Item(ItemKind::Prospector);
            spawn_pickup(
                &mut commands,
                &pickup_config,
                pickup,
                position.0,
                velocity.0,
            );
        }
    }
}
