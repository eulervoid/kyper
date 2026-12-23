//! The mining rig a pilot carries, as jobs ([`super::jobs`]): set it on a rock that pays,
//! then come back for its canisters. The pilot remembers one rig at a time ([`OwnRig`]).

use bevy::prelude::*;

use super::jobs::{Job, approach_secs, best_rock_to_drill};
use super::{GoalWorld, Situation, nearest};
use crate::TICK_HZ;
use crate::ai::{AiConfig, AiGoal, OwnRig};
use crate::crystal::{CrystalConfig, CrystalKind};
use crate::item::ItemKind;
use crate::light::Sight;
use crate::rig::{MiningRig, RigConfig, RigState};

/// How many units a pilot reckons it gets out of a rock with crystals of `kind`, mining it at
/// `efficiency`: how much is left doesn't show.
pub(super) fn expected_units(config: &CrystalConfig, kind: CrystalKind, efficiency: f32) -> u32 {
    let reserve = config.reserve(kind);
    ((reserve.start() + reserve.end()) as f32 / 2.0 * efficiency) as u32
}

/// The units a pilot waits for before it comes back to a rig on crystals of `kind`.
fn units_per_visit(
    config: &AiConfig,
    rig_config: &RigConfig,
    crystal_config: &CrystalConfig,
    kind: CrystalKind,
) -> u32 {
    (config.rig_canisters_per_visit * rig_config.canister_units).min(expected_units(
        crystal_config,
        kind,
        rig_config.efficiency,
    ))
}

/// How long (ticks) a rig on crystals of `kind` takes to push out what a visit is worth.
pub(in crate::ai) fn ticks_to_first_visit(
    config: &AiConfig,
    rig_config: &RigConfig,
    crystal_config: &CrystalConfig,
    kind: CrystalKind,
) -> u64 {
    units_per_visit(config, rig_config, crystal_config, kind) as u64 * rig_config.unit_ticks as u64
}

/// Whether `rig` drills on `rock`.
fn drills_on(rig: &MiningRig, rock: Entity) -> bool {
    match rig.state {
        RigState::Drilling { weld, .. } => weld.asteroid == rock,
        RigState::Loose => false,
    }
}

/// Whether `source` is the rig the pilot set itself.
pub(super) fn is_own_rig(own_rig: Option<OwnRig>, world: &GoalWorld, source: Entity) -> bool {
    own_rig.is_some_and(|own| {
        world
            .rigs
            .get(source)
            .is_ok_and(|rig| drills_on(rig, own.rock))
    })
}

/// What a pilot at `here` still wants of the `rig` it set: `None` once its rock is gone, or
/// it is back there and finds neither a canister nor a rig still drilling. If the rig needs
/// more time, it visits again later.
pub(super) fn look_after(
    rig: OwnRig,
    here: Vec2,
    sight: &Sight,
    world: &GoalWorld,
) -> Option<OwnRig> {
    let (_, rock_position, deposit, ..) = world.asteroids.get(rig.rock).ok()?;
    let there = rock_position.0.distance(here) <= world.config.rig_visit_radius * 0.5;
    if !there
        || world.tick.0 < rig.visit_from_tick
        || canister_in_sight(rock_position.0, here, sight, world).is_some()
    {
        return Some(rig);
    }
    let drills = deposit.reserve > 0 && world.rigs.iter().any(|other| drills_on(other, rig.rock));
    drills.then(|| OwnRig {
        visit_from_tick: world.tick.0 + canister_ticks(world),
        ..rig
    })
}

/// How long (ticks) a rig takes to fill a canister.
fn canister_ticks(world: &GoalWorld) -> u64 {
    world.rig_config.canister_units as u64 * world.rig_config.unit_ticks as u64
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
        .asteroids
        .iter()
        .filter(move |(rock, position, deposit, ..)| {
            let is_free = !world.rigs.iter().any(|rig| drills_on(rig, *rock));
            ready
                && is_free
                && own_rock.is_some_and(|own_rock| own_rock != *rock)
                && deposit.reserve > 0
                && position.0.distance(situation.here) <= config.mine_range
        })
        .filter_map(move |(rock, position, deposit, ..)| {
            let units = units_per_visit(
                config,
                &world.rig_config,
                &world.crystal_config,
                deposit.kind,
            );
            let drilling_secs = (units * world.rig_config.unit_ticks) as f32 / TICK_HZ as f32;
            let secs = approach_secs(situation, world, position.0, config.mining_standoff)
                + config.rig_visit_secs;
            (secs + drilling_secs <= spare_secs).then(|| Job {
                goal: AiGoal::SetRig { rock },
                site: position.0,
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

/// Back to its rig once canisters are due, for as many as it reckons are out by `tick` and it
/// has mounts and room in the hold for: the longer it waits, the more the trip pays.
pub(super) fn visit(situation: &Situation, world: &GoalWorld, tick: u64) -> Option<Job> {
    let config = &world.config;
    let rig = situation.rig?;
    let (_, rock_position, deposit, ..) = world.asteroids.get(rig.rock).ok()?;
    let overdue_ticks = tick.checked_sub(rig.visit_from_tick)?;
    let canister_units = world.rig_config.canister_units;
    let more_canisters = (overdue_ticks / canister_ticks(world).max(1)) as u32;
    let out = units_per_visit(
        config,
        &world.rig_config,
        &world.crystal_config,
        deposit.kind,
    )
    .saturating_add(more_canisters.saturating_mul(canister_units))
    .min(expected_units(
        &world.crystal_config,
        deposit.kind,
        world.rig_config.efficiency,
    ));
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
