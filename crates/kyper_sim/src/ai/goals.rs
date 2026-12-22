//! How a pilot chooses its goal (PLAN §8): every `AiConfig::think_interval_ticks` it
//! takes the first of these it has a candidate for: the emergencies (seeker, scout, flee,
//! fight), getting out in time ([`extraction`]), searching for an enemy, then whichever job
//! pays best ([`jobs`]). Each has its own function, which says what it wants and whether it
//! can have it.

mod extraction;
mod jobs;
pub(super) mod rigs;

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use rand::RngExt;

use super::gear::gear_grade;
use super::loot::LootSense;
use super::{AiConfig, AiGoal, AiPilot, OwnRig};
use crate::SimTick;
use crate::arena::ArenaConfig;
use crate::asteroid::{Asteroid, AsteroidShape};
use crate::canister::{Canister, CanisterConfig};
use crate::canister_mount::CanisterMounts;
use crate::crystal::{CrystalConfig, CrystalDeposit};
use crate::decoy::Decoy;
use crate::drill::{Drill, DrillConfig};
use crate::extraction_zone::ExtractionZone;
use crate::fitting::Fitting;
use crate::guards::{GuardConfig, GuardScout, GuardShip, firepower};
use crate::health::{Health, Shield};
use crate::hold::{Hold, HoldConfig};
use crate::inventory::InventoryConfig;
use crate::item::{ItemConfig, ItemKind};
use crate::light::{ContactKind, LightConfig, Sight};
use crate::match_loop::{MatchSettings, RunningMatch};
use crate::megastructure::{MegastructureFootprint, MegastructureOpenings};
use crate::noise::Noises;
use crate::pickup::Pickup;
use crate::rig::{MiningRig, RigConfig};
use crate::rng::SimRng;
use crate::salvage::{Derelict, HatchContents, Salvage, SalvageConfig};
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipInactive};
use crate::ship_stats::ModuleConfig;
use crate::transport::{Transport, TransportConfig};
use crate::weapon::{HitSurface, WeaponConfigs, WeaponKind, Weapons};

/// What goal choice knows of the world, besides the pilots' own ships.
#[derive(SystemParam)]
pub(crate) struct GoalWorld<'w, 's> {
    tick: Res<'w, SimTick>,
    running: Res<'w, RunningMatch>,
    settings: Res<'w, MatchSettings>,
    guard_config: Res<'w, GuardConfig>,
    config: Res<'w, AiConfig>,
    rig_config: Res<'w, RigConfig>,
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
    crystal_config: Res<'w, CrystalConfig>,
    drill_config: Res<'w, DrillConfig>,
    salvage_config: Res<'w, SalvageConfig>,
    modules: Res<'w, ModuleConfig>,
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
    rigs: Query<'w, 's, &'static MiningRig>,
    decoys: Query<'w, 's, &'static Decoy>,
}

impl GoalWorld<'_, '_> {
    /// Where a pilot at `from` heads first to get to `to`, if the megastructure is in the way.
    fn waypoint(&self, from: Vec2, to: Vec2) -> Option<Vec2> {
        self.openings.waypoint(
            from,
            to,
            self.config.megastructure_clearance,
            self.arena.radius,
        )
    }

    /// How far (m) it is from `from` to `to`, round the megastructure if it is in the way.
    fn route_length(&self, from: Vec2, to: Vec2) -> f32 {
        match self.waypoint(from, to) {
            Some(waypoint) => from.distance(waypoint) + waypoint.distance(to),
            None => from.distance(to),
        }
    }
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
    /// How many more crystals it can take.
    crystal_room: u32,
    /// Credits of the crystals it carries, in the hold and on its mounts.
    cargo_credits: f32,
    drill: &'a Drill,
    salvage: &'a Salvage,
    /// Where the enemies are that it sees or remembers.
    enemies: Vec<Vec2>,
    /// The enemy it would fight ([`target_enemy`]).
    enemy: Option<Entity>,
    /// The mining rig it set.
    rig: Option<OwnRig>,
}

