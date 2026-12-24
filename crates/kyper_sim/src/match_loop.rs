//! The match loop: whoever hosts the game (the client's menus, later the server) sets
//! [`MatchSettings`] and enters [`MatchState::Running`]. The sim then spawns the world,
//! runs its `FixedUpdate` sets, ends the match when the time is up or every player's ship is out,
//! leaves [`MatchResults`] behind and returns to [`MatchState::Idle`]. Every match entity
//! carries `DespawnOnExit(MatchState::Running)`, so nothing outlives its match.
//! The host may also end a match early by setting `Idle` itself; then it leaves no
//! [`MatchResults`].

use std::collections::BTreeMap;
use std::time::Duration;

use bevy::prelude::*;

use crate::ai::AiPilot;
use serde::{Deserialize, Serialize};

use crate::crystal::Crystals;
use crate::guards::{GuardConfig, GuardSchedule, GuardShip};
use crate::loadout::{Gear, Haul, Loadout, TakenIn};
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive};
use crate::ship_color::ShipColor;
use crate::tally::{Killer, Tally};
use crate::{SimRole, SimSet, SimTick, TICK_HZ, is_authoritative};

/// Whether a match is being played. The sim's gameplay only runs while `Running`.
#[derive(States, Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MatchState {
    #[default]
    Idle,
    Running,
}

/// Places the world when a match starts, in `OnEnter(MatchState::Running)`. What else spawns
/// there goes after it, so that the seed alone decides what the world is like.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PlaceWorld;

/// Most ships in a match, players and AI together.
pub const MAX_SHIPS: usize = 8;

/// Where players start, by roster slot (inside the asteroid field's clearance).
pub const PLAYER_SPAWNS: [Vec2; MAX_SHIPS] = [
    Vec2::new(-4.0, 0.0),
    Vec2::new(4.0, 0.0),
    Vec2::new(0.0, 4.0),
    Vec2::new(0.0, -4.0),
    Vec2::new(-8.0, 0.0),
    Vec2::new(8.0, 0.0),
    Vec2::new(0.0, 8.0),
    Vec2::new(0.0, -8.0),
];

/// The name of the player in roster slot `index`, which their ship takes in the match.
pub fn player_name(index: usize) -> String {
    format!("P{}", index + 1)
}

/// How the next match is played. Built at the base station; the host sends it to the players who
/// joined.
#[derive(Resource, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Resource)]
pub struct MatchSettings {
    /// AI ships spawned at the start of the match.
    pub ai_count: usize,
    pub duration: Duration,
    pub death_rule: DeathRule,
    /// World seed. `None` picks a new random one for every match.
    pub seed: Option<u64>,
    /// What the ships take in, by ship name. Ships not listed (AI) fly the free loadout.
    pub loadouts: BTreeMap<String, Loadout>,
    /// The players' colours, by ship name. AI ships not listed get one from the seed.
    pub ship_colors: BTreeMap<String, ShipColor>,
}

impl Default for MatchSettings {
    fn default() -> Self {
        Self {
            ai_count: 3,
            duration: Duration::from_secs(15 * 60),
            death_rule: DeathRule::Permadeath,
            seed: None,
            loadouts: BTreeMap::new(),
            ship_colors: BTreeMap::new(),
        }
    }
}

/// What happens to a ship whose run ends (destroyed or extracted).
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeathRule {
    /// Out until the next match (classic extraction rules): the main match.
    #[default]
    Permadeath,
    /// Back into the arena after `ShipConfig::respawn_ticks`.
    Respawn,
}

/// The match being played. Present only while [`MatchState::Running`].
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningMatch {
    /// The seed the world was built from (resolved from `MatchSettings::seed`).
    pub seed: u64,
    /// When it started, and how long it was set to last (ticks): the Guards' alert follows
    /// this clock, not [`Self::end_tick`], which an early end brings forward.
    pub start_tick: u64,
    pub length_ticks: u64,
    /// How the Guards come in (PLAN §9.4), from [`GuardConfig::schedule`].
    pub guards: GuardSchedule,
    pub(crate) end: MatchEnd,
}

