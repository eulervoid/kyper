//! Tugs: small drones that fetch things from around their home and tow them there with a
//! tractor beam of their own (PLAN §5).
//!
//! Three kinds share all of it but what they are after ([`choose_loot`]) and what becomes of it
//! at home:
//! - A **scavenger** steals unattended loot for its nest ([`crate::scavenger`]).
//! - A **machine collector** brings a canister depot or a synthesizer the canisters its owner's
//!   machines pushed out ([`crate::mooring`]).
//! - A **ship collector** flies with the ship that launched it and brings it loose things
//!   ([`crate::ship_collector`]).
//!
//! A tug waits at home until something it wants turns up that no beam holds and no other tug
//! is after. It flies there round what is in the way, latches on with its beam, reels the loot
//! in and tows it home. It gives up on what it can't bring home in time or loses to a broken
//! beam ([`OutOfReach`]). It lets go as soon as another beam grabs its load, so a ship can beam
//! the load away mid-tow, or shoot the tug. Tugs don't attack ships.

use avian2d::prelude::*;
use bevy::{
    ecs::{
        entity::{EntityHashSet, MapEntities},
        system::SystemParam,
    },
    prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::beam::{BeamInput, TractorBeam};
use crate::breakup::{Breakable, spawn_breakup};
use crate::canister::{Canister, Custody};
use crate::detour::clear_direction;
use crate::health::{Destroyed, Health};
use crate::light::{Exposure, Observable};
use crate::machine::Machine;
use crate::match_loop::MatchState;
use crate::mooring::{MooringMachines, MooringsByKind, berths_taken};
use crate::obstacle::IsObstacle;
use crate::pickup::Pickup;
use crate::scavenger::{Nest, ScavengerConfig};
use crate::ship::{Ship, ShipInactive};
use crate::ship_collector::{LooseThings, ShipCollectorConfig};
use crate::ship_stats::ShipStats;
use crate::synthesizer::{Synthesizer, SynthesizerConfig, substances_in_berths};
use crate::transport::{Transport, TransportConfig, nearest_collecting_transport};
use crate::{SimRole, SimSet, SimTick, is_authoritative};

/// How tugs are built and fly, whichever kind they are.
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct TugConfig {
    pub radius: f32,
    pub density: f32,
    pub max_health: f32,
    /// It fires its beam once its loot is this close (m) and nothing is in the way.
    pub latch_range: f32,
    /// Speed (m/s) at which it flies to the loot.
    pub approach_speed: f32,
    /// Speed (m/s) at which it tows the loot home.
    pub tow_speed: f32,
    /// How fast (1/s) it slows down when arriving: wanted speed per metre left.
    pub braking_rate: f32,
    /// Thrust cap (N).
    pub thrust_force: f32,
    /// How fast (1/s) it corrects its velocity towards the one it wants, before the cap.
    pub steering_rate: f32,
    /// Gap (m) it keeps to what it flies round, and the load it tows to it.
    pub clearance: f32,
    pub tow_clearance: f32,
    /// How far (s) ahead it looks for what is in its way.
    pub lookahead_secs: f32,
    /// It gives up on loot it hasn't caught after this long (ticks), or hasn't brought home
    /// after this much longer.
    pub fetch_ticks: u32,
    pub tow_ticks: u32,
    /// How long (ticks) all tugs then leave it alone.
    pub out_of_reach_ticks: u32,
}

impl Default for TugConfig {
    fn default() -> Self {
        Self {
            radius: 0.5,
            density: 750.0,
            max_health: 20.0,
            latch_range: 6.0,
            approach_speed: 9.0,
            tow_speed: 7.0,
            braking_rate: 1.5,
            thrust_force: 20_000.0,
            steering_rate: 6.0,
            clearance: 0.4,
            tow_clearance: 0.9,
            lookahead_secs: 0.8,
            fetch_ticks: 64 * 20,
            tow_ticks: 64 * 30,
            out_of_reach_ticks: 64 * 20,
        }
    }
}

#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(TractorBeam, Exposure, Observable, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Tug {
    pub kind: TugKind,
    /// Its nest, its machine or its ship. Without one, it just waits where it is.
    pub home: Entity,
    pub task: TugTask,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TugKind {
    Scavenger,
    /// Waits on this perch of its machine ([`Moorings::perch`](crate::mooring::Moorings::perch)).
    MachineCollector {
        perch: u8,
    },
    /// Fetches things until `return_tick`, then comes back to its ship and switches off.
    ShipCollector {
        return_tick: u64,
    },
}

impl Tug {
    /// Whether it is the collector drone that `ship` launched.
    pub fn is_collector_of(&self, ship: Entity) -> bool {
        match self.kind {
            TugKind::ShipCollector { .. } => self.home == ship,
            TugKind::Scavenger | TugKind::MachineCollector { .. } => false,
        }
    }
}

impl TugKind {
    fn breakable(self) -> Breakable {
        match self {
            TugKind::Scavenger => Breakable::Scavenger,
            TugKind::MachineCollector { .. } | TugKind::ShipCollector { .. } => {
                Breakable::Collector
            }
        }
    }
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum TugTask {
    /// At home, waiting for loot.
    Waiting,
    /// Flying at `loot`; fires the beam at it once in `latch_range`. Gives up at `until_tick`.
    Fetching { loot: Entity, until_tick: u64 },
    /// The beam holds `loot`: reels it in and tows it home. Gives up at `until_tick`.
    Towing { loot: Entity, until_tick: u64 },
}

impl TugTask {
    pub fn loot(self) -> Option<Entity> {
        match self {
            TugTask::Waiting => None,
            TugTask::Fetching { loot, .. } | TugTask::Towing { loot, .. } => Some(loot),
        }
    }

    /// What it tows.
    pub fn load(self) -> Option<Entity> {
        match self {
            TugTask::Towing { loot, .. } => Some(loot),
            TugTask::Waiting | TugTask::Fetching { .. } => None,
        }
    }
}

/// The home and loot are entity references, which differ between server and client worlds.
impl MapEntities for Tug {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        self.home = mapper.get_mapped(self.home);
        match &mut self.task {
            TugTask::Fetching { loot, .. } | TugTask::Towing { loot, .. } => {
                *loot = mapper.get_mapped(*loot)
            }
            TugTask::Waiting => {}
        }
    }
}

/// On loot a tug gave up on: no tug goes after it until then. Only on the authority.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct OutOfReach {
    until_tick: u64,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<TugConfig>()
        .register_type::<Tug>()
        .init_resource::<TugConfig>()
        .add_systems(
            FixedUpdate,
            (
                (choose_loot.run_if(is_authoritative), steer_tugs)
                    .chain()
                    .in_set(SimSet::Hazards)
                    .after(crate::grappler::steer_grapplers),
                destroy_tugs
                    .in_set(SimSet::Destruction)
                    .after(crate::ai::start_next_runs)
                    .run_if(is_authoritative),
            ),
        );
}

