//! The Guards (PLAN §9.4): the imperium's ships, a faction of their own that comes in from
//! the arena edge as the match goes on ([`GuardAlert`]) and hunts every ship, players and
//! AI alike.
//!
//! A [`GuardShip`] is a [`Ship`] with a Guard pilot ([`GuardPilot`]) that writes its
//! [`ShipInput`](crate::input::ShipInput), so it flies, fights, sees and is seen by the
//! same rules as everyone, and hazards treat it like any ship. The marker keeps it off the
//! roster, the results, the evac and the meta loop. GuardShips come in squads
//! ([`GuardSquad`]) of 2–4, fewer and weaker early on, that share what they find in [`GuardIntel`].
//!
//! Arrivals, intel, squad orders and target choice are authoritative; the ships' bodies and
//! shots are predicted like any ship's.

use std::f32::consts::PI;
use std::ops::RangeInclusive;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::{RngExt, seq::IndexedRandom};
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, ArenaPart, EdgePoint};
use crate::extraction_zone::{ExtractionZone, clear_of_zones};
use crate::health::{Destroyed, Health, Shield};
use crate::hold::Hold;
use crate::item::ItemKind;
use crate::loadout::Gear;
use crate::match_loop::{MatchState, RunningMatch};
use crate::material::{MaterialKind, Materials};
use crate::part_damage::PartConditions;
use crate::rarity::Rarity;
use crate::rng::SimRng;
use crate::ship::{Ship, ShipConfig, ShipInactive, spawn_ship};
use crate::substance::{SubstanceKind, Substances};
use crate::valuable::Valuable;
use crate::{SimSet, SimTick, TICK_HZ, is_authoritative};

mod alert;
mod intel;
mod pilot;
mod probe;
mod scout;
mod squad;

pub use alert::{GuardAlert, GuardSchedule, NextGuardAlert};
pub use intel::{GuardContact, GuardIntel, IntelSource};
pub use pilot::{AttackRole, GuardOrder, GuardPilot};
pub use probe::{GuardProbe, guard_probe_body, spawn_guard_probe};
pub use scout::{GuardScout, GuardScoutConfig, guard_scout_bundle, guard_scout_physics};
pub use squad::{GuardSquad, SquadTask};

/// Share of a ship's weapon damage `guard`'s shots deal: its firepower if it is a GuardShip,
/// full damage for everyone else.
pub(crate) fn firepower(guard: Option<&GuardShip>) -> f32 {
    guard.map_or(1.0, |guard| guard.firepower)
}

