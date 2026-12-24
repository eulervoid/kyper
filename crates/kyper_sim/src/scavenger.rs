//! Scavengers: drones that steal unattended loot and tow it home to their nest (PLAN §6.6).
//!
//! A [`Nest`] is a stationary, shootable body that keeps a store of crystals. Shooting it
//! open spills the store as pickups, so following a drone home is a raid worth doing.
//!
//! Its [`Scavenger`] drones wait by the nest until loot turns up within `forage_range` of
//! it: a canister (welded on or loose) or a crystal pickup that no beam holds and no other
//! drone is after. A drone flies at it, latches on with its own tractor beam (PLAN §5),
//! reels it in and tows it home. At the nest the load goes into the store and the drone
//! waits again. It lets go as soon as another beam grabs its load, so a ship can beam the
//! load away mid-tow, or shoot the drone. Drones don't attack ships.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, ArenaPart};
use crate::asteroid::{AsteroidFieldConfig, AsteroidShape};
use crate::beam::{BeamInput, TractorBeam};
use crate::breakup::Breakable;
use crate::canister::Canister;
use crate::crystal::{CrystalConfig, Spill, spawn_crystal_pickups};
use crate::crystal::{CrystalKind, Crystals};
use crate::extraction_zone::ExtractionZone;
use crate::grappler::Grappler;
use crate::health::{Destroyed, Health};
use crate::light::{Exposure, Observable};
use crate::match_loop::MatchState;
use crate::megastructure::MegastructureFootprint;
use crate::mine::{Harm, Mine, hazard_spots};
use crate::pickup::{Pickup, PickupConfig};
use crate::rng::SimRng;
use crate::salvage::Derelict;
use crate::seeker::Seeker;
use crate::transport::loot_crystals;
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ScavengerConfig {
    /// Nests placed at the start of a match.
    pub nest_count: usize,
    pub nest_radius: f32,
    pub nest_max_health: f32,
    /// Crystals in a nest's store when the match starts.
    pub nest_start_units: u32,
    /// Drones per nest.
    pub drones_per_nest: usize,
    pub radius: f32,
    pub density: f32,
    pub max_health: f32,
    /// Drones go after loot within this distance (m) of their nest.
    pub forage_range: f32,
    /// A waiting drone keeps within this distance (m) of its nest.
    pub wait_range: f32,
    /// It fires its beam once its loot is this close (m) and nothing is in the way.
    pub latch_range: f32,
    /// Speed (m/s) at which it flies to the loot.
    pub approach_speed: f32,
    /// Speed (m/s) at which it tows the loot home.
    pub tow_speed: f32,
    /// The load goes into the store once the drone is this close (m) to the nest's centre.
    pub deliver_range: f32,
    /// How fast (1/s) it slows down when arriving: wanted speed per metre left.
    pub braking_rate: f32,
    /// Thrust cap (N). Above a canister's weld strength, so a drone can pull one off its rock.
    pub thrust_force: f32,
    /// How fast (1/s) it corrects its velocity towards the one it wants, before the cap.
    pub steering_rate: f32,
}

impl Default for ScavengerConfig {
    fn default() -> Self {
        Self {
            nest_count: 2,
            nest_radius: 1.6,
            nest_max_health: 150.0,
            nest_start_units: 20,
            drones_per_nest: 3,
            radius: 0.5,
            density: 750.0,
            max_health: 20.0,
            forage_range: 60.0,
            wait_range: 5.0,
            latch_range: 10.0,
            approach_speed: 9.0,
            tow_speed: 7.0,
            deliver_range: 4.5,
            braking_rate: 1.5,
            thrust_force: 20_000.0,
            steering_rate: 6.0,
        }
    }
}

/// Where scavengers bring their loot. Destroying it spills the store.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(Observable, Breakable = Breakable::Nest, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Nest {
    /// Crystals in store.
    pub crystals: Crystals,
}

#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(TractorBeam, Exposure, Observable, Breakable = Breakable::Scavenger, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Scavenger {
    /// Its nest. Without one (shot down), the drone just waits where it is.
    pub nest: Entity,
    pub task: ScavengerTask,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum ScavengerTask {
    /// By the nest, waiting for loot.
    Waiting,
    /// Flying at `loot`; fires the beam at it once in `latch_range`.
    Fetching { loot: Entity },
    /// The beam holds `loot`: reels it in and tows it home.
    Towing { loot: Entity },
}

impl ScavengerTask {
    pub fn loot(self) -> Option<Entity> {
        match self {
            ScavengerTask::Waiting => None,
            ScavengerTask::Fetching { loot } | ScavengerTask::Towing { loot } => Some(loot),
        }
    }
}

