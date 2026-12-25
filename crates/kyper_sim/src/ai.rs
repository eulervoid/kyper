//! AI pilots. They drive ships through [`ShipInput`] like players do, and only know about
//! enemy ships that are in their [`Sight`] (PLAN §7.3).
//!
//! Each pilot re-evaluates its goal every few ticks. Emergencies come first, by priority:
//! shoot down a seeker hunting it, then a Guard scout signalling about it (PLAN §9.4), then a
//! grappler that holds it or comes for it, flee a visible enemy it expects to lose against and
//! hide behind a rock (or hold still in the dark where it can't see them), ambush a rival that
//! can't see them, fight a visible enemy, taking cover to restore a broken shield. One that
//! seems to carry something they finish off with weak hits, which leave it a derelict.
//! Then it gets out in time: with a full-ish hold, or while an extraction still fits before
//! the match ends (with precious cargo, before the Lockdown), it flies to an extraction zone,
//! calls a transport and docks with it. Then it shoots a scavenger that carries off substances,
//! or searches where it lost the enemy it fought or where it heard something it can't see
//! (PLAN §7.5). While no transport can be called, it stashes a full-ish hold in a canister.
//!
//! With nothing urgent it does the job that pays best for the time it takes, the risk from
//! enemies it knows of counted in: raid a rival's transport, collect
//! pickups, salvage a derelict or mine a rock. Otherwise it wanders. It takes
//! only what it can use, by value, and throws out Brack or lesser gear to make room
//! for something better ([`loot`]).
//!
//! With a mining rig aboard, they set it on a rich rock and come back for its canisters
//! before they evacuate. With more machines aboard they run an operation: they set them up
//! close together, drill, fetch the canisters or stand guard there, and pack them up in time
//! ([`goals::operation`]). Others rob it if that pays ([`goals::thefts`]), players' too.
//!
//! Some are peaceful: only a ship they saw doing them harm is an enemy to them (`foes`).
//!
//! On the way they keep to the dark where it costs little, and with an enemy about they fly
//! quietly and think twice about work that makes noise. Who can see them they judge by what a
//! player could know (`hiding`).
//!
//! Each pilot has a [`Temperament`], which shifts the weights of all this, so rivals differ.
//!
//! Whatever the goal, pilots steer around rocks, through the megastructure's openings
//! (PLAN §6.8), clear of the mines they see and out of the reach of the sentries they know
//! of, where they take no job either. One that gets nowhere tries another way, then gives the
//! job up for a while. They recharge a broken shield and repair
//! damaged parts, out of sight if it can wait, and go home crippled. The other items serve the goal: rockets in a fight,
//! mines, smoke and decoys to get away, flares and probes to look for an enemy (`items`).
//!
//! By topic: `config` tunes them, `goals` chooses each pilot's goal (`goals::extraction`
//! when to leave, `goals::jobs` what pays best), `flying` turns it
//! into input, `combat` moves it in a fight, `items` uses what the hold carries, `steering`
//! keeps them off rocks, mines and sentries' reach, `hiding` tells where it is dark and who
//! could see them there, `sentries` is what they remember of those,
//! `progress` notices when they are stuck, `routes` tells how long and dangerous a way is;
//! `loot` judges what to take, `gear` rolls what they start with, `next_run` brings them back
//! for another run, `temperament` makes them
//! differ.

mod combat;
mod config;
mod flying;
mod foes;
mod gear;
mod goals;
mod hiding;
mod items;
mod loot;
mod next_run;
mod progress;
mod routes;
mod sentries;
mod steering;
mod temperament;

use avian2d::prelude::*;
use bevy::prelude::*;

use crate::arena::{ArenaConfig, ArenaPart};
use crate::asteroid::{AsteroidFieldConfig, AsteroidShape};
use crate::hold::Hold;
use crate::input::CarriedCanister;
use crate::loadout::{Gear, Loadout, LoadoutFitting};
use crate::machine::MachineKind;
use crate::match_loop::MatchSettings;
use crate::megastructure::MegastructureFootprint;
use crate::mine::Mine;
use crate::rng::SimRng;
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipConfig, nearest_distance, spawn_ship};
use crate::weapon::{WeaponKind, Weapons};
use crate::{SimSet, SimTick, is_authoritative};
pub(crate) use combat::fight_trigger;
pub use combat::{CircleDirection, StationaryFighter, Weave};
pub use config::AiConfig;
use flying::fly_to_goals;
use foes::Foe;
pub use gear::StartingGearOdds;
pub(crate) use goals::choose_goals;
use hiding::{QuietWay, Suspicion};
pub(crate) use items::use_items;
pub use next_run::NextRunConfig;
use next_run::plan_next_run;
pub(crate) use next_run::start_next_runs;
use progress::{FledRival, GivenUp, Progress};
use sentries::KnownSentry;
pub(crate) use steering::{Airspace, Craft, FlightCourse};
pub use temperament::{Leanings, Stance, Temperament};