/// What ends a match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum MatchEnd {
    /// Its time runs out.
    FullTime,
    /// No player can play on, so it ends at `tick`, before its time is up.
    CutShort { tick: u64 },
}

impl RunningMatch {
    /// When it ends: when its time is up, or a moment after the last player is out
    /// ([`OUT_LINGER_SECS`]), if that is sooner.
    pub fn end_tick(&self) -> u64 {
        match self.end {
            MatchEnd::FullTime => self.full_time_tick(),
            MatchEnd::CutShort { tick } => tick,
        }
    }

    fn full_time_tick(&self) -> u64 {
        self.start_tick.saturating_add(self.length_ticks)
    }
}

/// How long (s) a match goes on after the last player is out, so they see their ship
/// explode or their transport warp out before the results.
pub const OUT_LINGER_SECS: f64 = 2.5;

/// Outcome of the last match, written when it ends. The host sends it to the players who
/// joined.
#[derive(Resource, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MatchResults {
    pub seed: u64,
    /// Every ship, by name. The sim knows no prices, so whoever shows them ranks them
    /// (`kyper_profile::MatchBalance`).
    pub ships: Vec<ShipResult>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShipResult {
    /// The ship's `Name`, unique in its match.
    pub name: String,
    /// What it took in, once for the whole match ([`TakenIn`]).
    pub taken_in: Gear,
    pub haul: Haul,
    pub fate: ShipFate,
    /// Other ships it destroyed ([`Tally::kills`]).
    pub kills: u32,
    /// Crystals it drilled, banked or not ([`Tally::drilled`]).
    pub drilled: Crystals,
}

/// Where a ship was when the match ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShipFate {
    /// Left on a transport.
    Extracted,
    /// `by` is `None` if it was its own doing or the arena's (a rock, a mine).
    Destroyed { by: Option<Killer> },
    /// Still in the arena (flying or aboard a transport) when the time ran out.
    Stranded,
    /// Still in the arena (flying or aboard a transport) when the match was cut short, as no
    /// player could play on: nobody knows how its run would have ended.
    Unknown,
}

pub(crate) fn plugin(app: &mut App) {
    app.init_state::<MatchState>()
        .register_type::<MatchSettings>()
        .init_resource::<MatchSettings>()
        .add_systems(
            OnEnter(MatchState::Running),
            (
                // A network client follows the host's match instead (`RunningMatch` arrives
                // from the host).
                begin_match.run_if(is_authoritative),
                // First, on an RNG of its own: everything else keeps clear of it.
                crate::megastructure::place_megastructure.run_if(is_authoritative),
                // On an RNG of its own too, clear of the megastructure; everything else keeps
                // clear of them.
                crate::extraction_zone::place_extraction_zones.run_if(is_authoritative),
                crate::asteroid::spawn_asteroid_field.run_if(is_authoritative),
                // After the asteroid field, which the mines keep clear of.
                crate::mine::scatter_mines.run_if(is_authoritative),
                // After the mines, which the seekers keep clear of.
                crate::seeker::scatter_seekers.run_if(is_authoritative),
                // On the asteroid field's richest rocks.
                crate::sentry::place_sentries.run_if(is_authoritative),
                // After the hazards, which the derelicts keep clear of.
                crate::salvage::scatter_derelicts.run_if(is_authoritative),
                // After the asteroid field, which the ships keep clear of.
                crate::ai::spawn_ai_ships.run_if(is_authoritative),
                // Late, so the RNG sequence before it stays the same.
                crate::grappler::scatter_grapplers.run_if(is_authoritative),
                // After the grapplers, which the nests keep clear of.
                crate::scavenger::place_nests.run_if(is_authoritative),
                // After the ships, which set the count.
                crate::canister::scatter_canisters.run_if(is_authoritative),
                // Last, so the RNG sequence before it stays the same.
                crate::fog::place_fog.run_if(is_authoritative),
            )
                .chain()
                .in_set(PlaceWorld),
        )
        .add_systems(OnExit(MatchState::Running), |mut commands: Commands| {
            commands.remove_resource::<RunningMatch>();
        })
        .add_systems(
            FixedUpdate,
            // After docking, so it counts what was banked this tick.
            end_match
                .in_set(SimSet::Gameplay)
                .after(crate::docking::carry_callers)
                .run_if(is_authoritative),
        );
}

