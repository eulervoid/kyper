//! Guard scouts (PLAN §9.4): small, fast, fragile drones that roam in from the arena edge
//! ahead of the squads, fly to the noises they hear, and **signal** the ships they see.
//!
//! A scout sees by the hazards' rule (PLAN §7.3, §9.2). When it sees a ship, it signals
//! for [`GuardScoutConfig::signal_ticks`]: a pulse that exposes it and makes a noise
//! ([`NoiseKind::GuardSignal`]). Only a finished signal enters the sighting into
//! [`GuardIntel`]; shooting the scout or breaking its line of sight before then stops it,
//! and nobody learns of the ship. It holds still relative to the ship while it signals, so
//! it doesn't lose it by moving. After reporting, it shadows the ship, closing in to
//! [`GuardScoutConfig::shadow_range`] but never backing off, and keeps reporting while it
//! sees it.
//!
//! What a scout does next is chosen by the authoritative instance; its flight is predicted
//! like a grappler's.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use rand::RngExt;
use serde::{Deserialize, Serialize};

use super::intel::{GuardContact, GuardIntel, IntelSource};
use super::{ARRIVAL_TRIES, GuardArrivals, GuardConfig, GuardShip, ZONE_CLEARANCE, roam_waypoint};
use crate::ai::{AiConfig, avoid_mine, steer_around_rocks};
use crate::arena::ArenaConfig;
use crate::asteroid::Asteroid;
use crate::concealment::Optics;
use crate::extraction_zone::{ExtractionZone, clear_of_zones};
use crate::health::{Destroyed, Health};
use crate::light::{Exposure, LightConfig, Observable, Sight};
use crate::match_loop::{MatchState, RunningMatch};
use crate::megastructure::MegastructureSegment;
use crate::mine::{Mine, MineConfig};
use crate::noise::{NoiseKind, Noises};
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive};
use crate::{SimTick, TICK_HZ};

/// A roaming scout this close (m) to its waypoint picks the next one.
const WAYPOINT_REACHED: f32 = 6.0;

/// Tuning of the Guard scouts. Starting values, to tune in play.
#[derive(Reflect, Debug, Clone)]
pub struct GuardScoutConfig {
    pub radius: f32,
    pub density: f32,
    /// A few cannon hits.
    pub max_health: f32,
    /// How far (m) it sees a ship in plain view (its `Optics`).
    pub sight_range: f32,
    /// Thrust cap (N), and how fast (1/s) it corrects its velocity towards the one it
    /// wants, before the cap.
    pub thrust_force: f32,
    pub steering_rate: f32,
    /// Speeds (m/s): sweeping inwards, flying to a noise, keeping up with a ship.
    pub roam_speed: f32,
    pub investigate_speed: f32,
    pub shadow_speed: f32,
    /// How far (m) a roaming scout sweeps before it picks the next heading inwards.
    pub roam_leg: f32,
    /// How fast (1/s) it slows down near where it is going: wanted speed per metre left.
    pub braking_rate: f32,
    /// How far (m) from a ship it shadows it closes in to; it holds still while it
    /// signals, and never backs off from a ship it only sees closer.
    pub shadow_range: f32,
    /// How long (ticks) it signals before the sighting reaches the Guards.
    pub signal_ticks: u32,
    /// How long (ticks) it looks round where it heard a noise or lost a ship.
    pub investigate_ticks: u32,
    /// Least time (ticks) between two scouts coming in, and from the loss of one to its
    /// replacement.
    pub arrival_interval_ticks: u32,
}

impl Default for GuardScoutConfig {
    fn default() -> Self {
        Self {
            radius: 0.5,
            density: 2.5,
            max_health: 25.0,
            sight_range: 60.0,
            thrust_force: 45.0,
            steering_rate: 4.0,
            roam_speed: 11.0,
            investigate_speed: 16.0,
            shadow_speed: 18.0,
            roam_leg: 50.0,
            braking_rate: 1.5,
            shadow_range: 32.0,
            signal_ticks: 96,
            investigate_ticks: 6 * TICK_HZ as u32,
            arrival_interval_ticks: 10 * TICK_HZ as u32,
        }
    }
}

