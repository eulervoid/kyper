//! The mining rig a pilot carries, as jobs ([`super::jobs`]): set it on a rock that pays,
//! then come back for its canisters, and pack it up before leaving the arena. The pilot
//! remembers one rig at a time ([`OwnRig`]). Pilots use mining rigs only, no compressing ones.

use bevy::prelude::*;

use super::jobs::{Job, approach_secs, best_rock_to_drill, is_open};
use super::{GoalWorld, Situation, nearest};
use crate::TICK_HZ;
use crate::ai::{AiConfig, AiGoal, OwnRig};
use crate::crystal::{CrystalDeposit, DepositKind};
use crate::drill::DrillConfig;
use crate::hold::Thing;
use crate::item::ItemKind;
use crate::light::Sight;
use crate::machine::{Machine, MachineKind};
use crate::match_loop::DeathRule;
use crate::rig::{RigConfig, RigKind};
use crate::survey::Survey;

/// The units a pilot waits for before it comes back to a rig on crystals of `kind`.
fn units_per_visit(config: &AiConfig, rig_config: &RigConfig, kind: DepositKind) -> u32 {
    config.rig_canisters_per_visit * rig_config.canister_units(kind)
}

/// How long (ticks) a rig takes to push out `units`, alone on a rock with `deposit`: how rich
/// it is shows.
fn drilling_ticks(
    rig_config: &RigConfig,
    drill_config: &DrillConfig,
    deposit: &CrystalDeposit,
    units: u32,
) -> u64 {
    let rate = rig_config.rate(RigKind::Mining, deposit.kind, drill_config);
    let secs = units as f32 / deposit.yield_to(rate, rate).max(1e-6);
    (secs * TICK_HZ as f32) as u64
}

/// How long (ticks) a rig on a rock with `deposit` takes to push out what a visit is worth.
pub(in crate::ai) fn ticks_to_first_visit(
    config: &AiConfig,
    rig_config: &RigConfig,
    drill_config: &DrillConfig,
    deposit: &CrystalDeposit,
) -> u64 {
    let units = units_per_visit(config, rig_config, deposit.kind);
    drilling_ticks(rig_config, drill_config, deposit, units)
}

/// The units a second that all rigs on `rock` together could drill out of crystals of `kind`.
pub(super) fn rigs_rate(world: &GoalWorld, rock: Entity, kind: DepositKind) -> f32 {
    world
        .rigs
        .iter()
        .filter(|(_, rig)| drills_on(rig, rock))
        .map(|(_, rig)| match rig.kind {
            MachineKind::Rig(rig) => world.rig_config.rate(rig, kind, &world.drill_config),
            MachineKind::CanisterDepot | MachineKind::Synthesizer | MachineKind::Sentry => 0.0,
        })
        .sum()
}

/// Whether `rig` drills on `rock`.
fn drills_on(rig: &Machine, rock: Entity) -> bool {
    rig.rock() == Some(rock)
}

/// The rig the pilot named `name` set, while it drills on `rock`.
fn own_rig_on(name: &Name, rock: Entity, world: &GoalWorld) -> Option<Entity> {
    world
        .rigs
        .iter()
        .find(|(_, rig)| rig.owner.is(name) && drills_on(rig, rock))
        .map(|(entity, _)| entity)
}

/// Whether `source` is a rig the pilot named `name` set itself.
pub(super) fn is_own_rig(name: &Name, world: &GoalWorld, source: Entity) -> bool {
    world
        .rigs
        .get(source)
        .is_ok_and(|(_, rig)| rig.owner.is(name))
}

