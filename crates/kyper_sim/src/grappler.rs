//! Grappler drones: a hazard that drags ships into rocks with its own tractor beam
//! (PLAN §6.6).
//!
//! A grappler drifts until it sees an active ship within `acquire_range`, by the same rule
//! as ships (PLAN §7.3). It flies at the ship and, once within `latch_range`, fires its
//! beam at it. If it loses sight of the ship on the way, it flies, slower, to where it
//! expects it and hovers there for a while before it drifts again. It searches where it
//! hears a noise whose source it can't see the same way (PLAN §7.5). When the beam holds the ship, it reels in and thrusts towards the hazard or
//! rock nearest the ship, dragging the ship into it. When the beam breaks, or catches
//! something else, it backs off for a while before it looks again.
//!
//! The beam follows the ships' rules (PLAN §5), so the usual ways out work: shoot the drone
//! down, out-thrust it, or put a rock in the line of sight. Using the beam exposes it.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, ArenaPart};
use crate::asteroid::{Asteroid, AsteroidFieldConfig, AsteroidShape};
use crate::beam::{BeamInput, TractorBeam};
use crate::breakup::Breakable;
use crate::concealment::Optics;
use crate::extraction_zone::ExtractionZone;
use crate::health::{Destroyed, Health};
use crate::light::{Exposure, LightConfig, Observable, Sight};
use crate::match_loop::MatchState;
use crate::megastructure::MegastructureFootprint;
use crate::mine::{Harm, Mine, hazard_spots};
use crate::noise::Noises;
use crate::rng::SimRng;
use crate::salvage::Derelict;
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipInactive};
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct GrapplerConfig {
    /// Grapplers scattered at the start of a match.
    pub count: usize,
    pub radius: f32,
    pub density: f32,
    pub max_health: f32,
    /// A drifting grappler picks the nearest ship it sees within this distance (m).
    pub acquire_range: f32,
    /// A grappler sees a ship in plain view this far (m, its `Optics`): an approaching one
    /// keeps its target while it sees
    /// it, so until the target gets this far away or out of sight. Above `acquire_range`.
    pub sight_range: f32,
    /// It fires its beam once its target is this close (m).
    pub latch_range: f32,
    /// Speed (m/s) at which it closes in on its target.
    pub approach_speed: f32,
    /// Speed (m/s) at which it drags its catch towards a hazard.
    pub haul_speed: f32,
    /// It slows down to stop this far (m) short of the hazard, so the catch carries on
    /// into it and the drone doesn't.
    pub stop_distance: f32,
    /// How fast (1/s) it slows down near the hazard: wanted speed per metre left.
    pub braking_rate: f32,
    /// Speed (m/s) at which it backs off after its beam broke.
    pub retreat_speed: f32,
    /// Thrust cap (N). Below a ship's thrust, so a ship can out-thrust it.
    pub thrust_force: f32,
    /// How fast (1/s) it corrects its velocity towards the one it wants, before the cap.
    pub steering_rate: f32,
    /// How long (ticks) it backs off before it looks for a ship again.
    pub retreat_ticks: u32,
    /// Speed (m/s) at which it heads for where it lost its target. Slower than
    /// approaching, so a searching grappler reads as one.
    pub search_speed: f32,
    /// How long (ticks) it searches for a target it lost before it drifts again.
    pub search_ticks: u32,
}

impl Default for GrapplerConfig {
    fn default() -> Self {
        Self {
            count: 6,
            radius: 0.45,
            density: 875.0,
            max_health: 20.0,
            acquire_range: 30.0,
            sight_range: 45.0,
            latch_range: 15.0,
            approach_speed: 10.0,
            haul_speed: 12.0,
            stop_distance: 1.5,
            braking_rate: 1.5,
            retreat_speed: 6.0,
            thrust_force: 10_000.0,
            steering_rate: 4.0,
            retreat_ticks: 128,
            search_speed: 5.0,
            search_ticks: 256,
        }
    }
}

#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(TractorBeam, Sight, Exposure, Observable, Breakable = Breakable::Grappler, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub enum Grappler {
    /// Looking for a ship.
    Drifting,
    /// Flying at `target`; fires the beam at it once in `latch_range`.
    Approaching { target: Entity },
    /// Lost sight of its target: flies to `point`, where it expects it, and hovers there
    /// until `until_tick`, then drifts again.
    Searching { point: Vec2, until_tick: u64 },
    /// The beam holds `target`: reels in and drags it towards the nearest hazard.
    Reeling { target: Entity },
    /// The beam broke or caught something else: flies away from `target` until
    /// `until_tick`, then drifts again.
    Retreating { target: Entity, until_tick: u64 },
}