#[derive(Component, Reflect, Debug, Clone)]
#[reflect(Component)]
pub struct AiPilot {
    /// What it leans towards, for the whole match.
    pub temperament: Temperament,
    pub goal: AiGoal,
    pub next_think_tick: u64,
    /// When it flies its next run ([`AiConfig::next_run`]): only while its ship is out of play,
    /// and there is time for one.
    pub next_run_tick: Option<u64>,
    /// Current misjudgement of the intercept point (rad), within `AiConfig::aim_error`.
    pub aim_error: f32,
    /// It launches or drops no item before this tick.
    pub next_launch_tick: u64,
    /// The machines it set up, oldest first.
    pub machines: Vec<OwnMachine>,
    /// Which way it circles its enemy for now.
    pub weave: Weave,
    /// How long (ticks) it takes to notice a shell, a rocket or a charging gun, within
    /// `AiConfig`'s dodge reaction range.
    pub dodge_reaction_ticks: u32,
    /// How it is getting on with its goal.
    progress: Progress,
    /// What it gave up on and leaves alone for now.
    given_up: Vec<GivenUp>,
    /// Where it found no room for a machine lately.
    no_room: Vec<NoRoom>,
    /// The stronger rival it fled last, whose surroundings it keeps out of for now.
    fled_rival: Option<FledRival>,
    /// The last alarm of one of its machines.
    alarm: Option<Alarm>,
    /// The ships it saw doing it harm, for a peaceful one to tell enemies by.
    foes: Vec<Foe>,
    /// The sentries it has seen lately.
    sentries: Vec<KnownSentry>,
    /// The enemies it saw, lost or heard lately.
    suspicions: Vec<Suspicion>,
    /// The way it takes through the dark.
    quiet_way: Option<QuietWay>,
    /// Where it has looked already in the search it is on.
    searched: Vec<Vec2>,
}

/// What a pilot remembers of a machine it set up.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct OwnMachine {
    pub machine: Entity,
    pub kind: MachineKind,
    /// The rock it set it on, and where on it (in the rock's frame).
    pub rock: Entity,
    pub anchor: Vec2,
    /// Of a rig at work: from when on a visit pays, as enough canisters are out by then.
    pub canisters_due: Option<u64>,
}

/// A pilot found no spot for a machine of `kind` on `rock`, and doesn't look there again before
/// `until_tick`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
struct NoRoom {
    kind: MachineKind,
    rock: Entity,
    until_tick: u64,
}

/// One of its machines is in trouble: the pilot hears what a player is told
/// ([`crate::machine::MachineAlarm`]), not who does it.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
struct Alarm {
    kind: MachineKind,
    tick: u64,
}