/// What a pilot at `here` still wants of the `rig` it set: `None` once its rock is gone, or
/// it is back there and finds neither a canister nor its rig still drilling. If the rig needs
/// more time, it visits again later.
pub(super) fn look_after(
    name: &Name,
    rig: OwnRig,
    here: Vec2,
    sight: &Sight,
    survey: &Survey,
    world: &GoalWorld,
) -> Option<OwnRig> {
    let (_, rock_position, ..) = world.rocks.get(rig.rock).ok()?;
    let deposit = world.known_deposit(survey, rig.rock)?;
    let there = rock_position.0.distance(here) <= world.config.rig_visit_radius * 0.5;
    if !there
        || world.tick.0 < rig.visit_from_tick
        || canister_in_sight(rock_position.0, here, sight, world).is_some()
    {
        return Some(rig);
    }
    own_rig_on(name, rig.rock, world).map(|_| OwnRig {
        visit_from_tick: world.tick.0 + canister_ticks(world, &deposit),
        ..rig
    })
}

/// How long (ticks) a rig on a rock with `deposit` takes to fill a canister.
fn canister_ticks(world: &GoalWorld, deposit: &CrystalDeposit) -> u64 {
    let units = world.rig_config.canister_units(deposit.kind);
    drilling_ticks(&world.rig_config, &world.drill_config, deposit, units)
}

/// The nearest canister with crystals in sight near a rig's rock.
fn canister_in_sight(rock: Vec2, here: Vec2, sight: &Sight, world: &GoalWorld) -> Option<Entity> {
    nearest(
        here,
        world
            .canisters
            .iter()
            .filter(|(entity, canister, position)| {
                !canister.crystals.is_empty()
                    && sight.visible.contains(entity)
                    && position.0.distance(rock) <= world.config.rig_visit_radius
            })
            .map(|(entity, _, position)| (entity, position.0)),
    )
    .map(|(canister, _)| canister)
}

/// The rocks in reach for the rig the pilot carries, one rig at a time, while it knows of no
/// enemy about and there is time to come back for the canisters. The rig drills by itself, so
/// it costs only the way there and the visit. The rock that pays best it keeps for its own
/// drill, so both work at once: a rig on the only rock in reach leaves the pilot idle.
pub(super) fn settings(
    situation: &Situation,
    world: &GoalWorld,
    spare_secs: f32,
) -> impl Iterator<Item = Job> {
    let config = &world.config;
    let ready = situation.hold.count(ItemKind::MiningRig) > 0
        && situation.rig.is_none()
        && situation.enemies.is_empty();
    // On its way to set the rig it stays with that rock, though it nears it and could now
    // drill it with less of a way.
    let chosen = if let AiGoal::SetRig { rock } = situation.goal {
        Some(rock)
    } else {
        None
    };
    let own_rock = best_rock_to_drill(situation, world, spare_secs, chosen);
    world
        .known_deposits(situation.survey)
        .filter(move |(rock, position, _)| {
            let is_free = !world.rigs.iter().any(|(_, rig)| drills_on(rig, *rock));
            ready
                && is_free
                && own_rock.is_some_and(|own_rock| own_rock != *rock)
                && position.distance(situation.here) <= config.mine_range
        })
        .filter_map(move |(rock, position, deposit)| {
            let units = units_per_visit(config, &world.rig_config, deposit.kind);
            let drilling_ticks =
                drilling_ticks(&world.rig_config, &world.drill_config, &deposit, units);
            let drilling_secs = drilling_ticks as f32 / TICK_HZ as f32;
            let secs = approach_secs(situation, world, position, config.mining_standoff)
                + config.rig_visit_secs;
            (secs + drilling_secs <= spare_secs).then(|| Job {
                goal: AiGoal::SetRig { rock },
                site: position,
                credits: (units * deposit.kind.credits()) as f32,
                secs,
            })
        })
}

