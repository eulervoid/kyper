//! The machines a pilot sets up, as goals (PLAN §8): a mining rig on a rock that pays, and with
//! more machines aboard an operation round it: its other rigs, its canister depot and its sentry.
//! It fetches the canisters, stands guard while there is nothing else to do, and packs it all up
//! before it leaves the arena. Pilots use mining rigs only, no compressing ones, and no
//! synthesizers.
//!
//! A pilot knows its machines as a player does: where it set them, and by their alarms when one
//! is destroyed or stolen.

use bevy::prelude::*;

use super::jobs::{Job, approach_secs, best_rock_to_drill, is_open};
use super::{GoalWorld, Situation, nearest};
use crate::TICK_HZ;
use crate::ai::flying::{RockSurface, safe_surface};
use crate::ai::{AiGoal, NoRoom, OwnMachine};
use crate::extraction_zone::clear_of_zones;
use crate::hold::{Hold, Thing};
use crate::light::Sight;
use crate::machine::{Machine, MachineKind, MachineSpot};
use crate::rig::RigKind;
use crate::substance::{DepositKind, SubstanceDeposit};
use crate::survey::Survey;
use crate::tug::TugKind;
use avian2d::prelude::SpatialQueryFilter;

const RIG: MachineKind = MachineKind::Rig(RigKind::Mining);

/// The kinds of machines pilots use, in the order they set them up and pack them up.
const MACHINES: [MachineKind; 3] = [RIG, MachineKind::CanisterDepot, MachineKind::Sentry];

/// How far (m) from a machine of `kind` a pilot sets another one, and drills.
pub(in crate::ai) fn machine_spacing(kind: MachineKind) -> f32 {
    match kind {
        MachineKind::Rig(_) | MachineKind::Sentry => 5.0,
        // Canisters are moored at their flanks, and collectors come and go.
        MachineKind::CanisterDepot | MachineKind::Synthesizer => 9.0,
    }
}

/// How many machines it could set up are in `hold`.
fn machines_aboard(hold: &Hold) -> u32 {
    MACHINES.iter().map(|kind| hold.count(kind.item())).sum()
}

fn secs(ticks: u64) -> f32 {
    ticks as f32 / TICK_HZ as f32
}

/// The rigs on `rock` that the pilot named `name` knows of: its own, and those it sees.
fn known_rigs(
    name: &Name,
    sight: &Sight,
    world: &GoalWorld,
    rock: Entity,
) -> impl Iterator<Item = RigKind> {
    world
        .machines
        .iter()
        .filter(move |(entity, machine, _)| {
            machine.rock() == Some(rock)
                && (machine.owner.is(name) || sight.visible.contains(entity))
        })
        .filter_map(|(_, machine, _)| match machine.kind {
            MachineKind::Rig(rig) => Some(rig),
            MachineKind::CanisterDepot | MachineKind::Synthesizer | MachineKind::Sentry => None,
        })
}

/// The units a second that all rigs on `rock` the pilot named `name` knows of could drill
/// together out of substances of `kind`.
pub(super) fn rigs_rate(
    name: &Name,
    sight: &Sight,
    world: &GoalWorld,
    rock: Entity,
    kind: DepositKind,
) -> f32 {
    known_rigs(name, sight, world, rock)
        .map(|rig| world.rig_config.rate(rig, kind, &world.drill_config))
        .sum()
}

/// How long (ticks) one of the rigs on a rock with `deposit` takes to push out `units`, if they
/// drill `rigs_rate` together: how rich the rock is shows.
fn drilling_ticks(
    world: &GoalWorld,
    deposit: &SubstanceDeposit,
    rigs_rate: f32,
    units: u32,
) -> u64 {
    let rate = rig_rate(world, deposit.kind);
    let secs = units as f32 / deposit.yield_to(rate, rigs_rate.max(rate)).max(1e-6);
    (secs * TICK_HZ as f32) as u64
}

fn rig_rate(world: &GoalWorld, kind: DepositKind) -> f32 {
    world
        .rig_config
        .rate(RigKind::Mining, kind, &world.drill_config)
}