impl Default for AiPilot {
    fn default() -> Self {
        Self {
            temperament: Temperament::default(),
            goal: AiGoal::Idle,
            next_think_tick: 0,
            next_run_tick: None,
            aim_error: 0.0,
            next_launch_tick: 0,
            machines: Vec::new(),
            weave: Weave::default(),
            dodge_reaction_ticks: 0,
            progress: Progress::new(Vec2::ZERO, 0),
            given_up: Vec::new(),
            no_room: Vec::new(),
            fled_rival: None,
            alarm: None,
            foes: Vec::new(),
            sentries: Vec::new(),
            suspicions: Vec::new(),
            quiet_way: None,
            searched: Vec::new(),
        }
    }
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub enum AiGoal {
    Idle,
    /// Shoot down a seeker that hunts us while backing away from it.
    ShootSeeker {
        seeker: Entity,
    },
    /// Shoot down a Guard scout signalling about us before the Guards learn where we are,
    /// opening fire at `fire_from_tick` (the pilot's reaction time).
    ShootScout {
        scout: Entity,
        fire_from_tick: u64,
    },
    /// Shoot down a grappler that comes for us or holds us, or a scavenger that carries off
    /// substances, opening fire at `fire_from_tick` (the pilot's reaction time).
    ShootDrone {
        drone: Entity,
        fire_from_tick: u64,
    },
    /// Get away from `threat`, for `reason`: hide at `hide_at`, behind a rock from where it
    /// last saw the threat, and keep out of sight until `until_tick`. Fires back only if the
    /// threat comes close.
    Flee {
        threat: Entity,
        reason: FleeReason,
        hide_at: Vec2,
        until_tick: u64,
    },
    /// Fight `enemy`, holding fire until `fire_from_tick` (the pilot's reaction time), and
    /// `finish` it off once its shield is down.
    Engage {
        enemy: Entity,
        fire_from_tick: u64,
        finish: Finish,
    },
    /// In a fight with `enemy`, slip behind a rock at `hide_at` while it restores its shield,
    /// until `until_tick` at the latest, then come back. Fires on while it sees the enemy,
    /// from `fire_from_tick`.
    TakeCover {
        enemy: Entity,
        fire_from_tick: u64,
        hide_at: Vec2,
        until_tick: u64,
    },
    /// Unseen by `prey`, as far as it can tell: get close to it in the dark, or wait for it,
    /// and open fire first, from `fire_from_tick` (the pilot's reaction time). Leaves it
    /// alone after `until_tick`.
    Ambush {
        prey: Entity,
        approach: AmbushApproach,
        fire_from_tick: u64,
        until_tick: u64,
    },
    /// Lost sight of the enemy it fought, or heard a noise it can't see the source of: look
    /// for it from place to place, `point` next, with the lights on and the headlight
    /// sweeping, until `until_tick`: first where it expects the enemy or heard the noise
    /// (`lead`), then in the hiding places around, those along `heading` (the velocity it
    /// had) first.
    Search {
        lead: Vec2,
        heading: Vec2,
        point: Vec2,
        until_tick: u64,
    },
    /// Fly into the extraction zone `zone`, then hold the beacon until a transport is on its
    /// way.
    CallTransport {
        zone: Entity,
    },
    /// Meet our transport at its beacon.
    Evacuate {
        transport: Entity,
    },
    /// Fill a canister from the hold, while no transport can be called: one on a mount, or a
    /// loose one, which it reels onto a free mount.
    Stash {
        canister: CarriedCanister,
    },
    /// Get within reach of `rock` and set a machine of `kind` that it carries there, at
    /// `surface` (in the rock's frame).
    SetMachine {
        kind: MachineKind,
        rock: Entity,
        surface: Vec2,
    },
    /// Come back to `rig`, which it set, for its canisters: beam `canister` once it sees one,
    /// and reel it onto a free mount or empty it into the hold.
    TendRig {
        rig: Entity,
        canister: Option<Entity>,
    },
    /// Before it leaves the arena, take `machine`, which it set up, back into its hold.
    PackMachine {
        machine: Entity,
    },
    /// Pack up a rival's `machine`.
    StealMachine {
        machine: Entity,
    },
    /// Carry off a canister with substances that isn't its own, as it does its own.
    TakeCanister {
        canister: Entity,
    },
    /// Keep watch over its operation from `post`, or look there after an alarm.
    Guard {
        post: Vec2,
    },
    /// Shoot down a rival's transport for its load.
    Raid {
        transport: Entity,
    },
    Collect {
        pickup: Entity,
    },
    /// Hold the beam on the derelict `body` until its hatches are all open.
    Salvage {
        body: Entity,
    },
    Mine {
        asteroid: Entity,
    },
    Wander {
        point: Vec2,
    },
}

/// How a pilot gets its prey within range unseen.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmbushApproach {
    /// There is a dark way there.
    CloseIn,
    /// Hold still in the dark until the prey comes.
    LieInWait,
}

/// Why a pilot runs from an enemy.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum FleeReason {
    /// It expects to lose: until the odds have turned.
    Outmatched,
    /// The fight dragged on with a full hold to lose: for a while, then it decides afresh.
    Stalemate,
}