/// Physics of a tug. Network clients add this to replicated tugs.
pub fn tug_physics(config: &TugConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::circle(config.radius),
        ColliderDensity(config.density),
    )
}

pub fn tug_bundle(
    config: &TugConfig,
    kind: TugKind,
    home: Entity,
    position: Vec2,
) -> impl Bundle + use<> {
    let name = match kind {
        TugKind::Scavenger => "Scavenger",
        TugKind::MachineCollector { .. } | TugKind::ShipCollector { .. } => "Collector",
    };
    (
        Name::new(name),
        Tug {
            kind,
            home,
            task: TugTask::Waiting,
        },
        kind.breakable(),
        tug_physics(config),
        Health::new(config.max_health),
        Position(position),
        Rotation::IDENTITY,
        Transform::from_translation(position.extend(0.0)),
    )
}

/// Waiting tugs pick the loot nearest to them, of what their kind is after near its home, that
/// no beam holds and no other tug is after. Authoritative; clients get the choice through
/// replication.
/// - Scavengers take canisters, whoever's they are, but not moored ones, and
///   substance pickups.
/// - Machine collectors take canisters with substances that their owner's machines pushed out, as many
///   as their machine has berths for, but none that a transport is taking aboard, and for a
///   synthesizer only those it has a use for.
/// - Ship collectors take the pickups that fit in the hold, the most valuable first
///   ([`LooseThings::best_for`]).
#[expect(clippy::too_many_arguments)]
pub(crate) fn choose_loot(
    tick: Res<SimTick>,
    config: Res<TugConfig>,
    scavenger_config: Res<ScavengerConfig>,
    synthesizer_config: Res<SynthesizerConfig>,
    moorings: MooringsByKind,
    transport_config: Res<TransportConfig>,
    mut tugs: Query<(Entity, &mut Tug, &Position)>,
    nests: Query<&Position, With<Nest>>,
    machines: Query<(&Machine, &Position, Option<&Synthesizer>)>,
    transports: Query<(Entity, &Transport, &Position, &Rotation, &LinearVelocity)>,
    holders: Query<&TractorBeam>,
    canisters: Query<(Entity, &Canister, &Position)>,
    pickups: Query<(Entity, &Pickup, &Position)>,
    out_of_reach: Query<&OutOfReach>,
    loose_things: LooseThings,
) {
    if !tugs.iter().any(|(_, tug, _)| tug.task == TugTask::Waiting) {
        return;
    }
    let mut claimed: EntityHashSet = tugs
        .iter()
        .filter_map(|(_, tug, _)| tug.task.loot())
        .collect();
    claimed.extend(holders.iter().filter_map(TractorBeam::target));
    let boards_transport = |position: Vec2| {
        nearest_collecting_transport(
            transports.iter(),
            &transport_config,
            position,
            transport_config.canister_pull_range,
        )
        .is_some()
    };

    let waiting: Vec<Entity> = tugs
        .iter()
        .filter(|(_, tug, _)| tug.task == TugTask::Waiting)
        .map(|(entity, ..)| entity)
        .collect();
    for entity in waiting {
        let Ok((_, &tug, &Position(here))) = tugs.get(entity) else {
            continue;
        };
        let is_free = |loot: Entity| {
            !claimed.contains(&loot)
                && !out_of_reach
                    .get(loot)
                    .is_ok_and(|given_up| tick.0 < given_up.until_tick)
        };
        let nearest = |loot: &mut dyn Iterator<Item = (Entity, Vec2)>| {
            loot.filter(|&(entity, _)| is_free(entity)).min_by(|a, b| {
                a.1.distance_squared(here)
                    .total_cmp(&b.1.distance_squared(here))
            })
        };
        let chosen = match tug.kind {
            TugKind::Scavenger => {
                let Ok(nest) = nests.get(tug.home) else {
                    continue;
                };
                let loose = canisters
                    .iter()
                    .filter(|(_, canister, _)| canister.custody.berth().is_none())
                    .map(|(entity, _, position)| (entity, position.0));
                let substances =
                    pickups
                        .iter()
                        .filter_map(|(entity, pickup, position)| match pickup {
                            Pickup::Substances { .. } => Some((entity, position.0)),
                            Pickup::Item(_)
                            | Pickup::Weapon(_)
                            | Pickup::Module(_)
                            | Pickup::DamagedPart(_)
                            | Pickup::Material(_)
                            | Pickup::Valuable(_) => None,
                        });
                nearest(&mut loose.chain(substances).filter(|(_, position)| {
                    position.distance(nest.0) <= scavenger_config.forage_range
                }))
            }
            TugKind::MachineCollector { .. } => {
                let Ok((machine, machine_position, synthesizer)) = machines.get(tug.home) else {
                    continue;
                };
                let Some(moorings) = moorings.of(machine.kind) else {
                    continue;
                };
                let on_their_way: Vec<Entity> = tugs
                    .iter()
                    .filter(|(_, other, _)| other.home == tug.home)
                    .filter_map(|(_, other, _)| other.task.loot())
                    .collect();
                let all = || canisters.iter().map(|(_, canister, _)| canister);
                let taken = berths_taken(tug.home, all());
                let free_berths = moorings
                    .intake_berths()
                    .filter(|berth| !taken.contains(berth))
                    .count();
                // A ship that has a synthesizer on its beam may be emptying it.
                let is_closed = synthesizer.is_some() && claimed.contains(&tug.home);
                if !machine.is_working() || is_closed || free_berths <= on_their_way.len() {
                    continue;
                }
                let mut incoming = substances_in_berths(tug.home, all());
                for (_, canister, _) in canisters.iter_many(&on_their_way).flatten() {
                    incoming.add(canister.substances);
                }
                let is_useful = |canister: &Canister| match synthesizer {
                    Some(synthesizer) => {
                        synthesizer.wants(&canister.substances, &incoming, &synthesizer_config)
                    }
                    None => !canister.substances.is_empty(),
                };
                nearest(
                    &mut canisters
                        .iter()
                        .filter(|(_, canister, position)| {
                            matches!(&canister.custody, Custody::PushedOut { owner } if machine.owner.is(owner))
                                && is_useful(canister)
                                && position.0.distance(machine_position.0)
                                    <= moorings.collect_range
                                && !boards_transport(position.0)
                        })
                        .map(|(entity, _, position)| (entity, position.0)),
                )
            }
            TugKind::ShipCollector { return_tick } => (tick.0 < return_tick)
                .then(|| loose_things.best_for(tug.home, here, is_free))
                .flatten(),
        };
        if let Some((loot, _)) = chosen
            && let Ok((_, mut tug, _)) = tugs.get_mut(entity)
        {
            claimed.insert(loot);
            tug.task = TugTask::Fetching {
                loot,
                until_tick: tick.0 + config.fetch_ticks as u64,
            };
        }
    }
}