/// A Guard scout, and what it is up to. Replicated, so every player sees it signal.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(Sight, Exposure, Observable, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub enum GuardScout {
    /// Nothing seen or heard: sweeping inwards, towards `waypoint`.
    Roaming { waypoint: Vec2 },
    /// Heard a noise, or lost the ship it watched: flies to `point` and looks round there
    /// until `until_tick`.
    Investigating { point: Vec2, until_tick: u64 },
    /// Sees `target` and signals; the sighting reaches the Guards at `done_tick`, unless
    /// the scout loses sight of it or is destroyed first.
    Signalling { target: Entity, done_tick: u64 },
    /// Reported `target`: follows it at a distance and reports it while it sees it.
    Shadowing { target: Entity },
}

impl GuardScout {
    /// The ship it signals about, if it signals.
    pub fn signalling(&self) -> Option<Entity> {
        match *self {
            GuardScout::Signalling { target, .. } => Some(target),
            GuardScout::Roaming { .. }
            | GuardScout::Investigating { .. }
            | GuardScout::Shadowing { .. } => None,
        }
    }
}

/// The target is an entity reference, which differs between server and client worlds.
impl MapEntities for GuardScout {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match self {
            GuardScout::Signalling { target, .. } | GuardScout::Shadowing { target } => {
                *target = mapper.get_mapped(*target);
            }
            GuardScout::Roaming { .. } | GuardScout::Investigating { .. } => {}
        }
    }
}

pub(super) fn set_optics(
    trigger: On<Add<GuardScout>>,
    config: Res<GuardConfig>,
    mut commands: Commands,
) {
    commands.entity(trigger.entity).insert(Optics {
        range: config.scout.sight_range,
    });
}

/// Physics of a scout. Network clients add this to replicated scouts.
pub fn guard_scout_physics(config: &GuardScoutConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::circle(config.radius),
        ColliderDensity(config.density),
    )
}

/// A scout at `position`, heading `inward` towards `waypoint`.
pub fn guard_scout_bundle(
    config: &GuardConfig,
    position: Vec2,
    inward: Dir2,
    waypoint: Vec2,
) -> impl Bundle + use<> {
    (
        Name::new("Guard scout"),
        GuardScout::Roaming { waypoint },
        guard_scout_physics(&config.scout),
        Health::new(config.scout.max_health),
        Position(position),
        Rotation::radians(Vec2::Y.angle_to(*inward)),
        LinearVelocity(*inward * config.warp_in_speed),
        Transform::from_translation(position.extend(0.0)),
    )
}

/// A new scout warps in at the edge while the alert's cap allows, one at a time, at least
/// [`GuardScoutConfig::arrival_interval_ticks`] apart.
#[allow(clippy::too_many_arguments)]
pub(super) fn bring_in_scouts(
    mut commands: Commands,
    tick: Res<SimTick>,
    running: Option<Res<RunningMatch>>,
    config: Res<GuardConfig>,
    arena: Res<ArenaConfig>,
    mut rng: ResMut<SimRng>,
    mut arrivals: ResMut<GuardArrivals>,
    spatial: SpatialQuery,
    scouts: Query<(), With<GuardScout>>,
    zones: Query<&ExtractionZone>,
) {
    let Some(alert) = running.and_then(|running| running.guard_alert(&config, tick.0)) else {
        return;
    };
    let cap = alert.stage(&config).map_or(0, |stage| stage.scouts);
    if scouts.iter().count() >= cap || tick.0 < arrivals.next_scout_tick {
        return;
    }
    arrivals.next_scout_tick = tick.0 + config.scout.arrival_interval_ticks as u64;
    // The first spot clear of rocks, or else the last one tried; never in an extraction zone.
    let probe = Collider::circle(2.0);
    let filter = SpatialQueryFilter::default();
    let mut position = Vec2::ZERO;
    let mut inward = Vec2::Y;
    for _ in 0..ARRIVAL_TRIES {
        let outward = Vec2::from_angle(rng.random_range(0.0..TAU));
        let candidate = outward * (arena.radius - config.edge_inset);
        if !clear_of_zones(zones.iter(), candidate, ZONE_CLEARANCE) {
            continue;
        }
        inward = -outward;
        position = candidate;
        if spatial
            .shape_intersections(&probe, position, 0.0, &filter)
            .is_empty()
        {
            break;
        }
    }
    let inward = Dir2::new(inward).unwrap_or(Dir2::Y);
    let waypoint = position + *inward * config.scout.roam_leg;
    commands.spawn(guard_scout_bundle(&config, position, inward, waypoint));
}

