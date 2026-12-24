//! When a pilot leaves the arena and by which zone: with a full hold, or while there is
//! still time to get out before the match ends, or, with cargo worth it, before the
//! Guards' Lockdown.

use bevy::prelude::*;

use super::jobs::work_begun;
use super::operation::is_loaded;
use super::{GoalWorld, Situation, nearest};
use crate::TICK_HZ;
use crate::ai::AiGoal;
use crate::ai::routes::{KnownDangers, Route};
use crate::arena::ArenaPart;
use crate::guards::{GuardAlert, GuardSchedule};
use crate::input::CarriedCanister;
use crate::item::ItemKind;
use crate::match_loop::DeathRule;

/// How a pilot gets out from here.
#[derive(Debug, Clone, Copy)]
pub(super) enum WayOut {
    /// Our transport is coming, or still takes cargo as it leaves.
    Coming { transport: Entity },
    /// Call one in `zone`; it is out of the arena in about `secs` from now.
    Call { zone: Entity, secs: f32 },
    /// After a blocked lane, until the beacon can be used again, or without a zone.
    None,
}

impl WayOut {
    pub(super) fn goal(self) -> Option<AiGoal> {
        match self {
            WayOut::Coming { transport } => Some(AiGoal::Evacuate { transport }),
            WayOut::Call { zone, .. } => Some(AiGoal::CallTransport { zone }),
            WayOut::None => None,
        }
    }
}

/// One transport per ship: meet ours, otherwise call one.
pub(super) fn way_out(situation: &Situation, world: &GoalWorld) -> WayOut {
    let tick = *world.tick;
    let ours = world.transports.iter().find(|(_, transport, ..)| {
        transport.caller == situation.ship
            && (transport.holds_off_caller(tick) || transport.state.takes_cargo(tick.0))
    });
    match ours {
        Some((transport, ours, ..))
            if ours.is_coming_for_caller() || ours.state.takes_cargo(tick.0) =>
        {
            WayOut::Coming { transport }
        }
        Some(_) => WayOut::None,
        None => best_zone(situation, world),
    }
}

/// The zone with the shortest and least dangerous route, counting the enemies known near it and the rival
/// transports called there as a detour each; of those it can't get out by in time, the
/// quickest.
fn best_zone(situation: &Situation, world: &GoalWorld) -> WayOut {
    let config = &world.config;
    let heading_for = if let AiGoal::CallTransport { zone } = situation.goal {
        Some(zone)
    } else {
        None
    };
    let dangers = KnownDangers {
        sentries: situation.sentries,
        enemies: &situation.enemies,
    };
    let match_secs = secs_until(world, world.running.end_tick());
    world
        .zones
        .iter()
        .filter(|(entity, _)| !situation.gave_up_on(*entity))
        .map(|(entity, zone)| {
            let Route {
                length: route,
                danger,
            } = world.routes.route(situation.here, zone.centre(), dangers);
            let enemies = situation
                .enemies
                .iter()
                .filter(|enemy| enemy.distance(zone.centre()) <= config.zone_danger_range)
                .count();
            let rivals = world
                .transports
                .iter()
                .filter(|(_, transport, ..)| {
                    transport.caller != situation.ship && zone.contains(transport.beacon)
                })
                .count();
            let stay = if heading_for == Some(entity) {
                config.zone_stickiness
            } else {
                0.0
            };
            let detour = (enemies + rivals) as f32 * config.zone_danger_cost
                + danger * config.route_danger_cost;
            let secs = extraction_secs(situation, world, route, zone.centre());
            // Too late for a detour: only the time counts.
            let late = secs > match_secs;
            let cost = if late { route } else { route + detour } - stay;
            (entity, secs, late, cost)
        })
        .min_by(|a, b| a.2.cmp(&b.2).then(a.3.total_cmp(&b.3)))
        .map_or(WayOut::None, |(zone, secs, ..)| WayOut::Call { zone, secs })
}

/// How long (s) an extraction takes by a zone at `centre`, `route` (m) away: fly there, hold
/// the beacon, wait for the warp-in, dock, and fly out aboard to the arena edge, where the
/// cargo is banked. With less thrust left, the way there takes longer.
fn extraction_secs(situation: &Situation, world: &GoalWorld, route: f32, centre: Vec2) -> f32 {
    let (config, transport) = (&world.config, &world.transport_config);
    let ticks = transport.beacon_hold_ticks + transport.telegraph_ticks;
    let to_edge = world.arena.distance_to_edge(ArenaPart::Whole, centre);
    let flight_out = to_edge / transport.departure_speed
        // Lost speeding up from a standstill.
        + transport.departure_speed / (2.0 * transport.departure_accel);
    // From a standstill, the time for a distance goes with the root of the thrust.
    let travel_speed = config.travel_speed * situation.forward_left.sqrt().max(0.2);
    route / travel_speed + ticks as f32 / TICK_HZ as f32 + config.docking_secs + flight_out
}

fn secs_until(world: &GoalWorld, tick: u64) -> f32 {
    tick.saturating_sub(world.tick.0) as f32 / TICK_HZ as f32
}