/// The target is an entity reference, which differs between server and client worlds.
impl MapEntities for Grappler {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match self {
            Grappler::Approaching { target }
            | Grappler::Reeling { target }
            | Grappler::Retreating { target, .. } => {
                *target = mapper.get_mapped(*target);
            }
            Grappler::Drifting | Grappler::Searching { .. } => {}
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<GrapplerConfig>()
        .register_type::<Grappler>()
        .init_resource::<GrapplerConfig>()
        .add_observer(set_optics)
        .add_systems(
            FixedUpdate,
            (choose_targets.run_if(is_authoritative), steer_grapplers)
                .chain()
                .in_set(SimSet::Hazards)
                .after(crate::seeker::steer_seekers),
        )
        .add_systems(
            FixedUpdate,
            destroy_grapplers
                .in_set(SimSet::Destruction)
                .run_if(is_authoritative),
        );
}

fn set_optics(trigger: On<Add<Grappler>>, config: Res<GrapplerConfig>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(Optics {
        range: config.sight_range,
    });
}

/// Physics of a grappler. Network clients add this to replicated grapplers.
pub fn grappler_physics(config: &GrapplerConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::circle(config.radius),
        ColliderDensity(config.density),
    )
}

pub fn grappler_bundle(config: &GrapplerConfig, position: Vec2) -> impl Bundle + use<> {
    (
        Name::new("Grappler"),
        Grappler::Drifting,
        grappler_physics(config),
        Health::new(config.max_health),
        Position(position),
        Rotation::IDENTITY,
        Transform::from_translation(position.extend(0.0)),
    )
}

/// Grapplers at random spots in the field, clear of the other hazards, the derelicts and
/// where the ships spawned.
/// Authoritative; runs last when a match starts, so the RNG sequence before it stays the
/// same.
pub(crate) fn scatter_grapplers(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<GrapplerConfig>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    asteroids: Query<(&Position, &AsteroidShape)>,
    footprint: Res<MegastructureFootprint>,
    zones: Query<&ExtractionZone>,
    taken: Query<&Position, Or<(With<Mine>, With<Seeker>, With<Derelict>)>>,
    ships: Query<&Position, With<Ship>>,
) {
    let taken: Vec<Vec2> = taken.iter().map(|position| position.0).collect();
    // The AI ships, which spawned before; players spawn round the origin.
    let ships: Vec<Vec2> = ships.iter().map(|position| position.0).collect();
    let spots = hazard_spots(
        &mut rng,
        &arena,
        ArenaPart::Field,
        &field,
        &asteroids,
        &footprint,
        &zones,
        Harm::Harmful { ships: &ships },
        &taken,
        config.count,
        config.radius,
        8.0,
    );
    for spot in spots {
        commands.spawn(grappler_bundle(&config, spot));
    }
}

/// Drifting and searching grapplers pick the nearest active ship they see in range;
/// approaching ones search for a target they no longer see. Without a target, they search
/// where they hear a noise they can't see the source of (PLAN §7.5). Reads last tick's `Sight`.
/// Authoritative; clients get the choice through replication.
fn choose_targets(
    tick: Res<SimTick>,
    config: Res<GrapplerConfig>,
    light_config: Res<LightConfig>,
    noises: Res<Noises>,
    mut grapplers: Query<(Entity, &mut Grappler, &Position, &Sight)>,
    ships: Query<&Position, (With<Ship>, Without<ShipInactive>)>,
) {
    for (entity, mut grappler, position, sight) in &mut grapplers {
        let heard = || {
            noises
                .heard_last_tick(entity, position.0, sight, *tick)
                .map(|noise| Grappler::Searching {
                    point: noise.position,
                    until_tick: tick.0 + config.search_ticks as u64,
                })
        };
        match *grappler {
            Grappler::Drifting | Grappler::Searching { .. } => {
                let nearest = sight
                    .visible
                    .iter()
                    .filter_map(|&ship| Some((ship, ships.get(ship).ok()?.0.distance(position.0))))
                    .filter(|&(_, distance)| distance <= config.acquire_range)
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((target, _)) = nearest {
                    *grappler = Grappler::Approaching { target };
                } else if let Some(search) = heard() {
                    *grappler = search;
                }
            }
            Grappler::Approaching { target } => {
                if !sight.visible.contains(&target) {
                    *grappler = match sight.contact(target) {
                        Some(contact) => Grappler::Searching {
                            point: contact.search_point(&light_config),
                            until_tick: tick.0 + config.search_ticks as u64,
                        },
                        None => heard().unwrap_or(Grappler::Drifting),
                    };
                }
            }
            Grappler::Reeling { .. } | Grappler::Retreating { .. } => {}
        }
    }
}