/// The units a pilot waits for before it comes back to a rig on substances of `kind`.
fn units_per_visit(world: &GoalWorld, kind: DepositKind) -> u32 {
    world.config.rig_canisters_per_visit * world.rig_config.canister_units(kind)
}

/// How long (ticks) the rig of the pilot named `name` on `rock` takes to fill a canister, as
/// far as it knows.
fn canister_ticks(
    name: &Name,
    sight: &Sight,
    world: &GoalWorld,
    rock: Entity,
    deposit: &SubstanceDeposit,
) -> u64 {
    let units = world.rig_config.canister_units(deposit.kind);
    let rigs_rate = rigs_rate(name, sight, world, rock, deposit.kind);
    drilling_ticks(world, deposit, rigs_rate, units)
}

/// Whether `source` is a machine the pilot named `name` set up, or one of its collectors.
pub(super) fn is_own(name: &Name, world: &GoalWorld, source: Entity) -> bool {
    let machine = match world.tugs.get(source).map(|(tug, _)| (tug.kind, tug.home)) {
        Ok((TugKind::MachineCollector { .. }, home)) => home,
        Ok((TugKind::Scavenger | TugKind::ShipCollector { .. }, _)) | Err(_) => source,
    };
    world
        .machines
        .get(machine)
        .is_ok_and(|(_, machine, ..)| machine.owner.is(name))
}

/// Where the pilot takes its machine to be: where it sees it, otherwise where it set it.
fn place(own: &OwnMachine, sight: &Sight, world: &GoalWorld) -> Option<Vec2> {
    if sight.visible.contains(&own.machine) {
        let (_, _, position) = world.machines.get(own.machine).ok()?;
        return Some(position.0);
    }
    let (_, position, _, rotation, _) = world.rocks.get(own.rock).ok()?;
    Some(position.0 + *rotation * own.anchor)
}

/// Brings `machines` up to date for the pilot named `name` at `here`: the ones it just set, and
/// those that are gone. Back at a rig whose canisters are due without finding any, it comes again
/// a canister later.
pub(super) fn update_machines(
    machines: &mut Vec<OwnMachine>,
    name: &Name,
    here: Vec2,
    sight: &Sight,
    survey: &Survey,
    world: &GoalWorld,
) {
    machines.retain(|own| {
        // Its alarm tells when it is destroyed or stolen.
        world.machines.contains(own.machine) && place(own, sight, world).is_some()
    });
    for own in machines.iter_mut() {
        let Some(due) = own.canisters_due else {
            continue;
        };
        let stopped = sight.visible.contains(&own.machine)
            && world
                .machines
                .get(own.machine)
                .is_ok_and(|(_, machine, _)| !machine.is_working());
        let (Some(place), Some(deposit), false) = (
            place(own, sight, world),
            world.known_deposit(survey, own.rock),
            stopped,
        ) else {
            own.canisters_due = None;
            continue;
        };
        let there = place.distance(here) <= world.config.rig_visit_radius * 0.5;
        if there && world.tick.0 >= due && canister_near(place, name, here, sight, world).is_none()
        {
            own.canisters_due =
                Some(world.tick.0 + canister_ticks(name, sight, world, own.rock, &deposit));
        }
    }
    for (entity, machine, _) in &world.machines {
        let Some(weld) = crate::weld::Welded::weld(machine) else {
            continue;
        };
        if !machine.owner.is(name) || machines.iter().any(|own| own.machine == entity) {
            continue;
        }
        let canisters_due = match machine.kind {
            MachineKind::Rig(_) => world.known_deposit(survey, weld.base).map(|deposit| {
                let units = units_per_visit(world, deposit.kind);
                let rigs_rate = rigs_rate(name, sight, world, weld.base, deposit.kind);
                world.tick.0 + drilling_ticks(world, &deposit, rigs_rate, units)
            }),
            MachineKind::CanisterDepot | MachineKind::Synthesizer | MachineKind::Sentry => None,
        };
        machines.push(OwnMachine {
            machine: entity,
            kind: machine.kind,
            rock: weld.base,
            anchor: weld.anchor,
            canisters_due,
        });
    }
}