/// The nest and loot are entity references, which differ between server and client worlds.
impl MapEntities for Scavenger {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        self.nest = mapper.get_mapped(self.nest);
        match &mut self.task {
            ScavengerTask::Fetching { loot } | ScavengerTask::Towing { loot } => {
                *loot = mapper.get_mapped(*loot)
            }
            ScavengerTask::Waiting => {}
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ScavengerConfig>()
        .register_type::<Nest>()
        .register_type::<Scavenger>()
        .init_resource::<ScavengerConfig>()
        .add_systems(
            FixedUpdate,
            (choose_loot.run_if(is_authoritative), steer_scavengers)
                .chain()
                .in_set(SimSet::Hazards)
                .after(crate::grappler::steer_grapplers),
        )
        .add_systems(
            FixedUpdate,
            (
                (destroy_scavengers, burst_destroyed_nests)
                    .chain()
                    .in_set(SimSet::Destruction)
                    // Both draw from `SimRng`.
                    .after(crate::ship::respawn_ships),
                deliver_loot
                    .in_set(SimSet::Gameplay)
                    .after(crate::docking::carry_callers),
            )
                .run_if(is_authoritative),
        );
}

/// Physics of a nest. Network clients add this to replicated nests.
pub fn nest_physics(config: &ScavengerConfig) -> impl Bundle + use<> {
    (RigidBody::Static, Collider::circle(config.nest_radius))
}

pub fn nest_bundle(config: &ScavengerConfig, position: Vec2) -> impl Bundle + use<> {
    (
        Name::new("Nest"),
        Nest {
            crystals: Crystals::of(CrystalKind::Common, config.nest_start_units),
        },
        nest_physics(config),
        Health::new(config.nest_max_health),
        Position(position),
        Rotation::IDENTITY,
        Transform::from_translation(position.extend(0.0)),
    )
}

/// Physics of a scavenger. Network clients add this to replicated scavengers.
pub fn scavenger_physics(config: &ScavengerConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::circle(config.radius),
        ColliderDensity(config.density),
    )
}

pub fn scavenger_bundle(
    config: &ScavengerConfig,
    nest: Entity,
    position: Vec2,
) -> impl Bundle + use<> {
    (
        Name::new("Scavenger"),
        Scavenger {
            nest,
            task: ScavengerTask::Waiting,
        },
        scavenger_physics(config),
        Health::new(config.max_health),
        Position(position),
        Rotation::IDENTITY,
        Transform::from_translation(position.extend(0.0)),
    )
}

/// Nests at random spots in the field, clear of the other hazards and the derelicts, each
/// with its drones around it. Authoritative; runs last when a match starts, so the RNG
/// sequence before it stays the same.
#[expect(clippy::type_complexity)]
pub(crate) fn place_nests(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<ScavengerConfig>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    asteroids: Query<(&Position, &AsteroidShape)>,
    footprint: Res<MegastructureFootprint>,
    zones: Query<&ExtractionZone>,
    taken: Query<&Position, Or<(With<Mine>, With<Seeker>, With<Grappler>, With<Derelict>)>>,
) {
    let taken: Vec<Vec2> = taken.iter().map(|position| position.0).collect();
    let spots = hazard_spots(
        &mut rng,
        &arena,
        ArenaPart::Field,
        &field,
        &asteroids,
        &footprint,
        &zones,
        Harm::Harmless,
        &taken,
        config.nest_count,
        config.nest_radius,
        30.0,
    );
    for spot in spots {
        let nest = commands.spawn(nest_bundle(&config, spot)).id();
        for index in 0..config.drones_per_nest {
            let angle = index as f32 / config.drones_per_nest as f32 * std::f32::consts::TAU;
            let position = spot + Vec2::from_angle(angle) * (config.nest_radius + 2.0);
            commands.spawn(scavenger_bundle(&config, nest, position));
        }
    }
}