/// Tuning of the Guards. Starting values, to tune in play.
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct GuardConfig {
    /// Whether and how they come in. Copied into [`RunningMatch::guards`] when a match
    /// starts, so it holds for the whole match and clients follow the host's.
    pub schedule: GuardSchedule,
    /// Shares of the match length (0..1) at which the alert stages start.
    pub patrol_from: f32,
    pub search_from: f32,
    pub lockdown_from: f32,
    /// What comes in at each stage: the pressure builds from a few weak pairs to many
    /// full-strength squads and a net of probes.
    pub patrol: GuardStageConfig,
    pub search: GuardStageConfig,
    pub lockdown: GuardStageConfig,
    pub scout: GuardScoutConfig,
    /// Least time (ticks) between two squads coming in, and from the loss of a squad to
    /// its replacement.
    pub arrival_interval_ticks: u32,
    /// How far (m) inside the arena edge they warp in.
    pub edge_inset: f32,
    /// Speed (m/s) they come out of the warp with, inwards.
    pub warp_in_speed: f32,
    /// A GuardShip's shield and the strength of its parts, as a share of a ship's.
    pub toughness: f32,
    /// What a GuardShip carries, to be left as any ship's hold is ([`crate::ship_end`]): a few
    /// Brack, a little scrap, and now and then an item. A data core goes by the
    /// stage ([`GuardStageConfig::data_core`]).
    pub drop_substances: u32,
    pub drop_scrap: u32,
    pub drop_item_chance: f32,
    pub drop_items: Vec<ItemKind>,
    /// A destroyed GuardShip, out of play, is cleared after this long (ticks), once its end
    /// has been shown.
    pub wreck_ticks: u32,
    pub think_interval_ticks: u32,
    /// A squad engages a ship one of its members sees this close (m).
    pub engage_range: f32,
    /// Spacing (m) between the ships of a formation.
    pub formation_spacing: f32,
    /// Speeds (m/s): sweeping without intel, going for a contact, searching, fighting.
    pub roam_speed: f32,
    pub hunt_speed: f32,
    pub search_speed: f32,
    pub attack_speed: f32,
    /// How far (m) a roaming squad sweeps before it picks the next heading inwards.
    pub roam_leg: f32,
    /// Distances (m) from the target: the anchor's, the flanker's and the cutters'.
    pub anchor_range: f32,
    pub flank_range: f32,
    pub cutter_range: f32,
    /// Rocks within this (m) of the target, at least `AiConfig::cover_radius` across, are
    /// where it could run: the cutters hold the way there.
    pub cover_range: f32,
    /// How long (ticks) a squad searches for a ship it lost, and how far apart (m) its
    /// ships search.
    pub search_ticks: u32,
    pub search_spread: f32,
    /// How long (ticks) a squad that lost a ship pulls back together.
    pub regroup_ticks: u32,
    /// How long (ticks) the Guards remember a ship they no longer see or hear.
    pub intel_memory_ticks: u32,
    /// Hold fire while a fellow Guard is this close (m) to the line of fire.
    pub friendly_fire_clearance: f32,
    /// A roaming squad drops a probe this far (m) behind its leader, at least this far
    /// inside the arena edge and from every other probe.
    pub probe_drop_behind: f32,
    pub probe_edge_clearance: f32,
    pub probe_spacing: f32,
    /// How far (m) a probe finds ships, if no rock is in between, and how often (ticks).
    pub probe_scan_range: f32,
    pub probe_scan_interval_ticks: u32,
    pub probe_radius: f32,
    pub probe_density: f32,
    /// How quickly (1/s) a probe left drifting, or let go by a beam, comes to a stop.
    pub probe_damping: f32,
    pub probe_health: f32,
    /// Radius (m) of its glow, which keeps it seen from afar.
    pub probe_glow_radius: f32,
}

impl Default for GuardConfig {
    fn default() -> Self {
        Self {
            schedule: GuardSchedule::Clock,
            patrol_from: 0.25,
            search_from: 0.55,
            lockdown_from: 0.85,
            patrol: GuardStageConfig {
                squads: 1,
                squad_size: 2..=2,
                firepower: 0.5,
                data_core: DataCoreOdds::NONE,
                probes: 0,
                scouts: 2,
            },
            search: GuardStageConfig {
                squads: 2,
                squad_size: 2..=3,
                firepower: 0.75,
                // About one in a squad.
                data_core: DataCoreOdds {
                    rare: 0.4,
                    exotic: 0.05,
                    ..DataCoreOdds::NONE
                },
                probes: 4,
                scouts: 4,
            },
            lockdown: GuardStageConfig {
                squads: 3,
                squad_size: 3..=4,
                firepower: 1.0,
                data_core: DataCoreOdds {
                    rare: 0.15,
                    exotic: 0.3,
                    legendary: 0.05,
                },
                probes: 10,
                scouts: 6,
            },
            scout: GuardScoutConfig::default(),
            arrival_interval_ticks: 15 * TICK_HZ as u32,
            edge_inset: 8.0,
            warp_in_speed: 6.0,
            toughness: 0.5,
            drop_substances: 3,
            drop_scrap: 2,
            drop_item_chance: 0.25,
            drop_items: vec![ItemKind::RepairKit, ItemKind::ShieldCharge, ItemKind::Smoke],
            wreck_ticks: 3 * TICK_HZ as u32,
            think_interval_ticks: 16,
            engage_range: 40.0,
            formation_spacing: 9.0,
            roam_speed: 8.0,
            hunt_speed: 12.0,
            search_speed: 8.0,
            attack_speed: 14.0,
            roam_leg: 70.0,
            anchor_range: 20.0,
            flank_range: 16.0,
            cutter_range: 18.0,
            cover_range: 30.0,
            search_ticks: 6 * TICK_HZ as u32,
            search_spread: 14.0,
            regroup_ticks: 4 * TICK_HZ as u32,
            intel_memory_ticks: 20 * TICK_HZ as u32,
            friendly_fire_clearance: 2.5,
            probe_drop_behind: 4.0,
            probe_edge_clearance: 30.0,
            probe_spacing: 50.0,
            probe_scan_range: 30.0,
            probe_scan_interval_ticks: 3 * TICK_HZ as u32 / 2,
            probe_radius: 0.55,
            probe_density: 1000.0,
            probe_damping: 1.5,
            // Two cannon hits.
            probe_health: 15.0,
            probe_glow_radius: 2.5,
        }
    }
}