/// The nearest canister with substances in sight near a rig at `rig` that is nobody else's.
fn canister_near(
    rig: Vec2,
    name: &Name,
    here: Vec2,
    sight: &Sight,
    world: &GoalWorld,
) -> Option<Entity> {
    nearest(
        here,
        world
            .canisters
            .iter()
            .filter(|(entity, canister, position)| {
                !canister.substances.is_empty()
                    && canister.custody.owner().is_none_or(|owner| owner == name)
                    && sight.visible.contains(entity)
                    && position.0.distance(rig) <= world.config.rig_visit_radius
            })
            .map(|(entity, _, position)| (entity, position.0)),
    )
    .map(|(canister, _)| canister)
}

/// Where the pilot runs its operation: at the first machine it set.
pub(super) fn site(situation: &Situation, world: &GoalWorld) -> Option<Vec2> {
    place(situation.machines.first()?, situation.sight, world)
}

/// Whether what the pilot set up is worth staying with: a rig at work and another machine.
/// One with a single rig goes about its other business meanwhile.
pub(super) fn runs_operation(situation: &Situation) -> bool {
    situation.machines.len() >= 2 && has_rig(situation)
}

fn has_rig(situation: &Situation) -> bool {
    situation
        .machines
        .iter()
        .any(|own| own.canisters_due.is_some())
}

/// Whether the pilot has what it came for: its hold is full enough and, with an operation, no
/// canister fits on its mounts.
pub(super) fn is_loaded(situation: &Situation) -> bool {
    situation.fill >= situation.evacuate_fill
        && !(runs_operation(situation) && situation.mounts.has_free_mount())
}

/// Where on `rock` (in its frame) the pilot would set a machine of `kind`: the nearest spot with
/// room for it that no sentry it knows of covers. It stays with the one it is heading for until
/// a machine stands there. After it found none, it doesn't look there again for a while.
fn spot_on(
    situation: &Situation,
    world: &GoalWorld,
    kind: MachineKind,
    rock: Entity,
) -> Option<Vec2> {
    let (_, position, _, rotation, section) = world.rocks.get(rock).ok()?;
    let pose = Isometry2d::new(position.0, Rot2::from(*rotation));
    if let AiGoal::SetMachine {
        kind: setting,
        rock: on,
        surface,
    } = situation.goal
        && (setting, on) == (kind, rock)
        && situation.is_clear_of_machines(world, pose * surface)
    {
        let is_safe = RockSurface::nearest(section, pose, surface).is_some_and(|surface| {
            surface.is_safe(
                situation.sentries,
                &world.config,
                &world.sentry_config,
                *world.tick,
            )
        });
        return is_safe.then_some(surface);
    }
    let found_none = situation
        .no_room
        .borrow()
        .iter()
        .any(|no_room| (no_room.kind, no_room.rock) == (kind, rock));
    if found_none {
        return None;
    }
    let body = world.machine_bodies.of(kind);
    let has_room = |surface: &RockSurface| {
        let stands = MachineSpot {
            rock,
            surface: surface.point,
            normal: surface.normal,
        }
        .standing_pose(body);
        let room = &world.mooring_room;
        // It flies out of the way itself.
        let but_the_ship = SpatialQueryFilter::from_excluded_entities([situation.ship]);
        let but_the_rock = SpatialQueryFilter::from_excluded_entities([situation.ship, rock]);
        situation.is_clear_of_machines(world, surface.point)
            && match kind {
                MachineKind::CanisterDepot => {
                    room.is_free(&world.depot_config.moorings, stands, &but_the_ship)
                }
                MachineKind::Rig(_) => room.is_free_for_body(body, stands, &but_the_rock),
                MachineKind::Sentry => {
                    let zones = world.zones.iter().map(|(_, zone)| zone);
                    room.is_free_for_body(body, stands, &but_the_rock)
                        && clear_of_zones(zones, stands.translation, world.sentry_config.range)
                }
                MachineKind::Synthesizer => false,
            }
    };
    let surface = safe_surface(
        section,
        pose,
        situation.here,
        situation.sentries,
        has_room,
        &world.config,
        &world.sentry_config,
        *world.tick,
    );
    if surface.is_none() {
        situation.no_room.borrow_mut().push(NoRoom {
            kind,
            rock,
            until_tick: world.tick.0 + world.config.no_room_ticks as u64,
        });
    }
    Some(pose.inverse() * surface?.point)
}