/// Moves grapplers on by last tick's beam state, then sets their beam input and thrust.
/// Runs on every role, because the `Grappler` state is predicted.
#[expect(clippy::type_complexity)]
pub(crate) fn steer_grapplers(
    tick: Res<SimTick>,
    config: Res<GrapplerConfig>,
    spatial: SpatialQuery,
    mut grapplers: Query<(
        Entity,
        &mut Grappler,
        &TractorBeam,
        &mut BeamInput,
        &mut Exposure,
        &Position,
        &ComputedMass,
        Forces,
    )>,
    ships: Query<
        (&Position, &LinearVelocity),
        (With<Ship>, Without<ShipInactive>, Without<Grappler>),
    >,
    hazards: Query<
        &Position,
        (
            Or<(With<Asteroid>, With<Mine>, With<Seeker>)>,
            Without<Grappler>,
        ),
    >,
) {
    for (entity, mut grappler, beam, mut beam_input, mut exposure, position, mass, mut forces) in
        &mut grapplers
    {
        let retreat = |target| Grappler::Retreating {
            target,
            until_tick: tick.0 + config.retreat_ticks as u64,
        };
        let next = match *grappler {
            Grappler::Drifting => Grappler::Drifting,
            Grappler::Approaching { target } => match *beam {
                TractorBeam::Attached { target: caught, .. } if caught == target => {
                    Grappler::Reeling { target }
                }
                TractorBeam::Attached { .. } | TractorBeam::Broken => retreat(target),
                TractorBeam::Idle | TractorBeam::Searching { .. } => {
                    Grappler::Approaching { target }
                }
            },
            Grappler::Reeling { target } => match *beam {
                TractorBeam::Attached { target: caught, .. }
                    if caught == target && ships.contains(target) =>
                {
                    Grappler::Reeling { target }
                }
                TractorBeam::Idle
                | TractorBeam::Searching { .. }
                | TractorBeam::Attached { .. }
                | TractorBeam::Broken => retreat(target),
            },
            Grappler::Retreating { until_tick, .. } | Grappler::Searching { until_tick, .. }
                if tick.0 >= until_tick =>
            {
                Grappler::Drifting
            }
            retreating @ Grappler::Retreating { .. } => retreating,
            searching @ Grappler::Searching { .. } => searching,
        };
        grappler.set_if_neq(next);

        let steer = |wanted: Vec2| {
            let force = (wanted - forces.linear_velocity()) * config.steering_rate * mass.value();
            force.clamp_length_max(config.thrust_force)
        };
        let ship = |target| {
            ships
                .get(target)
                .ok()
                .map(|(ship_position, velocity)| (ship_position.0, velocity.0))
        };
        let (wanted_input, force) = match next {
            Grappler::Drifting => (BeamInput::Off, Vec2::ZERO),
            Grappler::Searching { point, .. } => {
                // Slow down on arrival and hover there.
                let offset = point - position.0;
                let speed = config
                    .search_speed
                    .min(offset.length() * config.braking_rate);
                (BeamInput::Off, steer(offset.normalize_or_zero() * speed))
            }
            Grappler::Approaching { target } => match ship(target) {
                Some((ship_position, ship_velocity)) => {
                    let offset = ship_position - position.0;
                    let towards = offset.normalize_or_zero();
                    let input = if offset.length() <= config.latch_range {
                        BeamInput::On {
                            direction: towards,
                            reel: 0.0,
                        }
                    } else {
                        BeamInput::Off
                    };
                    (
                        input,
                        steer(ship_velocity + towards * config.approach_speed),
                    )
                }
                None => (BeamInput::Off, Vec2::ZERO),
            },
            Grappler::Reeling { target } => match ship(target) {
                Some((ship_position, _)) => {
                    let input = BeamInput::On {
                        direction: (ship_position - position.0).normalize_or_zero(),
                        reel: 1.0,
                    };
                    let nearest_hazard = hazards.iter().map(|hazard| hazard.0).min_by(|a, b| {
                        a.distance_squared(ship_position)
                            .total_cmp(&b.distance_squared(ship_position))
                    });
                    let haul = nearest_hazard.map_or(Vec2::ZERO, |hazard| {
                        // Room left before the drone itself hits something on the way.
                        let offset = hazard - position.0;
                        let filter = SpatialQueryFilter::from_excluded_entities([entity, target]);
                        let room = Dir2::new(offset)
                            .ok()
                            .and_then(|direction| {
                                spatial.cast_ray(
                                    position.0,
                                    direction,
                                    offset.length(),
                                    true,
                                    &filter,
                                )
                            })
                            .map_or(offset.length(), |hit| hit.distance);
                        let speed = config
                            .haul_speed
                            .min((room - config.stop_distance).max(0.0) * config.braking_rate);
                        steer(offset.normalize_or_zero() * speed)
                    });
                    (input, haul)
                }
                None => (BeamInput::Off, Vec2::ZERO),
            },
            Grappler::Retreating { target, .. } => match ship(target) {
                Some((ship_position, _)) => {
                    let away = (position.0 - ship_position).normalize_or_zero();
                    (BeamInput::Off, steer(away * config.retreat_speed))
                }
                None => (BeamInput::Off, Vec2::ZERO),
            },
        };
        beam_input.set_if_neq(wanted_input);
        if wanted_input != BeamInput::Off {
            // The beam gives it away.
            exposure.until_tick = tick.0 + 1;
        }
        forces.apply_force(force);
    }
}

/// Grapplers that were shot down break apart.
fn destroy_grapplers(
    mut commands: Commands,
    mut destroyed: MessageReader<Destroyed>,
    grapplers: Query<(), With<Grappler>>,
) {
    for event in destroyed.read() {
        if grapplers.contains(event.entity) {
            commands.entity(event.entity).despawn();
        }
    }
}
