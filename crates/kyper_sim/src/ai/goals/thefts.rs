//! Raids on rivals' mining operations, as jobs ([`super::jobs`]): pack up a machine that isn't
//! the pilot's, or carry off a full canister. Peaceful pilots take only canisters that are
//! nobody's.

use avian2d::prelude::Position;
use bevy::prelude::*;

use super::jobs::{Job, approach_secs, reach};
use super::operation::is_rivals;
use super::{GoalWorld, Situation};
use crate::TICK_HZ;
use crate::ai::flying::PackingAccess;
use crate::ai::sentries::KnownSentry;
use crate::ai::{AiGoal, Stance};
use crate::hold::Thing;
use crate::mooring::berths_taken;

/// Whether a sentry in sight that `owner` set covers `spot`: it turns on whoever takes something
/// of its owner's there.
fn is_guarded(situation: &Situation, world: &GoalWorld, owner: &Name, spot: Vec2) -> bool {
    situation.sight.visible.iter().any(|&entity| {
        world
            .sentries
            .get(entity)
            .is_ok_and(|(machine, _, position, rotation, velocity, spin)| {
                machine.is_working()
                    && machine.owner.is(owner)
                    && KnownSentry::seen(entity, *world.tick, position, rotation, velocity, spin)
                        .reaches(
                            &world.sentry_config,
                            *world.tick,
                            spot,
                            world.config.errand_secs,
                        )
            })
    })
}

/// Rivals' machines in sight that the pilot has a use for and that no sentry of theirs covers.
pub(super) fn machines(situation: &Situation, world: &GoalWorld) -> impl Iterator<Item = Job> {
    let config = &world.config;
    let steals = match situation.leanings.stance {
        Stance::Hostile => true,
        Stance::Peaceful => false,
    };
    let range = reach(config.raid_range, situation.leanings.raiding);
    let steal_secs = world.machine_config.steal_ticks as f32 / TICK_HZ as f32;
    situation
        .sight
        .visible
        .iter()
        .filter(move |_| steals)
        .filter_map(move |&entity| {
            let (_, machine, position) = world.machines.get(entity).ok()?;
            let owner = machine.owner.ship()?;
            let rotation = world.rotations.get(entity).ok()?;
            // Where it holds still to pack it up. A sentry at work always covers that.
            let body = world.machine_bodies.of(machine.kind);
            let PackingAccess { station, .. } = PackingAccess::to(
                machine.kind,
                body,
                position,
                rotation,
                &berths_taken(
                    entity,
                    world.canisters.iter().map(|(_, canister, _)| canister),
                ),
                situation.here,
                config,
            );
            if !is_rivals(situation.name, machine)
                || station.distance(situation.here) > range
                || is_guarded(situation, world, owner, station)
            {
                return None;
            }
            let credits = situation.sense.gain_of(Thing::Item(machine.kind.item()));
            (credits > 0.0).then(|| Job {
                goal: AiGoal::StealMachine { machine: entity },
                site: station,
                credits,
                secs: approach_secs(situation, world, station, 0.0) + steal_secs,
                appeal: situation.leanings.raiding,
            })
        })
}

/// Canisters with substances in sight that aren't the pilot's own, if it has a mount or room for
/// them. Those it takes from a rival's machines count as raids, and so do the ones that are
/// nobody's any more: that is what a canister becomes once a thief has it on the beam.
pub(super) fn canisters(situation: &Situation, world: &GoalWorld) -> impl Iterator<Item = Job> {
    /// Time (s) to beam a canister and reel it in.
    const REEL_IN_SECS: f32 = 4.0;
    let config = &world.config;
    let range = reach(config.collect_range, situation.leanings.raiding);
    let has_mount = situation.mounts.has_free_mount();
    world
        .canisters
        .iter()
        .filter_map(move |(entity, canister, position): (_, _, &Position)| {
            let owner = canister.custody.owner();
            if position.0.distance(situation.here) > range
                || owner == Some(situation.name)
                || !situation
                    .judgement
                    .may_take(situation.name, &canister.custody)
                || !situation.sight.visible.contains(&entity)
                || owner.is_some_and(|owner| is_guarded(situation, world, owner, position.0))
            {
                return None;
            }
            let mut left = canister.substances;
            let (taken, unload_secs) = if has_mount {
                (left, 0.0)
            } else {
                let taken = left.take(situation.substance_room);
                let ticks = taken.units() * world.canister_config.fill_ticks;
                (taken, ticks as f32 / TICK_HZ as f32)
            };
            (!taken.is_empty()).then(|| Job {
                goal: AiGoal::TakeCanister { canister: entity },
                site: position.0,
                credits: taken.credits() as f32,
                secs: approach_secs(situation, world, position.0, config.mining_standoff)
                    + REEL_IN_SECS
                    + unload_secs,
                appeal: situation.leanings.raiding,
            })
        })
}