/// The rocks in reach for the first rig, while it knows of no enemy near them and there is time
/// to come back for the canisters.
///
/// A lone rig drills by itself, so it costs only the way there and the visit. The rock that pays
/// best the pilot keeps for its own drill, so both work at once: a rig on the only rock in reach
/// leaves the pilot idle. With more machines aboard, the rock is where it will stay: it counts
/// what all its rigs get out of it, and the way to the nearest zone.
pub(super) fn first_rigs(
    situation: &Situation,
    world: &GoalWorld,
    spare_secs: f32,
) -> impl Iterator<Item = Job> {
    let config = &world.config;
    let rigs = situation.hold.count(RIG.item());
    let ready = rigs > 0 && !has_rig(situation);
    let starts_operation = machines_aboard(situation.hold) >= 2;
    // On its way to set the rig it stays with that rock, though it nears it and could now
    // drill it with less of a way.
    let chosen = if let AiGoal::SetMachine { rock, .. } = situation.goal {
        Some(rock)
    } else {
        None
    };
    let own_rock = (ready && !starts_operation)
        .then(|| best_rock_to_drill(situation, world, spare_secs, chosen))
        .flatten();
    world
        .known_deposits(situation.survey)
        .filter(move |(rock, position, _)| {
            ready
                && (starts_operation || own_rock.is_some_and(|own_rock| own_rock != *rock))
                && position.distance(situation.here)
                    <= super::jobs::reach(config.mine_range, situation.leanings.mining)
                && !situation.has_enemy_near(world, *position)
                && known_rigs(situation.name, situation.sight, world, *rock)
                    .next()
                    .is_none()
        })
        .filter_map(move |(rock, position, deposit)| {
            let kind = deposit.kind;
            let visit_units = units_per_visit(world, kind);
            let all_rigs_rate = rig_rate(world, kind) * rigs as f32;
            let first_canister = secs(drilling_ticks(world, &deposit, all_rigs_rate, visit_units));
            let way = approach_secs(situation, world, position, config.mining_standoff);
            let (units, haul_secs) = if starts_operation {
                let units = deposit.yield_to(all_rigs_rate, all_rigs_rate) * config.operation_secs;
                (units, way_to_zone(world, position) / config.travel_speed)
            } else {
                (visit_units as f32, 0.0)
            };
            let busy_secs = way + config.rig_visit_secs;
            if busy_secs + first_canister > spare_secs {
                return None;
            }
            Some(Job {
                goal: AiGoal::SetMachine {
                    kind: RIG,
                    rock,
                    surface: spot_on(situation, world, RIG, rock)?,
                },
                site: position,
                credits: units * kind.credits() as f32,
                secs: busy_secs + haul_secs,
                appeal: situation.leanings.mining,
            })
        })
}

/// How far (m) it is from `point` to the nearest extraction zone.
fn way_to_zone(world: &GoalWorld, point: Vec2) -> f32 {
    world
        .zones
        .iter()
        .map(|(_, zone)| zone.centre().distance(point))
        .min_by(f32::total_cmp)
        .unwrap_or(0.0)
}