/// What comes in at one alert stage (Patrol, Search or Lockdown).
#[derive(Reflect, Debug, Clone)]
pub struct GuardStageConfig {
    /// Most squads in the arena at once.
    pub squads: usize,
    /// Ships in a squad, drawn for each squad.
    pub squad_size: RangeInclusive<usize>,
    /// Share of a ship's weapon damage a squad's shots deal ([`GuardShip::firepower`]).
    pub firepower: f32,
    /// What data core each ship has aboard.
    pub data_core: DataCoreOdds,
    /// Most GuardProbes in the arena at once.
    pub probes: usize,
    /// Most scouts in the arena at once.
    pub scouts: usize,
}

/// The chance (0..=1) of a GuardShip to come in with a data core of each class aboard. It has
/// one at most; the rest of the odds is none.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct DataCoreOdds {
    pub rare: f32,
    pub exotic: f32,
    pub legendary: f32,
}

impl DataCoreOdds {
    pub const NONE: DataCoreOdds = DataCoreOdds {
        rare: 0.0,
        exotic: 0.0,
        legendary: 0.0,
    };

    pub fn roll(&self, rng: &mut SimRng) -> Option<Valuable> {
        let mut roll = rng.random_range(0.0..1.0);
        for (chance, class) in [
            (self.legendary, Rarity::Legendary),
            (self.exotic, Rarity::Exotic),
            (self.rare, Rarity::Rare),
        ] {
            if roll < chance {
                return Some(Valuable::DataCore(class));
            }
            roll -= chance;
        }
        None
    }
}

/// A ship of the Guards. Never on the roster or in the results, never flies a second run.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(Ship, DataCoreAboard)]
pub struct GuardShip {
    /// What it does in its squad, for everyone to see (the client shows the flanker).
    pub role: GuardRole,
    /// Share of a ship's weapon damage its shots deal: [`GuardStageConfig::firepower`] of
    /// the stage its squad came in at, kept for its life. Replicated, so shots are
    /// predicted with it.
    pub firepower: f32,
}

/// The class of the data core in a GuardShip's hold, which glows through its hull for everyone
/// to see.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[reflect(Component)]
pub struct DataCoreAboard(pub Option<Rarity>);

/// A GuardShip's part in its squad's task.
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum GuardRole {
    /// Flying in formation: coming in, sweeping, going for a contact, regrouping.
    #[default]
    Formation,
    /// Attacks the target head on and pins it down.
    Anchor,
    /// Goes round the target, about 90° from the anchor, where it sees it.
    Flanker,
    /// Holds the target's way out.
    Cutter,
    /// Searching for a ship the squad lost.
    Searching,
}

/// Where a squad warped in at the arena edge: the flash, and for a while a notice and an
/// arrow for every player. Short-lived, like a [`WarpOut`](crate::transport::WarpOut).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct GuardArrival {
    /// The way in, away from the edge.
    pub inward: Dir2,
    /// Where each ship came out of the warp.
    pub ships: Vec<Vec2>,
    /// When they came in, and when this is despawned.
    pub tick: u64,
    pub until_tick: u64,
}

/// How long (ticks) a [`GuardArrival`] stays around: as long as the notice shows.
pub const GUARD_ARRIVAL_TICKS: u64 = 6 * TICK_HZ as u64;

/// When the next squad may come in. Reset when a match starts.
#[derive(Resource, Reflect, Debug, Default, Clone)]
#[reflect(Resource)]
pub struct GuardArrivals {
    pub next_tick: u64,
    /// Squads that came in so far this match, to name them.
    pub squads: u32,
    /// When the next scout may come in.
    pub next_scout_tick: u64,
}

