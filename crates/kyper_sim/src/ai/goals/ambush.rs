//! Ambushes (PLAN §8): a pilot that sees a rival which can't see it, by all it can tell,
//! gets close in the dark, or waits there for it, and opens fire first.

use bevy::prelude::*;

use super::finish::kill_credits;
use super::{GoalWorld, Situation, outmatched};
use crate::ai::combat::medium_distance;
use crate::ai::{AiGoal, AmbushApproach};
use crate::drill::Drill;
use crate::weapon::HitSurface;

/// Stalk the most promising rival in sight, until the pilot is close enough to strike
/// ([`super::engage`] takes over), thinks it is noticed, or has waited long enough.
/// One on its way out, or with a hold full enough for it (`spare_secs` left), only
/// ambushes who comes to it.
pub(super) fn ambush(situation: &Situation, world: &GoalWorld, spare_secs: f32) -> Option<AiGoal> {
    let (tick, config, here) = (world.tick.0, &world.config, situation.here);
    let fighting = matches!(
        situation.goal,
        AiGoal::Engage { .. } | AiGoal::TakeCover { .. }
    );
    if fighting || situation.stationary {
        return None;
    }
    let leaving = spare_secs <= 0.0
        || situation.fill >= situation.evacuate_fill
        || matches!(
            situation.goal,
            AiGoal::CallTransport { .. } | AiGoal::Evacuate { .. }
        );
    let strike_range = strike_range(situation, world);
    let (prey, approach, _) = situation
        .sight
        .visible
        .iter()
        .filter(|&&prey| !situation.gave_up_on(prey))
        .filter_map(|&prey| {
            let (position, .., guard) = world.ships.get(prey).ok()?;
            if guard.is_none() && !situation.judgement.is_enemy(prey) {
                return None;
            }
            let distance = position.0.distance(here);
            let rich = is_rich(situation, prey, position.0, world);
            let near = distance <= config.engage_range;
            let range = match (leaving, rich) {
                (true, _) => config.engage_range,
                (false, true) => config.rich_prey_range * situation.leanings.ambush_range,
                (false, false) => config.ambush_range * situation.leanings.ambush_range,
            };
            // Guards come in squads, so only for a data core, and only with odds to spare.
            if (guard.is_some() && !rich) || distance > range || distance <= strike_range {
                return None;
            }
            let margin = if near && guard.is_none() {
                1.0
            } else {
                config.ambush_margin
            };
            // Farther off, there is time to go quiet and vanish first.
            let exposed = near && situation.exposed;
            if world.hiding.could_see(position.0, here, exposed)
                || outmatched(situation, world, prey, margin)
            {
                return None;
            }
            let approach = approach(situation, world, prey, position.0, strike_range, rich)?;
            // Something to gain is worth a longer way.
            let cost = if rich { distance * 0.5 } else { distance };
            Some((prey, approach, cost))
        })
        .min_by(|a, b| a.2.total_cmp(&b.2))?;
    let (fire_from_tick, until_tick) = if let AiGoal::Ambush {
        prey: stalked,
        fire_from_tick,
        until_tick,
        ..
    } = situation.goal
        && stalked == prey
    {
        (fire_from_tick, until_tick)
    } else {
        (
            tick + config.reaction_ticks as u64,
            tick + situation.leanings.patient_ticks(config.ambush_ticks),
        )
    };
    Some(AiGoal::Ambush {
        prey,
        approach,
        fire_from_tick,
        until_tick,
    })
}

/// How close (m) it gets before it opens fire: where most shots land, but outside of where a
/// ship in the dark is seen.
fn strike_range(situation: &Situation, world: &GoalWorld) -> f32 {
    medium_distance(
        situation.arsenal.against(HitSurface::Shield),
        &world.weapon_configs,
        &world.config,
    )
}

/// Whether beating the ship at `position` promises more than its gear, by what anyone sees: it
/// is drilling, its transport is there, or it carries enough that the pilot would get
/// (of a Guard, a data core).
fn is_rich(situation: &Situation, prey: Entity, position: Vec2, world: &GoalWorld) -> bool {
    /// This close (m) to its transport it is loading it, or about to.
    const BY_TRANSPORT: f32 = 40.0;
    let drilling = world
        .ship_moves
        .get(prey)
        .is_ok_and(|(_, clamp)| matches!(clamp.drill(), Drill::Drilling { .. }));
    drilling
        || kill_credits(situation, world, prey) >= world.config.precious_cargo
        || world.transports.iter().any(|(_, transport, at, ..)| {
            transport.caller == prey && at.0.distance(position) <= BY_TRANSPORT
        })
}

/// Close in if the way to where it strikes from is dark all along; otherwise wait in the dark
/// for a prey that comes this way or passes near. One near and busy won't come: better to go
/// for it openly.
fn approach(
    situation: &Situation,
    world: &GoalWorld,
    prey: Entity,
    position: Vec2,
    strike_range: f32,
    rich: bool,
) -> Option<AmbushApproach> {
    /// It comes this way at this speed (m/s) or faster.
    const COMING: f32 = 2.0;
    let here = situation.here;
    let towards = (position - here).normalize_or(Vec2::X);
    let strike_from = position - towards * strike_range;
    if !world
        .hiding
        .could_see_on_the_way(position, here, strike_from)
    {
        return Some(AmbushApproach::CloseIn);
    }
    let (velocity, _) = world.ship_moves.get(prey).ok()?;
    let coming = velocity.dot(-towards) >= COMING;
    let near = here.distance(position) <= world.config.engage_range;
    (world.hiding.is_dark(here) && (coming || near && !rich)).then_some(AmbushApproach::LieInWait)
}