/// How a pilot brings down an enemy whose shield is broken: a heavy last hit blows the ship up
/// and most of what it carries with it ([`crate::ship_end`]).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Finish {
    /// As soon as it can, with all it has.
    Sure,
    /// With the weak hits of `weapon` only, no rockets, so that the ship is left a derelict.
    Careful { weapon: WeaponKind },
}

impl AiGoal {
    /// Whether the pilot fights for this goal, with the best weapon aboard.
    fn fights(self) -> bool {
        self.opponent().is_some()
    }

    /// What it fights for this goal, if it does.
    fn opponent(self) -> Option<Entity> {
        match self {
            AiGoal::ShootSeeker { seeker } => Some(seeker),
            AiGoal::ShootScout { scout, .. } => Some(scout),
            AiGoal::ShootDrone { drone, .. } => Some(drone),
            AiGoal::Flee { threat, .. } => Some(threat),
            AiGoal::Engage { enemy, .. } | AiGoal::TakeCover { enemy, .. } => Some(enemy),
            AiGoal::Ambush { prey, .. } => Some(prey),
            AiGoal::Raid { transport } => Some(transport),
            AiGoal::Idle
            | AiGoal::Search { .. }
            | AiGoal::CallTransport { .. }
            | AiGoal::Evacuate { .. }
            | AiGoal::Stash { .. }
            | AiGoal::SetMachine { .. }
            | AiGoal::TendRig { .. }
            | AiGoal::PackMachine { .. }
            | AiGoal::StealMachine { .. }
            | AiGoal::TakeCanister { .. }
            | AiGoal::Guard { .. }
            | AiGoal::Collect { .. }
            | AiGoal::Salvage { .. }
            | AiGoal::Mine { .. }
            | AiGoal::Wander { .. } => None,
        }
    }

    /// What the pilot does this for, if it can leave it alone and do something else
    /// instead: what it may give up on.
    fn errand(self) -> Option<Entity> {
        match self {
            AiGoal::Stash {
                canister: CarriedCanister::Towed(canister),
            } => Some(canister),
            AiGoal::Collect { pickup } => Some(pickup),
            AiGoal::Salvage { body } => Some(body),
            AiGoal::Mine { asteroid } => Some(asteroid),
            AiGoal::SetMachine { rock, .. } => Some(rock),
            AiGoal::TendRig { rig, .. } => Some(rig),
            AiGoal::PackMachine { machine } | AiGoal::StealMachine { machine } => Some(machine),
            AiGoal::TakeCanister { canister } => Some(canister),
            AiGoal::CallTransport { zone } => Some(zone),
            AiGoal::Idle
            | AiGoal::ShootSeeker { .. }
            | AiGoal::ShootScout { .. }
            | AiGoal::ShootDrone { .. }
            | AiGoal::Flee { .. }
            | AiGoal::Engage { .. }
            | AiGoal::TakeCover { .. }
            | AiGoal::Ambush { .. }
            | AiGoal::Search { .. }
            | AiGoal::Evacuate { .. }
            | AiGoal::Stash {
                canister: CarriedCanister::Mounted(_),
            }
            | AiGoal::Raid { .. }
            | AiGoal::Guard { .. }
            | AiGoal::Wander { .. } => None,
        }
    }

    /// The kind of machine it sets up for this goal, and where on the rock.
    fn machine_to_set(self) -> Option<(MachineKind, Vec2)> {
        if let AiGoal::SetMachine { kind, surface, .. } = self {
            Some((kind, surface))
        } else {
            None
        }
    }

    /// Whether `other` is the same thing to do, though its details may have changed.
    fn same_as(self, other: AiGoal) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
            && self.errand() == other.errand()
            && self.machine_to_set() == other.machine_to_set()
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<AiConfig>()
        .register_type::<AiPilot>()
        .init_resource::<AiConfig>()
        .add_systems(
            FixedUpdate,
            (choose_goals, fly_to_goals, use_items)
                .chain()
                .in_set(SimSet::Input)
                .before(crate::input::sanitize_inputs)
                .run_if(is_authoritative),
        )
        .add_systems(
            FixedUpdate,
            // The server's call, like a ship's end (`ship_end`).
            start_next_runs
                .in_set(SimSet::Destruction)
                // A miner's machines destroyed in this tick no longer stand. These two come after
                // the depots and the rigs.
                .after(crate::sentry::shoot_down_sentries)
                .after(crate::synthesizer::spill_destroyed_synthesizers)
                .run_if(is_authoritative),
        )
        .add_observer(plan_next_run);
}