/// A destroyed GuardShip, cleared at `clear_tick`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct GuardWreck {
    pub clear_tick: u64,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<GuardConfig>()
        .register_type::<GuardShip>()
        .register_type::<DataCoreAboard>()
        .register_type::<GuardArrival>()
        .register_type::<GuardArrivals>()
        .register_type::<GuardIntel>()
        .register_type::<GuardWreck>()
        .register_type::<GuardPilot>()
        .register_type::<GuardSquad>()
        .register_type::<GuardProbe>()
        .register_type::<GuardScout>()
        .init_resource::<GuardConfig>()
        .init_resource::<GuardArrivals>()
        .init_resource::<GuardIntel>()
        .add_observer(scout::set_optics)
        .add_systems(OnEnter(MatchState::Running), reset_guards)
        .add_systems(
            FixedUpdate,
            (
                bring_in_squads,
                scout::bring_in_scouts,
                squad::gather_intel,
                probe::scan_guard_probes,
                squad::think_squads,
                probe::drop_probes,
                pilot::fly_guards,
            )
                .chain()
                .in_set(SimSet::Input)
                .after(crate::ai::use_items)
                .before(crate::input::sanitize_inputs)
                .run_if(is_authoritative),
        )
        .add_systems(
            FixedUpdate,
            (
                scout::think_scouts.run_if(is_authoritative),
                scout::steer_scouts,
            )
                .chain()
                .in_set(SimSet::Hazards)
                .after(crate::grappler::steer_grapplers)
                .after(crate::tug::steer_tugs),
        )
        .add_systems(
            FixedUpdate,
            (
                wreck_guards,
                probe::retire_guard_probes,
                scout::destroy_scouts,
            )
                .in_set(SimSet::Destruction)
                .after(crate::ship_end::destroy_ships)
                .run_if(is_authoritative),
        )
        .add_systems(
            FixedUpdate,
            (clear_guard_wrecks, expire_arrivals)
                .chain()
                .in_set(SimSet::Gameplay)
                .before(crate::light::update_sight)
                .run_if(is_authoritative),
        )
        .add_systems(
            FixedUpdate,
            show_data_cores
                .in_set(SimSet::Gameplay)
                .run_if(is_authoritative),
        );
}

/// Keeps [`DataCoreAboard`] to what is in the hold: a destroyed GuardShip's core is out of it.
fn show_data_cores(mut guards: Query<(&Hold, &mut DataCoreAboard), Changed<Hold>>) {
    for (hold, mut aboard) in &mut guards {
        aboard.set_if_neq(DataCoreAboard(hold.valuables().iter().find_map(
            |kind| match kind {
                Valuable::DataCore(class) => Some(*class),
                Valuable::Relic => None,
            },
        )));
    }
}

fn reset_guards(mut arrivals: ResMut<GuardArrivals>, mut intel: ResMut<GuardIntel>) {
    *arrivals = GuardArrivals::default();
    intel.clear();
}

/// How many random spots on the edge a Guard arrival tries before it takes one next to a
/// rock.
pub(super) const ARRIVAL_TRIES: usize = 32;

/// How far (m) from an extraction zone Guards warp in, at the least.
pub(super) const ZONE_CLEARANCE: f32 = 10.0;

/// A new squad warps in at the edge while the alert's cap allows, one at a time, at least
/// [`GuardConfig::arrival_interval_ticks`] apart.
#[allow(clippy::too_many_arguments)]
fn bring_in_squads(
    mut commands: Commands,
    tick: Res<SimTick>,
    running: Option<Res<RunningMatch>>,
    config: Res<GuardConfig>,
    ship_config: Res<ShipConfig>,
    arena: Res<ArenaConfig>,
    mut rng: ResMut<SimRng>,
    mut arrivals: ResMut<GuardArrivals>,
    spatial: SpatialQuery,
    squads: Query<(), With<GuardSquad>>,
    zones: Query<&ExtractionZone>,
) {
    let Some(stage) = running
        .and_then(|running| running.guard_alert(&config, tick.0))
        .and_then(|alert| alert.stage(&config))
    else {
        return;
    };
    if squads.iter().count() >= stage.squads || tick.0 < arrivals.next_tick {
        return;
    }
    arrivals.next_tick = tick.0 + config.arrival_interval_ticks as u64;
    arrivals.squads += 1;
    let number = arrivals.squads;
    spawn_squad(
        &mut commands,
        &mut rng,
        &config,
        stage,
        &ship_config,
        &arena,
        &spatial,
        &zones,
        tick.0,
        number,
    );
}

