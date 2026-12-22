//! How a pilot chooses its goal (PLAN §8): every `AiConfig::think_interval_ticks` it
//! takes the first of these it has a candidate for, by priority. Each candidate has its own
//! function, which says what it wants and whether it can have it.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use rand::RngExt;

use super::gear::gear_grade;
use super::loot::{LootSense, Room};
use super::{AiConfig, AiGoal, AiPilot};
use crate::SimTick;
use crate::arena::ArenaConfig;
use crate::asteroid::{Asteroid, AsteroidShape};
use crate::canister::{Canister, CanisterConfig};
use crate::canister_mount::CanisterMounts;
use crate::crystal::CrystalDeposit;
use crate::extraction_zone::ExtractionZone;
use crate::fitting::Fitting;
use crate::guards::{GuardScout, GuardShip, firepower};
use crate::health::{Health, Shield};
use crate::hold::{Hold, HoldConfig};
use crate::input::CarriedCanister;
use crate::inventory::InventoryConfig;
use crate::item::{ItemConfig, ItemKind};
use crate::light::{LightConfig, Sight};
use crate::megastructure::{MegastructureFootprint, MegastructureOpenings};
use crate::noise::Noises;
use crate::pickup::Pickup;
use crate::rng::SimRng;
use crate::salvage::{Derelict, HatchContents};
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipInactive};
use crate::transport::{Transport, TransportConfig};
use crate::weapon::{HitSurface, WeaponConfigs, WeaponKind, Weapons};