/// With the hold full enough to leave, first by its rig for the canisters that are due by
/// the time it gets there. Not once it is on its way out.
pub(super) fn fetch_before_leaving(
    situation: &Situation,
    world: &GoalWorld,
    spare_secs: f32,
) -> Option<AiGoal> {
    let config = &world.config;
    let leaving = matches!(
        situation.goal,
        AiGoal::CallTransport { .. } | AiGoal::Evacuate { .. }
    );
    let rig = situation.rig?;
    if leaving || situation.fill < situation.evacuate_fill || !situation.enemies.is_empty() {
        return None;
    }
    let due_secs = rig.visit_from_tick.saturating_sub(world.tick.0) as f32 / TICK_HZ as f32;
    let job = visit(situation, world, rig.visit_from_tick.max(world.tick.0))?;
    (due_secs <= job.secs && job.secs.max(due_secs + config.rig_visit_secs) <= spare_secs)
        .then_some(job.goal)
}

/// Before the pilot leaves, with its hold full enough or its time nearly up, back to its rig to
/// pack it up, if there is time and it is worth more than what it has to throw out for it and
/// the risk of going there. Not once it is on its way out, nor if it stays in the arena.
pub(super) fn pack_before_leaving(
    situation: &Situation,
    world: &GoalWorld,
    spare_secs: f32,
) -> Option<AiGoal> {
    let config = &world.config;
    let leaving = matches!(
        situation.goal,
        AiGoal::CallTransport { .. } | AiGoal::Evacuate { .. }
    );
    let packing = matches!(situation.goal, AiGoal::PackRig { .. });
    let stays = match world.settings.death_rule {
        DeathRule::Permadeath => false,
        DeathRule::Respawn => true,
    };
    let rock = situation.rig?.rock;
    if leaving || stays || !situation.enemies.is_empty() {
        return None;
    }
    let rig = own_rig_on(situation.name, rock, world)?;
    let (_, rock_position, ..) = world.rocks.get(rock).ok()?;
    let approach = approach_secs(
        situation,
        world,
        rock_position.0,
        config.mining_standoff * 2.0,
    );
    let job = Job {
        goal: AiGoal::PackRig { rig },
        site: rock_position.0,
        credits: situation.sense.gain_of(Thing::Item(ItemKind::MiningRig)),
        // It may have to come all the way back.
        secs: approach * 2.0 + world.machine_config.pack_ticks as f32 / TICK_HZ as f32,
    };
    let time_to_go = packing
        || situation.fill >= situation.evacuate_fill
        || spare_secs - job.secs <= config.rig_pack_window_secs;
    (time_to_go
        && job.secs <= spare_secs
        && is_open(&job, situation, world)
        && job.pay(situation, world) > 0.0)
        .then_some(job.goal)
}

/// Back to its rig once canisters are due, for as many as it reckons are out by `tick` and it
/// has mounts and room in the hold for: the longer it waits, the more the trip pays.
pub(super) fn visit(situation: &Situation, world: &GoalWorld, tick: u64) -> Option<Job> {
    let config = &world.config;
    let rig = situation.rig?;
    let (_, rock_position, ..) = world.rocks.get(rig.rock).ok()?;
    let deposit = world.known_deposit(situation.survey, rig.rock)?;
    let overdue_ticks = tick.checked_sub(rig.visit_from_tick)?;
    let canister_units = world.rig_config.canister_units(deposit.kind);
    let more_canisters = (overdue_ticks / canister_ticks(world, &deposit).max(1)) as u32;
    let out = units_per_visit(config, &world.rig_config, deposit.kind)
        .saturating_add(more_canisters.saturating_mul(canister_units));
    let free_mounts = situation
        .mounts
        .slots()
        .iter()
        .filter(|slot| slot.is_none())
        .count() as u32;
    let units = out.min(free_mounts * canister_units + situation.crystal_room);
    (units > 0).then(|| Job {
        goal: AiGoal::TendRig {
            rock: rig.rock,
            canister: canister_in_sight(rock_position.0, situation.here, situation.sight, world),
        },
        site: rock_position.0,
        credits: (units * deposit.kind.credits()) as f32,
        secs: approach_secs(
            situation,
            world,
            rock_position.0,
            config.mining_standoff * 2.0,
        ) + config.rig_visit_secs,
    })
}