/// Scouts signal the nearest ship they see, report it once the signal is done and while
/// they shadow it, and otherwise fly to noises they hear or sweep inwards. Reads last
/// tick's `Sight`. Authoritative; clients get the state through replication.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn think_scouts(
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    light_config: Res<LightConfig>,
    arena: Res<ArenaConfig>,
    mut rng: ResMut<SimRng>,
    mut noises: ResMut<Noises>,
    mut intel: ResMut<GuardIntel>,
    mut scouts: Query<(Entity, &mut GuardScout, &Position, &Sight)>,
    ships: Query<
        (&Position, &LinearVelocity),
        (With<Ship>, Without<GuardShip>, Without<ShipInactive>),
    >,
    guards: Query<(), Or<(With<GuardShip>, With<GuardScout>)>>,
) {
    let scout_config = &config.scout;
    for (entity, mut scout, position, sight) in &mut scouts {
        let here = position.0;
        let sees = |ship: Entity| sight.visible.contains(&ship) && ships.contains(ship);
        let mut report = |ship: Entity| {
            if let Ok((ship_position, velocity)) = ships.get(ship) {
                intel.report(GuardContact {
                    ship,
                    position: ship_position.0,
                    velocity: velocity.0,
                    tick: tick.0,
                    source: IntelSource::Scouted { by: entity },
                });
            }
        };
        let investigate = |point: Vec2| GuardScout::Investigating {
            point,
            until_tick: tick.0 + scout_config.investigate_ticks as u64,
        };
        // Lost the ship it watched: look where it expects it, if it knows.
        let lost = |target: Entity| match sight.contact(target) {
            Some(contact) => investigate(contact.search_point(&light_config)),
            None => investigate(here),
        };

        let next = match *scout {
            GuardScout::Signalling { target, done_tick } => {
                if !sees(target) {
                    lost(target)
                } else if tick.0 >= done_tick {
                    report(target);
                    GuardScout::Shadowing { target }
                } else {
                    *scout
                }
            }
            GuardScout::Shadowing { target } => {
                if sees(target) {
                    report(target);
                    *scout
                } else {
                    lost(target)
                }
            }
            GuardScout::Roaming { .. } | GuardScout::Investigating { .. } => {
                let nearest = sight
                    .visible
                    .iter()
                    .filter_map(|&ship| Some((ship, ships.get(ship).ok()?.0.0.distance(here))))
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                // A fellow Guard's noise tells nothing.
                let heard = noises.heard_where(
                    entity,
                    here,
                    sight,
                    tick.0.saturating_sub(1)..tick.0,
                    |source| !guards.contains(source),
                );
                match (nearest, heard, *scout) {
                    (Some((target, _)), ..) => GuardScout::Signalling {
                        target,
                        done_tick: tick.0 + scout_config.signal_ticks as u64,
                    },
                    (None, Some(noise), _) => investigate(noise.position),
                    (None, None, GuardScout::Investigating { until_tick, .. })
                        if tick.0 >= until_tick =>
                    {
                        GuardScout::Roaming {
                            waypoint: roam_waypoint(
                                here,
                                Vec2::Y,
                                scout_config.roam_leg,
                                &arena,
                                &mut rng,
                            ),
                        }
                    }
                    (None, None, GuardScout::Roaming { waypoint })
                        if waypoint.distance(here) < WAYPOINT_REACHED =>
                    {
                        GuardScout::Roaming {
                            waypoint: roam_waypoint(
                                here,
                                Vec2::Y,
                                scout_config.roam_leg,
                                &arena,
                                &mut rng,
                            ),
                        }
                    }
                    (None, None, current) => current,
                }
            }
        };
        scout.set_if_neq(next);
        if let GuardScout::Signalling { .. } = next {
            noises.make(NoiseKind::GuardSignal, entity, here, *tick);
        }
    }
}