/// What goal choice knows of the world, besides the pilots' own ships.
#[derive(SystemParam)]
pub(crate) struct GoalWorld<'w, 's> {
    tick: Res<'w, SimTick>,
    config: Res<'w, AiConfig>,
    light_config: Res<'w, LightConfig>,
    noises: Res<'w, Noises>,
    arena: Res<'w, ArenaConfig>,
    hold_config: Res<'w, HoldConfig>,
    canister_config: Res<'w, CanisterConfig>,
    transport_config: Res<'w, TransportConfig>,
    weapon_configs: WeaponConfigs<'w>,
    item_config: Res<'w, ItemConfig>,
    footprint: Res<'w, MegastructureFootprint>,
    openings: Res<'w, MegastructureOpenings>,
    inventory_config: Res<'w, InventoryConfig>,
    ships: Query<
        'w,
        's,
        (
            &'static Position,
            &'static Weapons,
            &'static Shield,
            &'static Health,
            Option<&'static GuardShip>,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    transports: Query<
        'w,
        's,
        (
            Entity,
            &'static Transport,
            &'static Position,
            &'static Rotation,
            &'static Shield,
            &'static Health,
        ),
    >,
    canisters: Query<'w, 's, (Entity, &'static Canister, &'static Position)>,
    pickups: Query<'w, 's, (Entity, &'static Position, &'static Pickup)>,
    asteroids: Query<
        'w,
        's,
        (
            Entity,
            &'static Position,
            &'static CrystalDeposit,
            Option<&'static AsteroidShape>,
        ),
        With<Asteroid>,
    >,
    seekers: Query<'w, 's, &'static Seeker>,
    scouts: Query<'w, 's, &'static GuardScout>,
    derelicts: Query<
        'w,
        's,
        (
            Entity,
            &'static Derelict,
            &'static HatchContents,
            &'static Position,
        ),
    >,
    zones: Query<'w, 's, (Entity, &'static ExtractionZone)>,
}

/// A pilot about to choose: its ship, its goal so far, and what it makes of what it sees.
struct Situation<'a> {
    ship: Entity,
    /// The goal it chose last time.
    goal: AiGoal,
    here: Vec2,
    hold: &'a Hold,
    mounts: &'a CanisterMounts,
    sight: &'a Sight,
    shield: &'a Shield,
    health: &'a Health,
    fitting: &'a Fitting,
    sense: LootSense<'a>,
    /// The weapon it fights with ([`combat_weapon`]).
    weapon: WeaponKind,
    /// How full its hold is (0..1).
    fill: f32,
    has_room_for_crystals: bool,
    enemy_in_sight: bool,
    /// The enemy it would fight ([`target_enemy`]).
    enemy: Option<Entity>,
}

pub(crate) fn choose_goals(
    world: GoalWorld,
    mut rng: ResMut<SimRng>,
    mut pilots: Query<
        (
            Entity,
            &mut AiPilot,
            &Position,
            (&Hold, &CanisterMounts),
            &Weapons,
            &Sight,
            &Shield,
            &Health,
            &Fitting,
        ),
        Without<ShipInactive>,
    >,
) {
    let (tick, config) = (world.tick.0, &world.config);
    for (ship, mut pilot, position, (hold, mounts), weapons, sight, shield, health, fitting) in
        &mut pilots
    {
        if tick < pilot.next_think_tick {
            continue;
        }
        pilot.next_think_tick = tick + config.think_interval_ticks as u64;
        pilot.aim_error = rng.random_range(-config.aim_error..=config.aim_error);
        let here = position.0;
        let weapon = combat_weapon(weapons, hold, &world.weapon_configs);
        let situation = Situation {
            ship,
            goal: pilot.goal,
            here,
            hold,
            mounts,
            sight,
            shield,
            health,
            fitting,
            sense: LootSense {
                hold,
                weapons,
                hold_config: &world.hold_config,
                inventory_config: &world.inventory_config,
            },
            weapon,
            fill: hold.fill(&world.hold_config),
            has_room_for_crystals: hold.room_for_crystals(&world.hold_config) > 0,
            enemy_in_sight: sight.visible.iter().any(|&e| world.ships.contains(e)),
            enemy: target_enemy(here, sight, weapon, &world),
        };
        let evacuation = evacuation(&situation, &world);
        pilot.goal = shoot_seeker(&situation, &world)
            .or_else(|| shoot_scout(&situation, &world))
            .or_else(|| flee(&situation, &world))
            .or_else(|| engage(&situation, &world))
            .or_else(|| keep_salvaging(&situation, &world))
            .or_else(|| search(&situation, &world))
            .or_else(|| evacuation.filter(|_| ready_to_evacuate(&situation, &world)))
            .or_else(|| stash(&situation, &world, evacuation.is_none()))
            .or_else(|| raid(&situation, &world))
            .or_else(|| bank(&situation, &world))
            .or_else(|| collect(&situation, &world))
            .or_else(|| salvage(&situation, &world))
            .or_else(|| mine(&situation, &world))
            .unwrap_or_else(|| wander(&situation, &world, &mut rng));
    }
}

/// The nearest of `candidates` to `here`, with its distance.
fn nearest(here: Vec2, candidates: impl Iterator<Item = (Entity, Vec2)>) -> Option<(Entity, f32)> {
    candidates
        .map(|(entity, p)| (entity, p.distance(here)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Of the enemies in reach, the weakest: the one our weapon breaks soonest, so a pilot
/// finishes the one whose shield it broke rather than turning to the next. Between
/// equals, the nearest.
fn target_enemy(
    here: Vec2,
    sight: &Sight,
    weapon: WeaponKind,
    world: &GoalWorld,
) -> Option<Entity> {
    sight
        .visible
        .iter()
        .filter_map(|&e| {
            let (p, _, enemy_shield, enemy_health, _) = world.ships.get(e).ok()?;
            let break_secs = time_to_break(
                &world.weapon_configs,
                weapon,
                enemy_shield.charge,
                enemy_health.current,
            );
            Some((e, p.0.distance(here), break_secs))
        })
        .filter(|(_, distance, _)| *distance <= world.config.engage_range)
        .min_by(|a, b| a.2.total_cmp(&b.2).then(a.1.total_cmp(&b.1)))
        .map(|(e, ..)| e)
}

/// A seeker in sight hunting us. It shows itself with its flame while it hunts, so a pilot
/// sees the one hunting it as long as the seeker sees the pilot.
fn shoot_seeker(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let ship = situation.ship;
    situation
        .sight
        .visible
        .iter()
        .copied()
        .find(|&e| {
            matches!(world.seekers.get(e), Ok(Seeker::Hunting { target, .. }) if *target == ship)
        })
        .map(|seeker| AiGoal::ShootSeeker { seeker })
}

/// A Guard scout in sight signalling about us: it shows itself with its pulse while it
/// signals. Opens fire after the reaction time, counted from when it first went for it.
fn shoot_scout(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let scout = situation.sight.visible.iter().copied().find(|&e| {
        world
            .scouts
            .get(e)
            .is_ok_and(|scout| scout.signalling() == Some(situation.ship))
    })?;
    let fire_from_tick = if let AiGoal::ShootScout {
        scout: shooting,
        fire_from_tick,
    } = situation.goal
        && shooting == scout
    {
        fire_from_tick
    } else {
        world.tick.0 + world.config.reaction_ticks as u64
    };
    Some(AiGoal::ShootScout {
        scout,
        fire_from_tick,
    })
}

/// Flee an enemy that would win the fight, and keep fleeing while it is in sight, then for
/// `flee_ticks` more.
fn flee(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let (tick, config) = (world.tick.0, &world.config);
    let fleeing = matches!(situation.goal, AiGoal::Flee { .. });
    match situation.enemy {
        Some(threat) if fleeing || outmatched(situation, world, threat) => {
            let here = situation.here;
            let threat_position = world.ships.get(threat).map_or(here, |(p, ..)| p.0);
            let cover = world.asteroids.iter().filter_map(|(_, p, _, shape)| {
                let radius = shape?
                    .vertices
                    .iter()
                    .map(|v| v.length())
                    .fold(0.0, f32::max);
                (radius >= config.cover_radius).then_some((p.0, radius))
            });
            Some(AiGoal::Flee {
                threat,
                hide_at: hiding_spot(here, threat_position, cover, config, &world.arena),
                until_tick: tick + config.flee_ticks as u64,
            })
        }
        // Keep hiding for a while once it is out of sight.
        Some(_) | None => {
            if let AiGoal::Flee { until_tick, .. } = situation.goal
                && tick < until_tick
            {
                Some(situation.goal)
            } else {
                None
            }
        }
    }
}

/// Whether `enemy` would win a fight against the pilot. The Guards fight together, so the
/// ones in sight count as one enemy. The fuller the hold, the more there is to lose: the
/// better the odds it takes to fight. Better gear makes a pilot bolder: the worse the odds
/// it takes.
fn outmatched(situation: &Situation, world: &GoalWorld, enemy: Entity) -> bool {
    let config = &world.config;
    let Ok((.., guard)) = world.ships.get(enemy) else {
        return false;
    };
    let odds = config.flee_odds * (1.0 + config.cargo_caution * situation.fill)
        / (1.0 + config.gear_boldness * gear_grade(situation.fitting.spine()) as f32);
    let enemies: Vec<_> = if guard.is_some() {
        situation
            .sight
            .visible
            .iter()
            .filter_map(|&e| world.ships.get(e).ok())
            .filter(|(.., guard)| guard.is_some())
            .collect()
    } else {
        world.ships.get(enemy).into_iter().collect()
    };
    let shield = situation.shield;
    let shield_charges = situation.hold.count(ItemKind::ShieldCharge) as f32
        * world.item_config.shield_charge_amount.min(shield.max);
    let enemy_rate = |surface| {
        enemies
            .iter()
            .map(|(_, enemy_weapons, .., guard)| {
                world
                    .weapon_configs
                    .sustained_damage_rate(enemy_weapons.fitted(), surface)
                    * firepower(*guard)
            })
            .sum::<f32>()
            .max(1e-3)
    };
    let survive_secs = (shield.charge + shield_charges).max(0.0) / enemy_rate(HitSurface::Shield)
        + situation.health.current.max(0.0) / enemy_rate(HitSurface::Hull);
    let win_secs: f32 = enemies
        .iter()
        .map(|(_, _, enemy_shield, enemy_health, _)| {
            time_to_break(
                &world.weapon_configs,
                situation.weapon,
                enemy_shield.charge,
                enemy_health.current,
            )
        })
        .sum();
    survive_secs < win_secs * odds
}

/// Fight the enemy it would, holding fire for the reaction time from when it first went for
/// it.
fn engage(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let enemy = situation.enemy?;
    let fire_from_tick = if let AiGoal::Engage {
        enemy: engaged,
        fire_from_tick,
    } = situation.goal
        && engaged == enemy
    {
        fire_from_tick
    } else {
        world.tick.0 + world.config.reaction_ticks as u64
    };
    Some(AiGoal::Engage {
        enemy,
        fire_from_tick,
    })
}

/// A derelict with hatches still to open, or open ones holding something it wants.
fn worth_salvaging(sense: &LootSense, derelict: &Derelict, contents: &HatchContents) -> bool {
    derelict.has_sealed_spots()
        || contents
            .0
            .iter()
            .flatten()
            .any(|&loot| sense.room_for_loot(loot) != Room::None)
}

/// Once the beam is on a derelict, keep at it until it is empty, while no enemy is in sight.
fn keep_salvaging(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let AiGoal::Salvage { body } = situation.goal else {
        return None;
    };
    let worth_it = world
        .derelicts
        .get(body)
        .is_ok_and(|(_, derelict, contents, _)| {
            worth_salvaging(&situation.sense, derelict, contents)
        });
    (worth_it && !situation.enemy_in_sight).then_some(situation.goal)
}

/// Look for the enemy we fought where we lost it, otherwise where we heard something we
/// can't see since we last thought, then keep at it for a while.
fn search(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let (tick, config) = (world.tick.0, &world.config);
    let until_tick = tick + config.search_ticks as u64;
    let heard = world
        .noises
        .heard(
            situation.ship,
            situation.here,
            situation.sight,
            tick.saturating_sub(config.think_interval_ticks as u64)..tick,
        )
        .map(|noise| AiGoal::Search {
            point: noise.position,
            until_tick,
        });
    if let AiGoal::Engage { enemy, .. } = situation.goal {
        let lost = situation
            .sight
            .contact(enemy)
            .map(|contact| AiGoal::Search {
                point: contact.search_point(&world.light_config),
                until_tick,
            });
        return lost.or(heard);
    }
    if let AiGoal::Search { until_tick, .. } = situation.goal
        && tick < until_tick
    {
        return heard.or(Some(situation.goal));
    }
    heard
}

/// One transport per ship: meet ours if it is coming (or still takes cargo as it leaves),
/// otherwise call one. After a blocked lane, `None` until the beacon can be used again.
fn evacuation(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let tick = *world.tick;
    let ours = world.transports.iter().find(|(_, transport, ..)| {
        transport.caller == situation.ship
            && (transport.holds_off_caller(tick) || transport.state.takes_cargo(tick.0))
    });
    match ours {
        Some((transport, ours, ..))
            if ours.is_coming_for_caller() || ours.state.takes_cargo(tick.0) =>
        {
            Some(AiGoal::Evacuate { transport })
        }
        Some(_) => None,
        None => call_transport(situation, world),
    }
}

/// The zone with the shortest route (round the megastructure if it is in the way),
/// counting the enemies in sight near it and the rival transports called there as a detour
/// each.
fn call_transport(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let (here, config) = (situation.here, &world.config);
    let heading_for = if let AiGoal::CallTransport { zone } = situation.goal {
        Some(zone)
    } else {
        None
    };
    world
        .zones
        .iter()
        .map(|(entity, zone)| {
            let route = match world.openings.waypoint(
                here,
                zone.centre(),
                config.megastructure_clearance,
                world.arena.radius,
            ) {
                Some(waypoint) => here.distance(waypoint) + waypoint.distance(zone.centre()),
                None => here.distance(zone.centre()),
            };
            let enemies = situation
                .sight
                .visible
                .iter()
                .filter_map(|&e| world.ships.get(e).ok())
                .filter(|(p, ..)| p.0.distance(zone.centre()) <= config.zone_danger_range)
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
            let cost = route + (enemies + rivals) as f32 * config.zone_danger_cost - stay;
            (entity, cost)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(zone, _)| AiGoal::CallTransport { zone })
}

/// Whether to evacuate: with the hold full enough, or, once at it, until it is empty,
/// though it drops below the fill.
fn ready_to_evacuate(situation: &Situation, world: &GoalWorld) -> bool {
    let evacuating =
        matches!(situation.goal, AiGoal::Evacuate { .. }) && !situation.hold.crystals().is_empty();
    situation.fill >= world.config.evacuate_fill || evacuating
}

/// No transport to be had (`no_transport`): put the hold somewhere safer than the ship, a
/// canister on a mount first (no trip), else the nearest loose one (reeled onto a free mount
/// once beamed, `flying::stash`). With the hold full enough, or, once at it, until the hold
/// is empty.
fn stash(situation: &Situation, world: &GoalWorld, no_transport: bool) -> Option<AiGoal> {
    let config = &world.config;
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
                    .filter(|(_, canister, _)| canister.has_room(canister_config))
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
            situation.fill >= config.evacuate_fill || matches!(situation.goal, AiGoal::Stash { .. })
        })
        .map(|(canister, _)| AiGoal::Stash { canister })
}

/// A rival's transport with a load, which we can shoot down before it leaves the arena:
/// get there, then break its shield and hull at our best weapon's sustained rate.
fn raid(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let (here, config) = (situation.here, &world.config);
    let damage_rate = |surface| {
        (world
            .weapon_configs
            .sustained_damage_rate(situation.weapon, surface)
            * config.raid_hit_fraction)
            .max(1e-3)
    };
    nearest(
        here,
        world
            .transports
            .iter()
            .filter(|(_, transport, transport_position, _, shield, health)| {
                let Some(time_left) = world.transport_config.time_left_under_fire(
                    transport.state,
                    transport_position.0,
                    shield,
                    damage_rate(HitSurface::Shield),
                    &world.arena,
                    world.tick.0,
                ) else {
                    return false;
                };
                let approach = (transport_position.0.distance(here) - config.raid_standoff)
                    .max(0.0)
                    / config.cruise_speed;
                let shooting = shield.charge.max(0.0) / damage_rate(HitSurface::Shield)
                    + health.current / damage_rate(HitSurface::Hull);
                transport.caller != situation.ship
                    && !transport.load().is_empty()
                    && approach + shooting <= time_left
            })
            .map(|(transport, _, transport_position, ..)| (transport, transport_position.0)),
    )
    .filter(|(_, distance)| *distance <= config.raid_range && situation.has_room_for_crystals)
    .map(|(transport, _)| AiGoal::Raid { transport })
}

/// Canisters near our transport, ours or anyone's, are as good as banked once towed there.
fn bank(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let (transport, _, transport_position, rotation, ..) =
        world.transports.iter().find(|(_, transport, ..)| {
            transport.caller == situation.ship && transport.state.collects_canisters(world.tick.0)
        })?;
    world
        .canisters
        .iter()
        .filter(|(_, canister, _)| !canister.crystals.is_empty())
        .map(|(e, _, p)| {
            (
                e,
                world
                    .transport_config
                    .distance_to_hull(transport_position.0, *rotation, p.0),
            )
        })
        .filter(|(_, distance)| *distance <= world.config.bank_range)
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(canister, _)| AiGoal::Bank {
            canister,
            transport,
        })
}

/// Crystals while there is room, and whatever it wants and can make room for.
fn collect(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    nearest(
        situation.here,
        world
            .pickups
            .iter()
            .filter(|(.., pickup)| match pickup.thing() {
                None => pickup.fits(situation.hold, &world.hold_config),
                Some(thing) => situation.sense.room_for(thing) != Room::None,
            })
            .map(|(e, p, _)| (e, p.0)),
    )
    .filter(|(_, distance)| *distance <= world.config.collect_range)
    .map(|(pickup, _)| AiGoal::Collect { pickup })
}

/// The nearest derelict worth salvaging, while no enemy is in sight.
fn salvage(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    nearest(
        situation.here,
        world
            .derelicts
            .iter()
            .filter(|(_, derelict, contents, _)| {
                worth_salvaging(&situation.sense, derelict, contents)
            })
            .map(|(body, _, _, p)| (body, p.0)),
    )
    .filter(|(_, distance)| *distance <= world.config.salvage_range && !situation.enemy_in_sight)
    .map(|(body, _)| AiGoal::Salvage { body })
}

/// The best vein in reach: worth going further for a rarer kind.
fn mine(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    world
        .asteroids
        .iter()
        .filter(|(_, _, deposit, _)| deposit.reserve > 0)
        .map(|(rock, position, deposit, _)| {
            (
                rock,
                position.0.distance(situation.here),
                deposit.kind.credits(),
            )
        })
        .filter(|(_, distance, _)| {
            *distance <= world.config.mine_range && situation.has_room_for_crystals
        })
        .min_by(|a, b| {
            let cost = |(_, distance, credits): &(Entity, f32, u32)| {
                distance / (1.0 + *credits as f32 * 0.25)
            };
            cost(a).total_cmp(&cost(b))
        })
        .map(|(asteroid, ..)| AiGoal::Mine { asteroid })
}

/// Keep wandering towards the same point until close, then pick another somewhere it can
/// get to: not in the megastructure.
fn wander(situation: &Situation, world: &GoalWorld, rng: &mut SimRng) -> AiGoal {
    if let AiGoal::Wander { point } = situation.goal
        && point.distance(situation.here) > 10.0
    {
        return AiGoal::Wander { point };
    }
    let mut point = Vec2::ZERO;
    for _ in 0..8 {
        point = Vec2::from_angle(rng.random_range(0.0..TAU))
            * rng.random_range(0.0..world.arena.radius * 0.8);
        if world
            .footprint
            .is_clear(point, world.config.megastructure_clearance)
        {
            break;
        }
    }
    AiGoal::Wander { point }
}

/// The weapon a pilot fights with: of the fitted one and its spares, the one that wears a
/// shield down fastest (the fitted one on a tie).
pub(super) fn combat_weapon(weapons: &Weapons, hold: &Hold, configs: &WeaponConfigs) -> WeaponKind {
    let rate = |kind| configs.sustained_damage_rate(kind, HitSurface::Shield);
    hold.weapons()
        .iter()
        .fold(weapons.fitted(), |best, &spare| {
            if rate(spare) > rate(best) {
                spare
            } else {
                best
            }
        })
}

/// How long (s) `weapon` takes to break `shield` and then `hull` at its sustained rate.
pub(crate) fn time_to_break(
    configs: &WeaponConfigs,
    weapon: WeaponKind,
    shield: f32,
    hull: f32,
) -> f32 {
    let rate = |surface| configs.sustained_damage_rate(weapon, surface).max(1e-3);
    shield.max(0.0) / rate(HitSurface::Shield) + hull.max(0.0) / rate(HitSurface::Hull)
}

/// Where a pilot at `here` hides from an enemy at `threat`: the nearest spot behind a rock
/// of `cover` (centre, radius) that lies farther from the threat than the pilot, otherwise
/// straight away from it.
fn hiding_spot(
    here: Vec2,
    threat: Vec2,
    cover: impl Iterator<Item = (Vec2, f32)>,
    config: &AiConfig,
    arena: &ArenaConfig,
) -> Vec2 {
    let away = (here - threat).normalize_or(Vec2::X);
    let threat_distance = here.distance(threat);
    cover
        .filter(|(rock, _)| rock.distance(here) <= config.hide_range)
        .map(|(rock, radius)| {
            rock + (rock - threat).normalize_or(away) * (radius + config.hide_standoff)
        })
        .filter(|spot| spot.distance(threat) > threat_distance)
        .min_by(|a, b| a.distance(here).total_cmp(&b.distance(here)))
        .unwrap_or((here + away * config.hide_range).clamp_length_max(arena.radius * 0.9))
}