/// Waiting drones pick the loot nearest to them within `forage_range` of their nest that
/// no beam holds and no other drone is after. Authoritative; clients get the choice
/// through replication.
fn choose_loot(
    config: Res<ScavengerConfig>,
    mut scavengers: Query<(Entity, &mut Scavenger, &Position)>,
    nests: Query<&Position, With<Nest>>,
    holders: Query<(Entity, &TractorBeam)>,
    canisters: Query<(Entity, &Position), With<Canister>>,
    pickups: Query<(Entity, &Pickup, &Position)>,
) {
    let mut claimed: Vec<Entity> = scavengers
        .iter()
        .filter_map(|(_, scavenger, _)| scavenger.task.loot())
        .collect();
    claimed.extend(holders.iter().filter_map(|(_, beam)| match *beam {
        TractorBeam::Attached { target, .. } => Some(target),
        TractorBeam::Idle | TractorBeam::Searching { .. } | TractorBeam::Broken => None,
    }));
    let loot: Vec<(Entity, Vec2)> = canisters
        .iter()
        .map(|(entity, position)| (entity, position.0))
        .chain(
            pickups
                .iter()
                .filter_map(|(entity, pickup, position)| match pickup {
                    Pickup::Crystals { .. } => Some((entity, position.0)),
                    Pickup::Item(_)
                    | Pickup::Weapon(_)
                    | Pickup::Module(_)
                    | Pickup::DamagedPart(_)
                    | Pickup::Valuable(_)
                    | Pickup::Material(_) => None,
                }),
        )
        .collect();

    for (_, mut scavenger, position) in &mut scavengers {
        let ScavengerTask::Waiting = scavenger.task else {
            continue;
        };
        let Ok(nest) = nests.get(scavenger.nest) else {
            continue;
        };
        let nearest = loot
            .iter()
            .filter(|(entity, loot_position)| {
                !claimed.contains(entity) && loot_position.distance(nest.0) <= config.forage_range
            })
            .min_by(|a, b| {
                a.1.distance_squared(position.0)
                    .total_cmp(&b.1.distance_squared(position.0))
            });
        if let Some(&(loot, _)) = nearest {
            claimed.push(loot);
            scavenger.task = ScavengerTask::Fetching { loot };
        }
    }
}