pub fn spawn_ai_ship(commands: &mut Commands, config: &ShipConfig, position: Vec2) -> Entity {
    let ship = spawn_ship(commands, config, position);
    commands
        .entity(ship)
        .insert((Name::new("AI ship"), AiPilot::default()));
    ship
}

/// Spawn `MatchSettings::ai_count` ships spread over the asteroid field, clear of rocks and
/// other ships, each with a temperament of its own, and a weapon, a fitting and perhaps machines that
/// suit it, from `AiConfig::starting_gear`.
pub(crate) fn spawn_ai_ships(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut rng: ResMut<SimRng>,
    settings: Res<MatchSettings>,
    config: Res<AiConfig>,
    ship_config: Res<ShipConfig>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    asteroids: Query<(&Position, &AsteroidShape)>,
    footprint: Res<MegastructureFootprint>,
    ships: Query<&Position, With<Ship>>,
    hazards: Query<&Position, Or<(With<Mine>, With<Seeker>)>>,
) {
    /// How far (m) from the origin, where the players spawn.
    const FROM_PLAYERS: f32 = 80.0;
    let hazards: Vec<Vec2> = hazards.iter().map(|position| position.0).collect();
    let rocks: Vec<(Vec2, f32)> = asteroids
        .iter()
        .map(|(p, shape)| (p.0, shape.reach()))
        .collect();
    let mut taken: Vec<Vec2> = ships.iter().map(|p| p.0).collect();
    let temperaments = config.deal_temperaments(settings.ai_count, &mut rng);
    for (number, temperament) in (1..).zip(temperaments) {
        // Spread over the interval, so that they don't all think on the same tick.
        let think_offset =
            (number - 1) * config.think_interval_ticks as u64 / settings.ai_count as u64;
        // The first spot clear of everything, or else the one farthest from the hazards
        // that is clear of rocks and ships.
        let mut spot = Vec2::ZERO;
        let mut best: Option<(Vec2, f32)> = None;
        for _ in 0..64 {
            spot = arena.random_point(ArenaPart::Field, 5.0, &mut rng);
            let clear_of_rocks = rocks.iter().all(|(p, r)| p.distance(spot) > r + 4.0)
                && footprint.is_clear(spot, 6.0);
            let clear_of_ships = taken.iter().all(|p| p.distance(spot) > 40.0);
            let clear_of_players = spot.length() > FROM_PLAYERS;
            if !clear_of_rocks || !clear_of_ships || !clear_of_players {
                continue;
            }
            let hazard_distance = nearest_distance(spot, &hazards);
            if hazard_distance > field.hazard_clearance {
                best = None;
                break;
            }
            if best.is_none_or(|(_, distance)| hazard_distance > distance) {
                best = Some((spot, hazard_distance));
            }
        }
        if let Some((farthest, _)) = best {
            spot = farthest;
        }
        taken.push(spot);
        let ship = spawn_ai_ship(&mut commands, &ship_config, spot);
        let gear_odds = config.starting_gear.suited_to(temperament);
        let weapon = gear_odds.roll_weapon(&mut rng);
        let fitting = gear_odds.roll_fitting(&mut rng);
        // One with another weapon carries a cannon as a spare, to fall back on.
        let mut carried = Gear {
            items: gear_odds.roll_items(temperament, &mut rng),
            ..default()
        };
        if weapon != WeaponKind::Cannon {
            carried.weapons.push(WeaponKind::Cannon);
        }
        // Built first (`build_ship`), so the gear goes into the hold the fitting sized.
        commands.entity(ship).insert(fitting.clone());
        let gear = carried.clone();
        commands
            .entity(ship)
            .entry::<Hold>()
            .and_modify(move |mut hold| hold.put_gear(&gear));
        commands.entity(ship).insert((
            Name::new(format!("AI {number}")),
            AiPilot {
                temperament,
                next_think_tick: tick.0 + 1 + think_offset,
                ..default()
            },
            Weapons::new(weapon),
            Loadout {
                fitting: LoadoutFitting::whole(&fitting),
                own_weapon: Some(weapon),
                carried,
            },
        ));
    }
}