pub(crate) fn choose_goals(
    world: GoalWorld,
    mut rng: ResMut<SimRng>,
    mut pilots: Query<
        (
            Entity,
            &mut AiPilot,
            &Position,
            (&Hold, &CanisterMounts, &Drill, &Salvage),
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
    for (
        ship,
        mut pilot,
        position,
        (hold, mounts, drill, salvage),
        weapons,
        sight,
        shield,
        health,
        fitting,
    ) in &mut pilots
    {
        if tick < pilot.next_think_tick {
            continue;
        }
        pilot.next_think_tick = tick + config.think_interval_ticks as u64;
        pilot.aim_error = rng.random_range(-config.aim_error..=config.aim_error);
        let here = position.0;
        let weapon = combat_weapon(weapons, hold, &world.weapon_configs);
        pilot.rig = pilot
            .rig
            .and_then(|rig| rigs::look_after(rig, here, sight, &world));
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
                gear_worth: config.gear_worth,
            },
            weapon,
            fill: hold.fill(&world.hold_config),
            crystal_room: hold.room_for_crystals(&world.hold_config),
            cargo_credits: cargo_credits(hold, mounts),
            drill,
            salvage,
            enemies: known_enemies(sight, &world),
            enemy: target_enemy(here, sight, weapon, &world),
            rig: pilot.rig,
        };
        let way_out = extraction::way_out(&situation, &world);
        let spare_secs = extraction::spare_secs(&situation, &world, way_out);
        let goal = shoot_seeker(&situation, &world)
            .or_else(|| shoot_scout(&situation, &world))
            .or_else(|| flee(&situation, &world))
            .or_else(|| engage(&situation, &world))
            .or_else(|| extraction::leave(&situation, &world, way_out, spare_secs))
            .or_else(|| search(&situation, &world))
            .or_else(|| extraction::stash(&situation, &world, way_out))
            .or_else(|| jobs::best_job(&situation, &world, spare_secs))
            .or_else(|| extraction::leave_with_precious_cargo(&situation, &world, way_out))
            .unwrap_or_else(|| wander(&situation, &world, &mut rng));
        // The reaction time holds for the items it fights and flees with, too.
        if goal.fights() && !pilot.goal.fights() {
            pilot.next_launch_tick = pilot
                .next_launch_tick
                .max(tick + config.reaction_ticks as u64);
        }
        pilot.goal = goal;
    }
}

/// The nearest of `candidates` to `here`, with its distance.
fn nearest(here: Vec2, candidates: impl Iterator<Item = (Entity, Vec2)>) -> Option<(Entity, f32)> {
    candidates
        .map(|(entity, p)| (entity, p.distance(here)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Credits of the crystals in `hold` and in the canisters on `mounts`.
fn cargo_credits(hold: &Hold, mounts: &CanisterMounts) -> f32 {
    let mounted: u32 = mounts
        .mounted()
        .map(|(_, canister)| canister.crystals.credits())
        .sum();
    (hold.crystals().credits() + mounted) as f32
}

/// Where the ships in sight are, and where it expects those it lost sight of.
fn known_enemies(sight: &Sight, world: &GoalWorld) -> Vec<Vec2> {
    let seen = sight
        .visible
        .iter()
        .filter_map(|&e| world.ships.get(e).ok())
        .map(|(position, ..)| position.0);
    let remembered = sight
        .contacts
        .iter()
        .map(|contact| contact.search_point(&world.light_config));
    seen.chain(remembered).collect()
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
/// ones in sight count as one enemy. The more crystals it carries, the more
/// there is to lose: the better the odds it takes to fight. Rockets and other gear are no
/// reason to run. Better gear makes a pilot bolder: the worse the odds
/// it takes.
fn outmatched(situation: &Situation, world: &GoalWorld, enemy: Entity) -> bool {
    let config = &world.config;
    let Ok((.., guard)) = world.ships.get(enemy) else {
        return false;
    };
    let crystal_grams = situation.hold.crystals().units() * world.hold_config.crystal_grams;
    let cargo = (crystal_grams as f32 / situation.hold.capacity_grams().max(1) as f32).min(1.0);
    let odds = config.flee_odds * (1.0 + config.cargo_caution * cargo)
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

/// Look for the enemy we fought where we lost it, or, while looking, where a probe pinged a
/// ship, otherwise where we heard something we can't see since we last thought (unless work is
/// under way), then keep at it for a while. Our own decoys and rig are loud too, but nothing
/// to look for.
fn search(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let (tick, config) = (world.tick.0, &world.config);
    let until_tick = tick + config.search_ticks as u64;
    let heard = world
        .noises
        .heard_where(
            situation.ship,
            situation.here,
            situation.sight,
            tick.saturating_sub(config.think_interval_ticks as u64)..tick,
            |source| {
                let own_decoy = world
                    .decoys
                    .get(source)
                    .is_ok_and(|decoy| decoy.owner == situation.ship);
                !own_decoy && !rigs::is_own_rig(situation, world, source)
            },
        )
        .filter(|_| !jobs::work_begun(situation))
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
        return tracked(situation, world).or(heard).or(Some(situation.goal));
    }
    heard
}

/// Search where the nearest ship (or what passes for one) is that its probes track.
fn tracked(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    situation
        .sight
        .contacts
        .iter()
        .filter(|contact| contact.kind == ContactKind::Tracked)
        .map(|contact| contact.search_point(&world.light_config))
        .min_by(|a, b| {
            a.distance(situation.here)
                .total_cmp(&b.distance(situation.here))
        })
        .map(|point| AiGoal::Search {
            point,
            until_tick: world.tick.0 + world.config.search_ticks as u64,
        })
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