/// Moves drones on by last tick's beam state, then sets their beam input and thrust. Runs
/// on every role, because the `Scavenger` state is predicted.
#[expect(clippy::type_complexity)]
pub(crate) fn steer_scavengers(
    tick: Res<SimTick>,
    config: Res<ScavengerConfig>,
    spatial: SpatialQuery,
    mut scavengers: Query<(
        Entity,
        &mut Scavenger,
        &TractorBeam,
        &mut BeamInput,
        &mut Exposure,
        &Position,
        &ComputedMass,
        Forces,
    )>,
    holders: Query<(Entity, &TractorBeam)>,
    nests: Query<&Position, (With<Nest>, Without<Scavenger>)>,
    loot: Query<
        (&Position, &LinearVelocity),
        (Or<(With<Canister>, With<Pickup>)>, Without<Scavenger>),
    >,
) {
    // Whose beams hold what, from last tick.
    let attached: Vec<(Entity, Entity)> = holders
        .iter()
        .filter_map(|(holder, beam)| match *beam {
            TractorBeam::Attached { target, .. } => Some((holder, target)),
            TractorBeam::Idle | TractorBeam::Searching { .. } | TractorBeam::Broken => None,
        })
        .collect();
    for (entity, mut scavenger, beam, mut beam_input, mut exposure, position, mass, mut forces) in
        &mut scavengers
    {
        let grabbed_by_another = |loot| {
            attached
                .iter()
                .any(|&(holder, target)| target == loot && holder != entity)
        };
        let holds = |loot| matches!(*beam, TractorBeam::Attached { target, .. } if target == loot);
        let next = match scavenger.task {
            ScavengerTask::Waiting => ScavengerTask::Waiting,
            ScavengerTask::Fetching { loot: wanted } => match *beam {
                _ if !loot.contains(wanted) || grabbed_by_another(wanted) => ScavengerTask::Waiting,
                TractorBeam::Attached { target, .. } if target == wanted => {
                    ScavengerTask::Towing { loot: wanted }
                }
                // Caught something else.
                TractorBeam::Attached { .. } | TractorBeam::Broken => ScavengerTask::Waiting,
                TractorBeam::Idle | TractorBeam::Searching { .. } => {
                    ScavengerTask::Fetching { loot: wanted }
                }
            },
            ScavengerTask::Towing { loot: towed } => {
                if holds(towed) && loot.contains(towed) && !grabbed_by_another(towed) {
                    ScavengerTask::Towing { loot: towed }
                } else {
                    ScavengerTask::Waiting
                }
            }
        };
        if scavenger.task != next {
            scavenger.task = next;
        }

        let steer = |wanted: Vec2| {
            let force = (wanted - forces.linear_velocity()) * config.steering_rate * mass.value();
            force.clamp_length_max(config.thrust_force)
        };
        // Velocity that flies to `target` at up to `speed` and stops `short` of it.
        let arrive = |target: Vec2, speed: f32, short: f32| {
            let offset = target - position.0;
            let speed = speed.min((offset.length() - short).max(0.0) * config.braking_rate);
            offset.normalize_or_zero() * speed
        };
        let nest = nests.get(scavenger.nest).ok().map(|nest| nest.0);
        let (wanted_input, force) = match next {
            ScavengerTask::Waiting => {
                let wanted = nest.map_or(Vec2::ZERO, |nest| {
                    arrive(nest, config.approach_speed, config.wait_range)
                });
                (BeamInput::Off, steer(wanted))
            }
            ScavengerTask::Fetching { loot: wanted } => match loot.get(wanted) {
                Ok((loot_position, loot_velocity)) => {
                    let offset = loot_position.0 - position.0;
                    let direction = offset.normalize_or_zero();
                    // Only fire when the loot is the first thing along the beam.
                    let in_sight = || {
                        let filter = SpatialQueryFilter::from_excluded_entities([entity]);
                        Dir2::new(offset)
                            .ok()
                            .and_then(|ray| {
                                spatial.cast_ray(position.0, ray, offset.length(), true, &filter)
                            })
                            .is_some_and(|hit| hit.entity == wanted)
                    };
                    let input = if offset.length() <= config.latch_range && in_sight() {
                        BeamInput::On {
                            direction,
                            reel: 0.0,
                        }
                    } else {
                        BeamInput::Off
                    };
                    let wanted_velocity = loot_velocity.0
                        + arrive(
                            loot_position.0,
                            config.approach_speed,
                            config.latch_range * 0.5,
                        );
                    (input, steer(wanted_velocity))
                }
                Err(_) => (BeamInput::Off, Vec2::ZERO),
            },
            ScavengerTask::Towing { loot: towed } => match loot.get(towed) {
                Ok((loot_position, _)) => {
                    let input = BeamInput::On {
                        direction: (loot_position.0 - position.0).normalize_or_zero(),
                        reel: 1.0,
                    };
                    let wanted = nest.map_or(Vec2::ZERO, |nest| {
                        arrive(nest, config.tow_speed, config.deliver_range * 0.5)
                    });
                    (input, steer(wanted))
                }
                Err(_) => (BeamInput::Off, Vec2::ZERO),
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

/// A drone towing loot within `deliver_range` of its nest puts it in the store.
fn deliver_loot(
    mut commands: Commands,
    config: Res<ScavengerConfig>,
    mut scavengers: Query<(&mut Scavenger, &TractorBeam, &Position)>,
    mut nests: Query<(&mut Nest, &Position)>,
    canisters: Query<&Canister>,
    pickups: Query<&Pickup>,
) {
    for (mut scavenger, beam, position) in &mut scavengers {
        let ScavengerTask::Towing { loot } = scavenger.task else {
            continue;
        };
        let TractorBeam::Attached { target, .. } = *beam else {
            continue;
        };
        let Ok((mut nest, nest_position)) = nests.get_mut(scavenger.nest) else {
            continue;
        };
        if target != loot || position.0.distance(nest_position.0) > config.deliver_range {
            continue;
        }
        // The beam still points at loot that went earlier this tick: shot open, collected
        // or docked. `steer_scavengers` lets go of it next tick.
        if !canisters.contains(loot) && !pickups.contains(loot) {
            continue;
        }
        nest.crystals.add(loot_crystals(loot, &canisters, &pickups));
        commands.entity(loot).despawn();
        scavenger.task = ScavengerTask::Waiting;
    }
}

/// Drones that were shot down break apart.
fn destroy_scavengers(
    mut commands: Commands,
    mut destroyed: MessageReader<Destroyed>,
    scavengers: Query<(), With<Scavenger>>,
) {
    for event in destroyed.read() {
        if scavengers.contains(event.entity) {
            commands.entity(event.entity).despawn();
        }
    }
}

/// A nest shot open spills its store.
fn burst_destroyed_nests(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    crystal_config: Res<CrystalConfig>,
    mut destroyed: MessageReader<Destroyed>,
    nests: Query<(&Nest, &Position)>,
) {
    for event in destroyed.read() {
        let Ok((nest, position)) = nests.get(event.entity) else {
            continue;
        };
        spawn_crystal_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &crystal_config,
            Spill {
                crystals: nest.crystals,
                origin: position.0,
                velocity: Vec2::ZERO,
                direction: Vec2::ZERO,
            },
        );
        commands.entity(event.entity).despawn();
    }
}