/// Reseed the RNG and restart the clock, so the same seed starts the same match. Only the
/// authority runs it: network clients follow the host's match and get no RNG (see [`SimRng`]).
fn begin_match(
    mut commands: Commands,
    settings: Res<MatchSettings>,
    guard_config: Res<GuardConfig>,
    role: Res<SimRole>,
    mut tick: ResMut<SimTick>,
) {
    let seed = settings.seed.unwrap_or_else(rand::random);
    commands.insert_resource(SimRng::from_seed(seed));
    // Networked roles follow the netcode's timeline instead.
    if !role.is_networked() {
        *tick = SimTick(0);
    }
    let duration_ticks = (settings.duration.as_secs_f64() * TICK_HZ).round() as u64;
    commands.insert_resource(RunningMatch {
        seed,
        start_tick: tick.0,
        length_ticks: duration_ticks,
        guards: guard_config.schedule,
        end: MatchEnd::FullTime,
    });
    commands.remove_resource::<MatchResults>();
}

/// End the match once the time is up, or early when no player can play on (with
/// permadeath, once every player's ship is destroyed or extracted): then
/// [`OUT_LINGER_SECS`] later. AI ships don't keep a match going, unless there are only AI
/// ships. The Guards are no players: they neither keep it going nor show in the results.
fn end_match(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut running: ResMut<RunningMatch>,
    results: Option<Res<MatchResults>>,
    ships: Query<
        (
            &Name,
            &TakenIn,
            &Haul,
            &Tally,
            Option<&ShipInactive>,
            Has<AiPilot>,
        ),
        (With<Ship>, Without<GuardShip>),
    >,
    mut next_state: ResMut<NextState<MatchState>>,
) {
    // Already over; the state changes at the next transition.
    if results.is_some() {
        return;
    }
    let time_up = tick.0 >= running.end_tick();
    let only_ai = ships.iter().all(|(.., ai)| ai);
    let everyone_out = !ships.is_empty()
        && ships
            .iter()
            .filter(|(.., ai)| only_ai || !ai)
            .all(|(_, _, _, _, inactive, _)| inactive.is_some_and(ShipInactive::is_out_for_good));
    if everyone_out && running.end == MatchEnd::FullTime {
        let linger_ticks = (OUT_LINGER_SECS * TICK_HZ).round() as u64;
        let linger_end = tick.0 + linger_ticks;
        if linger_end < running.full_time_tick() {
            running.end = MatchEnd::CutShort { tick: linger_end };
        }
    }
    if !time_up {
        return;
    }
    let fate_in_play = match running.end {
        MatchEnd::FullTime => ShipFate::Stranded,
        MatchEnd::CutShort { .. } => ShipFate::Unknown,
    };
    let mut ship_results: Vec<ShipResult> = ships
        .iter()
        .map(|(name, taken_in, haul, tally, inactive, _)| {
            let fate = match inactive {
                Some(ShipInactive::Extracted { .. }) => ShipFate::Extracted,
                Some(ShipInactive::Destroyed { .. }) => ShipFate::Destroyed {
                    by: tally.destroyed_by.clone(),
                },
                Some(ShipInactive::Aboard) | None => fate_in_play.clone(),
            };
            ShipResult {
                name: name.to_string(),
                taken_in: taken_in.0.clone(),
                haul: haul.clone(),
                fate,
                kills: tally.kills,
                drilled: tally.drilled,
            }
        })
        .collect();
    ship_results.sort_by(|a, b| a.name.cmp(&b.name));
    commands.insert_resource(MatchResults {
        seed: running.seed,
        ships: ship_results,
    });
    next_state.set(MatchState::Idle);
}