/// Where a tug flies, and how that moves (m/s).
struct Goal {
    at: Vec2,
    velocity: Vec2,
    /// It stops this far (m) short.
    short: f32,
}

/// Where the homes of tugs want them.
#[derive(SystemParam)]
pub(crate) struct Homes<'w, 's> {
    scavenger_config: Res<'w, ScavengerConfig>,
    nests: Query<'w, 's, &'static Position, (With<Nest>, Without<Tug>)>,
    machines: MooringMachines<'w, 's>,
    canisters: Query<'w, 's, &'static Canister>,
    ship_collector_config: Res<'w, ShipCollectorConfig>,
    ships: Query<
        'w,
        's,
        (
            &'static Position,
            &'static Rotation,
            &'static LinearVelocity,
            &'static ShipStats,
        ),
        (With<Ship>, Without<ShipInactive>, Without<Tug>),
    >,
}

impl Homes<'_, '_> {
    fn waiting_goal(&self, tug: &Tug) -> Option<Goal> {
        match tug.kind {
            TugKind::Scavenger => Some(Goal {
                at: self.nests.get(tug.home).ok()?.0,
                velocity: Vec2::ZERO,
                short: self.scavenger_config.wait_range,
            }),
            TugKind::MachineCollector { perch } => {
                let machine = self.machines.get(tug.home)?;
                let at = machine.pose * machine.moorings.perch(perch);
                Some(Goal {
                    at,
                    velocity: machine.velocity_at(at),
                    short: 0.0,
                })
            }
            // Off the ship's quarter, clear of its engines and mostly of its aim.
            TugKind::ShipCollector { .. } => {
                let (position, rotation, velocity, stats) = self.ships.get(tug.home).ok()?;
                let distance = stats.hull_reach() + self.ship_collector_config.wait_gap;
                let quarter = Vec2::new(-1.0, -1.0).normalize() * distance;
                Some(Goal {
                    at: position.0 + *rotation * quarter,
                    velocity: velocity.0,
                    short: 0.0,
                })
            }
        }
    }