/// How long (s) the pilot can go on before it has to leave to get out in time: before the
/// match ends, or, with cargo worth it, before the Lockdown.
pub(super) fn spare_secs(situation: &Situation, world: &GoalWorld, way_out: WayOut) -> f32 {
    let end = secs_until(world, world.running.end_tick());
    let WayOut::Call { secs, .. } = way_out else {
        return end;
    };
    let deadline = if situation.cargo_credits >= world.config.precious_cargo {
        secs_to_lockdown(world).map_or(end, |lockdown| lockdown.min(end))
    } else {
        end
    };
    deadline - secs - world.config.leave_margin_secs
}

/// Seconds until the alert rises to Lockdown (0 once it has), `None` if it doesn't rise.
fn secs_to_lockdown(world: &GoalWorld) -> Option<f32> {
    match world.running.guards {
        GuardSchedule::Absent | GuardSchedule::Fixed(_) => None,
        GuardSchedule::Clock => {
            let share = GuardAlert::Lockdown.starts_at(&world.guard_config);
            let into = (share as f64 * world.running.length_ticks as f64) as u64;
            Some(secs_until(world, world.running.start_tick + into))
        }
    }
}

/// Whether the ship has lost so much thrust that it had better go home while it still can,
/// with no repair kit to help it. Without any thrust there is no going home.
fn is_crippled(situation: &Situation, world: &GoalWorld) -> bool {
    situation.thrust_left < world.config.leave_crippled_below
        && situation.forward_left > 0.0
        && situation.hold.count(ItemKind::RepairKit) == 0
}

/// Leave with the hold full enough, or the ship crippled (once a hatch half open is done) or when time is up
/// (`spare_secs`), and once on the way out, stay at it.
pub(super) fn leave(
    situation: &Situation,
    world: &GoalWorld,
    way_out: WayOut,
    spare_secs: f32,
) -> Option<AiGoal> {
    let leaves = has_something_to_save(situation, world)
        && match way_out {
            WayOut::Coming { .. } => true,
            WayOut::Call { .. } => {
                let hatch_open =
                    matches!(situation.goal, AiGoal::Salvage { .. }) && work_begun(situation);
                matches!(situation.goal, AiGoal::CallTransport { .. })
                    || spare_secs <= 0.0
                    || (is_crippled(situation, world) && !hatch_open)
                    // Its machines are packed up.
                    || matches!(situation.goal, AiGoal::PackMachine { .. })
                    || (is_loaded(situation) && !hatch_open)
            }
            WayOut::None => false,
        };
    way_out.goal().filter(|_| leaves)
}

/// A ship that leaves by permadeath rules saves itself and its gear; one that stays behind
/// only banks its crystals and valuables.
fn has_something_to_save(situation: &Situation, world: &GoalWorld) -> bool {
    match world.settings.death_rule {
        DeathRule::Permadeath => true,
        DeathRule::Respawn => {
            !situation.hold.crystals().is_empty() || !situation.hold.valuables().is_empty()
        }
    }
}

/// With nothing left worth the risk or the way, bank cargo that is worth it rather than
/// carry it about.
pub(super) fn leave_with_precious_cargo(
    situation: &Situation,
    world: &GoalWorld,
    way_out: WayOut,
) -> Option<AiGoal> {
    way_out.goal().filter(|_| {
        situation.cargo_credits >= world.config.precious_cargo
            && has_something_to_save(situation, world)
    })
}

/// No transport to be had: put the hold somewhere safer than the ship, a canister on a mount
/// first (no trip), else the nearest loose one (reeled onto a free mount once beamed,
/// `flying::stash`). With the hold full enough, or, once at it, until the hold is empty.
pub(super) fn stash(situation: &Situation, world: &GoalWorld, way_out: WayOut) -> Option<AiGoal> {
    let config = &world.config;
    let no_transport = match way_out {
        WayOut::None => true,
        WayOut::Coming { .. } | WayOut::Call { .. } => false,
    };
    let canister_config = &world.canister_config;
    let mounted_with_room = situation
        .mounts
        .mounted()
        .find(|(_, canister)| canister.crystals.units() < canister_config.capacity)
        .map(|(mount, _)| (CarriedCanister::Mounted(mount), 0.0));
    mounted_with_room
        .or_else(|| {
            nearest(
                situation.here,
                world
                    .canisters
                    .iter()
                    .filter(|(entity, canister, position)| {
                        canister.has_room(canister_config)
                            && situation
                                .judgement
                                .may_take(situation.name, &canister.custody)
                            && !situation.gave_up_on(*entity)
                            && !situation.is_covered(world, position.0)
                    })
                    .map(|(e, _, p)| (e, p.0)),
            )
            .map(|(canister, distance)| (CarriedCanister::Towed(canister), distance))
        })
        .filter(|(_, distance)| {
            no_transport
                && !situation.hold.crystals().is_empty()
                && *distance <= config.collect_range
        })
        .filter(|_| {
            situation.fill >= situation.evacuate_fill
                || matches!(situation.goal, AiGoal::Stash { .. })
        })
        .map(|(canister, _)| AiGoal::Stash { canister })
}