/// Scouts fly where their state says, round rocks and clear of the mines they see; a
/// signalling scout is exposed by its pulse. Runs on every role, because the state is
/// predicted.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(super) fn steer_scouts(
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    ai_config: Res<AiConfig>,
    mine_config: Res<MineConfig>,
    spatial: SpatialQuery,
    mut scouts: Query<(
        Entity,
        &GuardScout,
        &mut Exposure,
        &Position,
        &Sight,
        &ComputedMass,
        Forces,
    )>,
    ships: Query<(&Position, &LinearVelocity), (With<Ship>, Without<GuardScout>)>,
    mines: Query<&Position, (With<Mine>, Without<GuardScout>)>,
    obstacles: Query<(), Or<(With<Asteroid>, With<MegastructureSegment>)>>,
) {
    let scout_config = &config.scout;
    for (entity, scout, mut exposure, position, sight, mass, mut forces) in &mut scouts {
        let here = position.0;
        let velocity = forces.linear_velocity();
        // Towards `point`, slowing down to hover there.
        let towards = |point: Vec2, speed: f32| {
            let offset = point - here;
            offset.normalize_or_zero() * speed.min(offset.length() * scout_config.braking_rate)
        };
        let wanted = match *scout {
            GuardScout::Roaming { waypoint } => towards(waypoint, scout_config.roam_speed),
            GuardScout::Investigating { point, .. } => {
                towards(point, scout_config.investigate_speed)
            }
            GuardScout::Signalling { target, .. } => match ships.get(target) {
                // Hold still relative to the ship: moving could lose it before the end.
                Ok((_, ship_velocity)) => ship_velocity.0,
                Err(_) => Vec2::ZERO,
            },
            GuardScout::Shadowing { target } => match ships.get(target) {
                // Close in to its distance, on the side it is on, moving with the ship;
                // never back off from a ship it only sees up close (in shadow, in fog).
                Ok((ship_position, ship_velocity)) => {
                    let offset = here - ship_position.0;
                    let distance = offset.length().min(scout_config.shadow_range);
                    let station = ship_position.0 + offset.normalize_or(Vec2::Y) * distance;
                    ship_velocity.0 + towards(station, scout_config.shadow_speed)
                }
                Err(_) => Vec2::ZERO,
            },
        };
        if scout.signalling().is_some() {
            // The pulse gives it away.
            exposure.until_tick = tick.0 + 1;
        }

        let force_cap = scout_config.thrust_force.max(1e-3);
        let mut thrust = ((wanted - velocity) * scout_config.steering_rate * mass.value()
            / force_cap)
            .clamp_length_max(1.0);
        thrust = steer_around_rocks(&spatial, entity, here, velocity, thrust, |e| {
            obstacles.contains(e)
        });
        let keep_out = mine_config.trigger_radius + ai_config.mine_margin;
        for mine in sight.visible.iter().filter_map(|&e| mines.get(e).ok()) {
            thrust = avoid_mine(here, velocity, thrust, mine.0, keep_out);
        }
        forces.apply_force(thrust * force_cap);
    }
}

/// Scouts that were shot down break apart; another comes in after a while.
pub(super) fn destroy_scouts(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    mut arrivals: ResMut<GuardArrivals>,
    mut destroyed: MessageReader<Destroyed>,
    scouts: Query<(), With<GuardScout>>,
) {
    for event in destroyed.read() {
        if scouts.contains(event.entity) {
            commands.entity(event.entity).despawn();
            arrivals.next_scout_tick = arrivals
                .next_scout_tick
                .max(tick.0 + config.scout.arrival_interval_ticks as u64);
        }
    }
}