    /// Where it tows its load, which is at `load`.
    fn delivery_goal(&self, tug: &Tug, load: Vec2) -> Option<Goal> {
        match tug.kind {
            TugKind::Scavenger => Some(Goal {
                at: self.nests.get(tug.home).ok()?.0,
                velocity: Vec2::ZERO,
                short: self.scavenger_config.deliver_range * 0.5,
            }),
            TugKind::MachineCollector { .. } => {
                let machine = self.machines.get(tug.home)?;
                let berth = self.machines.free_berth(tug.home, load, self.canisters)?;
                let load = machine.pose.inverse() * load;
                let at = machine.pose * machine.moorings.delivery_point(berth, load);
                Some(Goal {
                    at,
                    velocity: machine.velocity_at(at),
                    short: 0.0,
                })
            }
            TugKind::ShipCollector { .. } => {
                let (position, _, velocity, stats) = self.ships.get(tug.home).ok()?;
                Some(Goal {
                    at: position.0,
                    velocity: velocity.0,
                    short: stats.hull_reach(),
                })
            }
        }
    }
}

/// Moves tugs on by last tick's beam state, then sets their beam input and thrust. Runs on
/// every role, because the `Tug` state is predicted.
#[expect(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn steer_tugs(
    mut commands: Commands,
    tick: Res<SimTick>,
    role: Res<SimRole>,
    config: Res<TugConfig>,
    spatial: SpatialQuery,
    homes: Homes,
    mut tugs: Query<(
        Entity,
        &mut Tug,
        &TractorBeam,
        &mut BeamInput,
        &mut Exposure,
        &Position,
        &ComputedMass,
        Forces,
    )>,
    holders: Query<(Entity, &TractorBeam)>,
    loot: Query<(&Position, &LinearVelocity), (Or<(With<Canister>, With<Pickup>)>, Without<Tug>)>,
    solid: Query<(), Or<(IsObstacle, With<Machine>, With<Ship>)>>,
    ships: Query<(), With<Ship>>,
    canisters: Query<&Canister>,
) {
    // Whose beams hold what, from last tick.
    let attached: Vec<(Entity, Entity)> = holders
        .iter()
        .filter_map(|(holder, beam)| Some((holder, beam.target()?)))
        .collect();
    let [flying_shape, towing_shape] = [config.clearance, config.tow_clearance]
        .map(|clearance| Collider::circle(config.radius + clearance));
    for (entity, mut tug, beam, mut beam_input, mut exposure, position, mass, mut forces) in
        &mut tugs
    {
        let here = position.0;
        let velocity = forces.linear_velocity();
        let grabbed_by_another = |loot| {
            attached
                .iter()
                .any(|&(holder, target)| target == loot && holder != entity)
        };
        // Loot that is gone or someone else's leaves nothing to give up on.
        let is_there = |wanted| loot.contains(wanted) && !grabbed_by_another(wanted);
        let gives_up = tug.task.loot().filter(|&wanted| {
            let is_late = match tug.task {
                TugTask::Fetching { until_tick, .. } | TugTask::Towing { until_tick, .. } => {
                    tick.0 >= until_tick
                }
                TugTask::Waiting => false,
            };
            is_there(wanted) && (is_late || *beam == TractorBeam::Broken)
        });
        if let Some(given_up) = gives_up
            && role.is_authoritative()
        {
            commands.entity(given_up).try_insert(OutOfReach {
                until_tick: tick.0 + config.out_of_reach_ticks as u64,
            });
        }
        let next = match tug.task {
            TugTask::Waiting => TugTask::Waiting,
            _ if gives_up.is_some() => TugTask::Waiting,
            TugTask::Fetching { loot, until_tick } if is_there(loot) => match *beam {
                TractorBeam::Attached { target, .. } if target == loot => TugTask::Towing {
                    loot,
                    until_tick: tick.0 + config.tow_ticks as u64,
                },
                // Caught something else.
                TractorBeam::Attached { .. } | TractorBeam::Broken => TugTask::Waiting,
                TractorBeam::Idle | TractorBeam::Searching { .. } => {
                    TugTask::Fetching { loot, until_tick }
                }
            },
            TugTask::Towing { loot, until_tick }
                if is_there(loot) && beam.target() == Some(loot) =>
            {
                TugTask::Towing { loot, until_tick }
            }
            TugTask::Fetching { .. } | TugTask::Towing { .. } => TugTask::Waiting,
        };
        if tug.task != next {
            tug.task = next;
        }

        // The velocity that flies to `goal` at up to `speed`, round what is in the way of
        // `shape`.
        let fly = |goal: Goal, speed: f32, shape: &Collider| {
            let offset = goal.at - here;
            let left = (offset.length() - goal.short).max(0.0);
            let speed = speed.min(left * config.braking_rate);
            let is_solid = |hit: Entity| {
                // A nest is where a scavenger wants to go; a collector's machine stands
                // beside its perches and berths; a ship's collector doesn't collide with ships.
                let passes_by = match tug.kind {
                    TugKind::Scavenger => hit == tug.home,
                    TugKind::MachineCollector { .. } => false,
                    TugKind::ShipCollector { .. } => ships.contains(hit),
                };
                let is_moored = || {
                    canisters
                        .get(hit)
                        .is_ok_and(|canister| canister.custody.berth().is_some())
                };
                !passes_by && (solid.contains(hit) || is_moored())
            };
            let clear_way = |towards, lookahead| {
                clear_direction(
                    &spatial, entity, shape, here, towards, lookahead, velocity, is_solid,
                )
            };
            let lookahead = (speed * config.lookahead_secs + 1.0).min(left);
            match tug.kind {
                TugKind::Scavenger | TugKind::MachineCollector { .. } => {
                    let Ok(towards) = Dir2::new(offset) else {
                        return goal.velocity;
                    };
                    clear_way(towards, lookahead)
                        .map_or(goal.velocity, |direction| goal.velocity + direction * speed)
                }
                // Its ship may be fast, so what counts is where it flies itself, not where
                // from the ship's view.
                TugKind::ShipCollector { .. } => {
                    let course = goal.velocity + offset.normalize_or_zero() * speed;
                    let Ok(towards) = Dir2::new(course) else {
                        return Vec2::ZERO;
                    };
                    let lookahead = lookahead + goal.velocity.length() * config.lookahead_secs;
                    clear_way(towards, lookahead)
                        .map_or(Vec2::ZERO, |direction| direction * course.length())
                }
            }
        };
        let (wanted_input, wanted_velocity) = match next {
            TugTask::Waiting => (
                BeamInput::Off,
                homes.waiting_goal(&tug).map_or(Vec2::ZERO, |goal| {
                    fly(goal, config.approach_speed, &flying_shape)
                }),
            ),
            TugTask::Fetching { loot: wanted, .. } => match loot.get(wanted) {
                Ok((loot_position, loot_velocity)) => {
                    let offset = loot_position.0 - here;
                    // Only fire when the loot is the first thing along the beam.
                    let in_sight = || {
                        let filter = SpatialQueryFilter::from_excluded_entities([entity]);
                        Dir2::new(offset)
                            .ok()
                            .and_then(|ray| {
                                spatial.cast_ray(here, ray, offset.length(), true, &filter)
                            })
                            .is_some_and(|hit| hit.entity == wanted)
                    };
                    let latches = offset.length() <= config.latch_range && in_sight();
                    let input = if latches {
                        BeamInput::On {
                            direction: offset.normalize_or_zero(),
                            reel: 0.0,
                        }
                    } else {
                        BeamInput::Off
                    };
                    let goal = Goal {
                        at: loot_position.0,
                        velocity: loot_velocity.0,
                        // Closer if something hides it from further off.
                        short: if latches {
                            config.latch_range * 0.5
                        } else {
                            match tug.kind {
                                TugKind::Scavenger | TugKind::MachineCollector { .. } => {
                                    config.radius + 1.5
                                }
                                // It passes pickups by, and until it is right there its own
                                // ship may be in between.
                                TugKind::ShipCollector { .. } => 0.0,
                            }
                        },
                    };
                    (input, fly(goal, config.approach_speed, &flying_shape))
                }
                Err(_) => (BeamInput::Off, Vec2::ZERO),
            },
            TugTask::Towing { loot: towed, .. } => match loot.get(towed) {
                Ok((loot_position, _)) => {
                    let input = BeamInput::On {
                        direction: (loot_position.0 - here).normalize_or_zero(),
                        reel: 1.0,
                    };
                    let wanted = homes
                        .delivery_goal(&tug, loot_position.0)
                        .map_or(Vec2::ZERO, |goal| {
                            fly(goal, config.tow_speed, &towing_shape)
                        });
                    (input, wanted)
                }
                Err(_) => (BeamInput::Off, Vec2::ZERO),
            },
        };
        beam_input.set_if_neq(wanted_input);
        if wanted_input != BeamInput::Off {
            // The beam gives it away.
            exposure.until_tick = tick.0 + 1;
        }
        let force = (wanted_velocity - velocity) * config.steering_rate * mass.value();
        forces.apply_force(force.clamp_length_max(config.thrust_force));
    }
}

/// Tugs that were shot down are gone, and a machine's collectors with it; those break up too.
pub(crate) fn destroy_tugs(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<TugConfig>,
    mut destroyed: MessageReader<Destroyed>,
    tugs: Query<(Entity, &Tug, &Position, &LinearVelocity)>,
) {
    let destroyed: EntityHashSet = destroyed.read().map(|event| event.entity).collect();
    if destroyed.is_empty() {
        return;
    }
    for (entity, tug, position, velocity) in &tugs {
        let goes_with_home = match tug.kind {
            TugKind::Scavenger | TugKind::ShipCollector { .. } => false,
            TugKind::MachineCollector { .. } => destroyed.contains(&tug.home),
        };
        // `break_up_destroyed` sees to those that were shot down themselves.
        if goes_with_home && !destroyed.contains(&entity) {
            spawn_breakup(
                &mut commands,
                *tick,
                tug.kind.breakable(),
                position.0,
                velocity.0,
                std::f32::consts::PI * config.radius * config.radius,
            );
        }
        if goes_with_home || destroyed.contains(&entity) {
            commands.entity(entity).despawn();
        }
    }
}