/// Warps a squad of `stage` in at a random spot on the arena edge, outside the extraction
/// zones, line abreast, heading inwards.
#[allow(clippy::too_many_arguments)]
pub fn spawn_squad(
    commands: &mut Commands,
    rng: &mut SimRng,
    config: &GuardConfig,
    stage: &GuardStageConfig,
    ship_config: &ShipConfig,
    arena: &ArenaConfig,
    spatial: &SpatialQuery,
    zones: &Query<&ExtractionZone>,
    tick: u64,
    number: u32,
) -> Entity {
    let size = rng.random_range(stage.squad_size.clone()).max(1);
    // The first spot where every ship comes out clear of rocks, or else the last one tried;
    // never in an extraction zone.
    let probe = Collider::circle(3.0);
    let filter = SpatialQueryFilter::default();
    let line_abreast = |centre: Vec2, inward: Vec2| -> Vec<Vec2> {
        (0..size)
            .map(|index| centre - inward.perp() * formation_slot(index, config).x)
            .collect()
    };
    let mut slots = Vec::new();
    let mut inward = Dir2::Y;
    for _ in 0..ARRIVAL_TRIES {
        let EdgePoint { point, outward } = arena.random_on_edge(rng);
        let candidate = line_abreast(point - outward * config.edge_inset, -*outward);
        // Near a corner, part of the line may lie past the next side.
        let clear_of_edge = config.edge_inset - 0.1;
        if !candidate.iter().all(|&slot| {
            arena.is_inside(ArenaPart::Whole, slot, clear_of_edge)
                && clear_of_zones(zones, slot, ZONE_CLEARANCE)
        }) {
            continue;
        }
        inward = -outward;
        slots = candidate;
        if slots.iter().all(|&slot| {
            spatial
                .shape_intersections(&probe, slot, 0.0, &filter)
                .is_empty()
        }) {
            break;
        }
    }
    spawn_squad_at(
        commands,
        rng,
        config,
        stage,
        ship_config,
        &slots,
        inward,
        tick,
        number,
    )
}

/// Warps a squad of `stage` in with its ships at `slots`, the first the leader, heading
/// `inward`.
#[allow(clippy::too_many_arguments)]
pub fn spawn_squad_at(
    commands: &mut Commands,
    rng: &mut SimRng,
    config: &GuardConfig,
    stage: &GuardStageConfig,
    ship_config: &ShipConfig,
    slots: &[Vec2],
    inward: Dir2,
    tick: u64,
    number: u32,
) -> Entity {
    let centre = slots.iter().copied().sum::<Vec2>() / slots.len().max(1) as f32;
    let members: Vec<Entity> = slots
        .iter()
        .enumerate()
        .map(|(index, &slot)| {
            let ship = spawn_guard_ship(commands, rng, config, stage, ship_config, slot, inward);
            commands
                .entity(ship)
                .insert(Name::new(format!("Guard {number}-{}", index + 1)));
            ship
        })
        .collect();
    commands.spawn((
        Name::new(format!("Guard arrival {number}")),
        GuardArrival {
            inward,
            ships: slots.to_vec(),
            tick,
            until_tick: tick + GUARD_ARRIVAL_TICKS,
        },
        Position(centre),
        Transform::from_translation(centre.extend(0.0)),
    ));
    commands
        .spawn((
            Name::new(format!("Guard squad {number}")),
            GuardSquad::new(members, centre, *inward, config, tick),
        ))
        .id()
}