/// With its first rig at work, the next machine aboard, near it: the other rigs where they get
/// the most, a depot or a sentry as near as there is room.
pub(super) fn complete(
    situation: &Situation,
    world: &GoalWorld,
    spare_secs: f32,
) -> Option<AiGoal> {
    let config = &world.config;
    let site = site(situation, world)?;
    if !has_rig(situation)
        || is_loaded(situation)
        || situation.has_enemy_near(world, site)
        || situation.is_near_fled_rival(world, site)
        || spare_secs < config.least_operation_secs
    {
        return None;
    }
    let near = |position: Vec2| position.distance(site) <= config.operation_range;
    MACHINES
        .into_iter()
        .filter(|kind| situation.hold.count(kind.item()) > 0)
        .filter(|kind| {
            *kind != MachineKind::Sentry
                || world
                    .sentries_at_work
                    .get(situation.ship)
                    .is_ok_and(|at_work| at_work.0 < world.sentry_config.kit_limit)
        })
        .find_map(|kind| {
            let mut rocks: Vec<(Entity, f32)> = match kind {
                MachineKind::Rig(_) => world
                    .known_deposits(situation.survey)
                    .filter(|(_, position, _)| near(*position))
                    .map(|(rock, position, deposit)| {
                        let rate = rig_rate(world, deposit.kind);
                        let total = rate
                            + rigs_rate(situation.name, situation.sight, world, rock, deposit.kind);
                        let pay = deposit.yield_to(rate, total) * deposit.kind.credits() as f32;
                        // A little less farther off; the negative, as the least cost comes first.
                        (rock, position.distance(site) * 0.002 - pay)
                    })
                    .collect(),
                MachineKind::CanisterDepot | MachineKind::Synthesizer | MachineKind::Sentry => {
                    world
                        .rocks
                        .iter()
                        .filter(|(_, position, ..)| near(position.0))
                        .map(|(rock, position, ..)| (rock, position.0.distance(site)))
                        .collect()
                }
            };
            rocks.sort_by(|a, b| a.1.total_cmp(&b.1));
            rocks
                .into_iter()
                .filter(|(rock, _)| !situation.gave_up_on(*rock))
                .find_map(|(rock, _)| {
                    Some(AiGoal::SetMachine {
                        kind,
                        rock,
                        surface: spot_on(situation, world, kind, rock)?,
                    })
                })
        })
}

/// Back to its rigs once canisters are due, for as many as it reckons are out by `tick` and it
/// has mounts and room in the hold for: the longer it waits, the more the trip pays.
pub(super) fn visits(situation: &Situation, world: &GoalWorld) -> impl Iterator<Item = Job> {
    situation
        .machines
        .iter()
        .filter_map(move |own| visit(situation, world, own, world.tick.0))
}

/// Back to the rig `own`, if canisters are due by `tick`.
fn visit(situation: &Situation, world: &GoalWorld, own: &OwnMachine, tick: u64) -> Option<Job> {
    let config = &world.config;
    let place = place(own, situation.sight, world)?;
    let deposit = world.known_deposit(situation.survey, own.rock)?;
    let overdue_ticks = tick.checked_sub(own.canisters_due?)?;
    let canister_units = world.rig_config.canister_units(deposit.kind);
    let canister_ticks = canister_ticks(situation.name, situation.sight, world, own.rock, &deposit);
    let more_canisters = (overdue_ticks / canister_ticks.max(1)) as u32;
    let out = units_per_visit(world, deposit.kind)
        .saturating_add(more_canisters.saturating_mul(canister_units));
    let free_mounts = situation
        .mounts
        .slots()
        .iter()
        .filter(|slot| slot.is_none())
        .count() as u32;
    let units = out.min(free_mounts * canister_units + situation.substance_room);
    (units > 0).then(|| Job {
        goal: AiGoal::TendRig {
            rig: own.machine,
            canister: canister_near(
                place,
                situation.name,
                situation.here,
                situation.sight,
                world,
            ),
        },
        site: place,
        credits: (units * deposit.kind.credits()) as f32,
        secs: approach_secs(situation, world, place, config.mining_standoff * 2.0)
            + config.rig_visit_secs,
        appeal: situation.leanings.mining,
    })
}

/// Loaded, first by its rigs for the canisters that are due by the time it gets there. Not
/// once it is on its way out, nor while it packs up: it may just have thrown something out to
/// make room for a machine.
pub(super) fn fetch_before_leaving(
    situation: &Situation,
    world: &GoalWorld,
    spare_secs: f32,
) -> Option<AiGoal> {
    if is_on_way_out(situation)
        || is_packing_up(situation)
        || !is_loaded(situation)
        || !situation.enemies.is_empty()
    {
        return None;
    }
    situation.machines.iter().find_map(|own| {
        let due = own.canisters_due?;
        let due_secs = secs(due.saturating_sub(world.tick.0));
        let job = visit(situation, world, own, due.max(world.tick.0))?;
        (due_secs <= job.secs && job.secs.max(due_secs + world.config.rig_visit_secs) <= spare_secs)
            .then_some(job.goal)
    })
}

fn is_packing_up(situation: &Situation) -> bool {
    matches!(situation.goal, AiGoal::PackMachine { .. })
}