/// One GuardShip of `stage` at `position`, facing and moving `inward`, with what it carries.
pub fn spawn_guard_ship(
    commands: &mut Commands,
    rng: &mut SimRng,
    config: &GuardConfig,
    stage: &GuardStageConfig,
    ship_config: &ShipConfig,
    position: Vec2,
    inward: Dir2,
) -> Entity {
    let ship = spawn_ship(commands, ship_config, position);
    let substances = Substances::of(SubstanceKind::Brack, config.drop_substances);
    let mut gear = Gear {
        materials: Materials::of(MaterialKind::Scrap, config.drop_scrap),
        valuables: stage.data_core.roll(rng).into_iter().collect(),
        ..default()
    };
    if rng.random_bool(config.drop_item_chance.clamp(0.0, 1.0) as f64)
        && let Some(&item) = config.drop_items.choose(&mut **rng)
    {
        gear.items.push(item);
    }
    // Into the hold the fitting sized (`build_ship`), not a fresh one without room.
    commands
        .entity(ship)
        .entry::<Hold>()
        .and_modify(move |mut hold| {
            hold.set_substances(substances);
            hold.put_gear(&gear);
        });
    let toughness = config.toughness;
    commands
        .entity(ship)
        .entry::<Health>()
        .and_modify(move |mut main| *main = Health::new(main.max * toughness));
    commands
        .entity(ship)
        .entry::<PartConditions>()
        .and_modify(move |mut parts| parts.scale(toughness));
    commands.entity(ship).insert((
        Name::new("Guard"),
        GuardShip {
            role: GuardRole::Formation,
            firepower: stage.firepower,
        },
        GuardPilot::new(position),
        Shield::new(ship_config.max_shield * config.toughness),
        Rotation::radians(Vec2::Y.angle_to(*inward)),
        LinearVelocity(*inward * config.warp_in_speed),
    ));
    ship
}

/// Where ship `index` of a wedge flies, as (across, behind) its leader in metres: the
/// leader first, then alternately right and left, further out and back each pair. Line
/// abreast keeps only the first.
pub(crate) fn formation_slot(index: usize, config: &GuardConfig) -> Vec2 {
    if index == 0 {
        return Vec2::ZERO;
    }
    let pair = index.div_ceil(2) as f32;
    let side = if index % 2 == 1 { 1.0 } else { -1.0 };
    Vec2::new(side, 0.8) * pair * config.formation_spacing
}

/// The next waypoint of a sweep from `from`: a leg of `leg` within 60° of straight away
/// from the nearest edge, kept well inside the arena.
pub(crate) fn roam_waypoint(from: Vec2, leg: f32, arena: &ArenaConfig, rng: &mut SimRng) -> Vec2 {
    /// How far (m) from the edge the waypoints keep.
    const EDGE_CLEARANCE: f32 = 35.0;
    let inward = -arena.nearest_edge(from).outward;
    let heading = Rot2::radians(rng.random_range(-PI / 3.0..PI / 3.0)) * inward;
    arena.nearest_inside(ArenaPart::Whole, from + heading * leg, EDGE_CLEARANCE)
}

/// A destroyed GuardShip stays for a moment, out of play (its end is shown), then is cleared.
/// What it leaves behind, a derelict or loot, stays ([`crate::ship_end`]).
fn wreck_guards(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    mut destroyed: MessageReader<Destroyed>,
    guards: Query<(), With<GuardShip>>,
) {
    for event in destroyed.read() {
        if guards.contains(event.entity) {
            commands.entity(event.entity).insert(GuardWreck {
                clear_tick: tick.0 + config.wreck_ticks as u64,
            });
        }
    }
}

fn clear_guard_wrecks(
    mut commands: Commands,
    tick: Res<SimTick>,
    wrecks: Query<(Entity, &GuardWreck), With<ShipInactive>>,
) {
    for (entity, wreck) in &wrecks {
        if tick.0 >= wreck.clear_tick {
            commands.entity(entity).despawn();
        }
    }
}

fn expire_arrivals(
    mut commands: Commands,
    tick: Res<SimTick>,
    arrivals: Query<(Entity, &GuardArrival)>,
) {
    for (entity, arrival) in &arrivals {
        if tick.0 >= arrival.until_tick {
            commands.entity(entity).despawn();
        }
    }
}