fn is_on_way_out(situation: &Situation) -> bool {
    matches!(
        situation.goal,
        AiGoal::CallTransport { .. } | AiGoal::Evacuate { .. }
    )
}

/// Before the pilot leaves, loaded or with its time nearly up, back to its machines to pack them
/// up, one after the other, if there is time and they are worth more than what it has to throw
/// out for them and the risk of going there. Not once it is on its way out.
pub(super) fn pack_before_leaving(
    situation: &Situation,
    world: &GoalWorld,
    spare_secs: f32,
) -> Option<AiGoal> {
    let config = &world.config;
    if is_on_way_out(situation) {
        return None;
    }
    let pack_secs = secs(world.machine_config.pack_ticks as u64);
    // Those that come after the one it packs up first, each with a little way.
    let others = situation.machines.len().saturating_sub(1) as f32;
    let others_secs = others * (pack_secs + config.next_machine_secs);
    MACHINES
        .into_iter()
        .flat_map(|kind| {
            situation
                .machines
                .iter()
                .filter(move |own| own.kind == kind)
        })
        .filter_map(|own| {
            let site = place(own, situation.sight, world)?;
            let approach = approach_secs(situation, world, site, config.mining_standoff * 2.0);
            Some(Job {
                goal: AiGoal::PackMachine {
                    machine: own.machine,
                },
                site,
                credits: situation.sense.gain_of(Thing::Item(own.kind.item())),
                // It may have to come all the way back.
                secs: approach * 2.0 + pack_secs,
                appeal: situation.leanings.mining,
            })
        })
        .find(|job| {
            let time_to_go = is_packing_up(situation)
                || is_loaded(situation)
                || spare_secs - job.secs - others_secs <= config.rig_pack_window_secs;
            time_to_go
                && job.secs <= spare_secs
                && !situation.has_enemy_near(world, job.site)
                && is_open(job, situation, world)
                && job.pay(situation, world) > 0.0
        })
        .map(|job| job.goal)
}

/// With nothing else to do, keep watch over its operation, out of the light of its machines and
/// in the dark if there is any, for as long as it has room for more canisters.
pub(super) fn guard(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    /// This far (m) from its machines it is out of their work lights.
    const OUT_OF_THE_LIGHT: f32 = 14.0;
    let config = &world.config;
    let site = site(situation, world)?;
    let has_room = situation.mounts.has_free_mount() || situation.fill < situation.evacuate_fill;
    if !runs_operation(situation) || !has_room || situation.is_near_fled_rival(world, site) {
        return None;
    }
    if let AiGoal::Guard { post } = situation.goal
        && post.distance(site) <= config.operation_range
        && !situation.is_covered(world, post)
    {
        return Some(situation.goal);
    }
    let own_places = || {
        situation
            .machines
            .iter()
            .filter_map(|own| place(own, situation.sight, world))
    };
    let dark = world
        .hiding
        .dark_spots(site, config.operation_range)
        .into_iter()
        .filter(|spot| {
            own_places().all(|place| place.distance(*spot) >= OUT_OF_THE_LIGHT)
                && !situation.is_covered(world, *spot)
        })
        .min_by(|a, b| a.distance(site).total_cmp(&b.distance(site)));
    let post = dark.or_else(|| {
        let rock = situation.machines.first()?.rock;
        let (_, rock_position, ..) = world.rocks.get(rock).ok()?;
        let outward = (site - rock_position.0).normalize_or(Vec2::Y);
        Some(site + outward * OUT_OF_THE_LIGHT)
    })?;
    Some(AiGoal::Guard { post })
}

/// Where the trouble is that a machine of `kind` raised the alarm about: at the pilot's machine
/// of that kind, or where its operation is.
pub(super) fn place_of_alarm(
    machines: &[OwnMachine],
    kind: MachineKind,
    sight: &Sight,
    world: &GoalWorld,
) -> Option<Vec2> {
    machines
        .iter()
        .find(|own| own.kind == kind)
        .or(machines.first())
        .and_then(|own| place(own, sight, world))
}

/// Whether `machine` is a rival's: of another ship than `name`.
pub(super) fn is_rivals(name: &Name, machine: &Machine) -> bool {
    machine.owner.ship().is_some_and(|owner| owner != name)
}
