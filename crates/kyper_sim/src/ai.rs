//! AI pilots. They drive ships through [`ShipInput`] like players do, and only know
//! about enemy ships that are in their [`Sight`] (PLAN §7.3).
//!
//! Each pilot re-evaluates its goal every few ticks, by priority: shoot down a seeker
//! hunting it, then a Guard scout signalling about it (PLAN §9.4), flee a visible enemy it expects to lose against (no shield left, a much
//! weaker gun) and hide behind a rock, fight a visible enemy, search where it lost the enemy it fought or where it
//! heard something it can't see (PLAN §7.5), evacuate with a full-ish hold (fly to an
//! extraction zone, the nearest by route unless enemies or rival transports are there, call a
//! transport, then dock with it, or in respawn matches tether it and load it), or, while
//! no transport can be called, stash the hold in a loose canister; raid a rival transport
//! with a load that it can shoot down before it gets away, then collect the spill; tow
//! canisters near its transport to it (its own or a rival's), collect nearby pickups, salvage a nearby
//! derelict with the beam, mine a rock, wander. Once its
//! beam is on a derelict, a pilot keeps salvaging until it is empty (or holds nothing it
//! wants) or an enemy shows up. It takes only what it can use, by value, and throws out
//! common crystals or lesser gear to make room for something better ([`loot`]).
//!
//! Whatever the goal, pilots steer around rocks, through the megastructure's openings
//! (PLAN §6.8) and clear of the mines they see, use a
//! shield charge as soon as the shield breaks and a repair kit once the hull is low, and,
//! fleeing from an enemy in sight, drop smoke or a mine behind them.

mod gear;
mod loot;

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;

use crate::arena::ArenaConfig;
use crate::asteroid::{Asteroid, AsteroidFieldConfig, AsteroidShape};
use crate::beam::{BeamConfig, TractorBeam};
use crate::canister::{Canister, CanisterConfig};
use crate::canister_mount::CanisterMounts;
use crate::crystal::CrystalDeposit;
use crate::drill::{Drill, DrillConfig};
use crate::extraction_zone::ExtractionZone;
use crate::fitting::Fitting;
use crate::guards::{GuardScout, GuardShip, firepower};
use crate::health::{Health, Shield};
use crate::hold::{Hold, HoldConfig};
use crate::input::{CarriedCanister, InventoryAction, ShipInput, Steering};
use crate::inventory::{InventoryConfig, within_reach};
use crate::item::{ItemConfig, ItemKind, ItemUse};
use crate::light::{LightConfig, Sight};
use crate::loadout::{Gear, Loadout, LoadoutFitting};
use crate::match_loop::MatchSettings;
use crate::megastructure::{MegastructureFootprint, MegastructureOpenings, MegastructureSegment};
use crate::mine::{Mine, MineConfig};
use crate::noise::Noises;
use crate::pickup::Pickup;
use crate::rng::SimRng;
use crate::salvage::{Derelict, HatchContents, SpotState};
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipConfig, ShipInactive, Turret, nearest_distance, spawn_ship};
use crate::ship_stats::ModuleConfig;
use crate::transport::{Transport, TransportConfig, TransportState};
use crate::weapon::{HitSurface, WeaponConfigs, WeaponKind, Weapons};
use crate::{SimSet, SimTick, TICK_HZ, is_authoritative};
pub use gear::StartingGearOdds;
use gear::gear_grade;
use loot::{LootSense, Room};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct AiConfig {
    pub think_interval_ticks: u32,
    /// Enemies closer than this are engaged.
    pub engage_range: f32,
    /// Fire when the barrel is within this angle (rad) of where the pilot aims.
    pub fire_tolerance: f32,
    /// Largest angle (rad) by which a pilot misjudges the intercept point. Re-rolled each
    /// time it thinks, so it hits some volleys and misses others.
    pub aim_error: f32,
    /// How long (ticks) a pilot takes to open fire on an enemy it just spotted.
    pub reaction_ticks: u32,
    /// In a fight, pilots fire their guns in bursts of `burst_ticks`, then pause for
    /// `burst_pause_ticks`. The mining laser burns for as long as it is on target.
    pub burst_ticks: u32,
    pub burst_pause_ticks: u32,
    /// Call a transport and evacuate once the hold is this full (0..1).
    pub evacuate_fill: f32,
    /// Choosing an extraction zone to call from, a pilot weighs each zone's route (m) plus
    /// this (m) for each enemy it sees within `zone_danger_range` (m) of the zone and each
    /// rival transport called there.
    pub zone_danger_cost: f32,
    pub zone_danger_range: f32,
    /// A pilot keeps to the zone it is heading for unless another is this much (m) better.
    pub zone_stickiness: f32,
    /// Once this far (m) inside its zone's rim, a pilot stops and holds the beacon.
    pub zone_inset: f32,
    pub collect_range: f32,
    pub mine_range: f32,
    /// Distance (m) off the vein to head for while beaming it, before the drill flies the
    /// ship in.
    pub mining_standoff: f32,
    /// Salvage derelicts with sealed hatches this close (m) while no enemy is in sight.
    pub salvage_range: f32,
    /// Distance (m) to keep off a derelict's hull (its bounding radius) while beaming it.
    pub salvage_standoff: f32,
    /// Distance (m) from a loading transport's centre to hold while tethered to it.
    pub tether_standoff: f32,
    /// Loose canisters this close (m) to its transport, while it collects them, a pilot
    /// tows there.
    pub bank_range: f32,
    /// Distance (m) off the transport's hull to tow a canister to: the canister trails
    /// behind, within the transport's pull.
    pub bank_standoff: f32,
    /// Rival transports with a load this close (m) are raided, if the pilot can shoot them
    /// down before they leave the arena.
    pub raid_range: f32,
    /// Distance (m) from a raided transport's centre to hold while shooting it.
    pub raid_standoff: f32,
    /// Share of its shots a raiding pilot counts on landing, when it reckons whether it can
    /// shoot a transport down in time.
    pub raid_hit_fraction: f32,
    /// Distance (m) to keep from a mine beyond its trigger radius.
    pub mine_margin: f32,
    /// Distance (m) to keep off the megastructure's cross-sections while flying through
    /// its openings.
    pub megastructure_clearance: f32,
    /// Relative odds of the weapon and the fitting each AI ship starts a match with. Both
    /// are its own, so killing one pays off with them (a destroyed ship drops no free
    /// loadout).
    pub starting_gear: StartingGearOdds,
    /// Hold a grenade launcher's fire while the target is closer than its blast radius
    /// plus this (m), out of its own blast.
    pub blast_margin: f32,
    /// Flee an enemy that would break the pilot's shield and hull in less than this times
    /// as long as the pilot would take to break the enemy's (both at their weapons'
    /// sustained rates, the pilot's shield charges counted in).
    pub flee_odds: f32,
    /// A full hold makes a pilot careful: it raises the odds it takes to fight by this
    /// share (`flee_odds × (1 + cargo_caution × fill)`).
    pub cargo_caution: f32,
    /// Better gear makes a pilot bold: each grade of its fitting's modules above the free
    /// fitting's (`gear::gear_grade`) lowers the odds it takes to fight by this share
    /// (`odds / (1 + gear_boldness × grade)`).
    pub gear_boldness: f32,
    /// How long (ticks) a fleeing pilot keeps hiding once it no longer sees the enemy.
    pub flee_ticks: u32,
    /// A fleeing pilot hides behind a rock at least `cover_radius` (m) across, within
    /// `hide_range` (m), this far (m) beyond the rock's far side from the enemy.
    pub hide_range: f32,
    pub cover_radius: f32,
    pub hide_standoff: f32,
    /// A fleeing pilot fires back at an enemy closer than this (m).
    pub cornered_range: f32,
    /// Use a repair kit once the hull is below this fraction.
    pub repair_below: f32,
    /// Cruise speed (m/s).
    pub cruise_speed: f32,
    /// How long (ticks) a pilot searches for an enemy it lost before it gives up.
    pub search_ticks: u32,
    /// Speed (m/s) while searching: slower than cruising, so a searching ship reads as
    /// one.
    pub search_speed: f32,
    /// On the way to where it lost the enemy, a searching pilot sweeps its headlight this
    /// far (rad) either side of its course; once there, it turns it all around.
    pub search_sweep_angle: f32,
    /// How fast (rad/s) the headlight sweep goes.
    pub search_sweep_rate: f32,
}

impl Default for AiConfig {
    fn default() -> Self {
        Self {
            think_interval_ticks: 16,
            engage_range: 30.0,
            fire_tolerance: 0.08,
            aim_error: 0.2,
            reaction_ticks: 64,
            burst_ticks: 16,
            burst_pause_ticks: 48,
            evacuate_fill: 0.6,
            // Worth flying about half the arena round to avoid a fight.
            zone_danger_cost: 150.0,
            zone_danger_range: 60.0,
            zone_stickiness: 30.0,
            zone_inset: 6.0,
            collect_range: 40.0,
            mine_range: 90.0,
            mining_standoff: 6.0,
            salvage_range: 40.0,
            salvage_standoff: 6.0,
            // Clear of the hull (7 m to the nose), well within beam range.
            tether_standoff: 11.0,
            bank_range: 40.0,
            bank_standoff: 3.0,
            raid_range: 80.0,
            // Off the hull (7 m to the nose) and out of a grenade's blast.
            raid_standoff: 15.0,
            raid_hit_fraction: 0.8,
            mine_margin: 2.5,
            // The hull reaches 1.4 m out from the centre; the openings are at least 18 m wide.
            megastructure_clearance: 4.0,
            starting_gear: StartingGearOdds::default(),
            blast_margin: 2.5,
            // Even odds are worth a fight; worse are not.
            flee_odds: 1.0,
            // A full hold needs twice the odds.
            cargo_caution: 1.0,
            // A ram bow and strong jets (grade 3) take a fight at about 0.7 odds.
            gear_boldness: 0.15,
            flee_ticks: 6 * TICK_HZ as u32,
            hide_range: 70.0,
            cover_radius: 3.0,
            hide_standoff: 4.0,
            cornered_range: 12.0,
            repair_below: 0.7,
            cruise_speed: 14.0,
            search_ticks: 4 * TICK_HZ as u32,
            search_speed: 7.0,
            search_sweep_angle: 0.7,
            search_sweep_rate: 2.0,
        }
    }
}

#[derive(Component, Reflect, Debug, Clone)]
#[reflect(Component)]
pub struct AiPilot {
    pub goal: AiGoal,
    pub next_think_tick: u64,
    /// Current misjudgement of the intercept point (rad), within `AiConfig::aim_error`.
    pub aim_error: f32,
}

impl Default for AiPilot {
    fn default() -> Self {
        Self {
            goal: AiGoal::Idle,
            next_think_tick: 0,
            aim_error: 0.0,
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
    /// Get away from `threat`, an enemy it expects to lose against: hide at `hide_at`,
    /// behind a rock from where it last saw the threat, and keep out of sight until
    /// `until_tick`. Fires back only if the threat comes close.
    Flee {
        threat: Entity,
        hide_at: Vec2,
        until_tick: u64,
    },
    /// Fight `enemy`, holding fire until `fire_from_tick` (the pilot's reaction time).
    Engage {
        enemy: Entity,
        fire_from_tick: u64,
    },
    /// Lost sight of the enemy it fought, or heard a noise it can't see the source of: fly
    /// to `point`, where it expects the enemy or heard the noise, with the lights on and
    /// the headlight sweeping, until `until_tick`.
    Search {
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
    /// Shoot down a rival's transport for its load.
    Raid {
        transport: Entity,
    },
    /// Tow a loose canister to our transport, which collects it.
    Bank {
        canister: Entity,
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
        );
}

pub fn spawn_ai_ship(commands: &mut Commands, config: &ShipConfig, position: Vec2) -> Entity {
    let ship = spawn_ship(commands, config, position);
    commands
        .entity(ship)
        .insert((Name::new("AI ship"), AiPilot::default()));
    ship
}

/// Spawn `MatchSettings::ai_count` ships spread over the arena, clear of rocks and other ships,
/// each with a weapon and a fitting of its own from `AiConfig::starting_gear`.
pub(crate) fn spawn_ai_ships(
    mut commands: Commands,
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
    let hazards: Vec<Vec2> = hazards.iter().map(|position| position.0).collect();
    let rocks: Vec<(Vec2, f32)> = asteroids
        .iter()
        .map(|(p, shape)| {
            (
                p.0,
                shape
                    .vertices
                    .iter()
                    .map(|v| v.length())
                    .fold(0.0, f32::max),
            )
        })
        .collect();
    let mut taken: Vec<Vec2> = ships.iter().map(|p| p.0).collect();
    for number in 1..=settings.ai_count {
        // The first spot clear of everything, or else the one farthest from the hazards
        // that is clear of rocks and ships.
        let mut spot = Vec2::ZERO;
        let mut best: Option<(Vec2, f32)> = None;
        for _ in 0..64 {
            spot = Vec2::from_angle(rng.random_range(0.0..TAU))
                * rng.random_range(arena.radius * 0.35..arena.radius * 0.8);
            let clear_of_rocks = rocks.iter().all(|(p, r)| p.distance(spot) > r + 4.0)
                && footprint.is_clear(spot, 6.0);
            let clear_of_ships = taken.iter().all(|p| p.distance(spot) > 40.0);
            if !clear_of_rocks || !clear_of_ships {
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
        let weapon = config.starting_gear.roll_weapon(&mut rng);
        let fitting = config.starting_gear.roll_fitting(&mut rng);
        // One with a found weapon carries the cannon as a spare, to fall back on.
        let mut carried = Gear::default();
        if weapon != Loadout::FREE_WEAPON {
            carried.weapons.push(Loadout::FREE_WEAPON);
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
            Weapons::new(weapon),
            Loadout {
                fitting: LoadoutFitting::Owned(fitting),
                weapon,
                carried,
            },
        ));
    }
}

pub(crate) fn choose_goals(
    tick: Res<SimTick>,
    config: Res<AiConfig>,
    light_config: Res<LightConfig>,
    noises: Res<Noises>,
    arena: Res<ArenaConfig>,
    mut rng: ResMut<SimRng>,
    hold_config: Res<HoldConfig>,
    (canister_config, transport_config, weapon_configs, item_config, footprint, inventory_config): (
        Res<CanisterConfig>,
        Res<TransportConfig>,
        WeaponConfigs,
        Res<ItemConfig>,
        Res<MegastructureFootprint>,
        Res<InventoryConfig>,
    ),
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
    ships: Query<
        (&Position, &Weapons, &Shield, &Health, Option<&GuardShip>),
        (With<Ship>, Without<ShipInactive>),
    >,
    transports: Query<(Entity, &Transport, &Position, &Rotation, &Shield, &Health)>,
    canisters: Query<(Entity, &Canister, &Position)>,
    pickups: Query<(Entity, &Position, &Pickup)>,
    asteroids: Query<(Entity, &Position, &CrystalDeposit, Option<&AsteroidShape>), With<Asteroid>>,
    (seekers, scouts): (Query<&Seeker>, Query<&GuardScout>),
    (derelicts, zones, openings): (
        Query<(Entity, &Derelict, &HatchContents, &Position)>,
        Query<(Entity, &ExtractionZone)>,
        Res<MegastructureOpenings>,
    ),
) {
    for (ship, mut pilot, position, (hold, mounts), weapons, sight, shield, health, fitting) in
        &mut pilots
    {
        let sense = LootSense {
            hold,
            weapons,
            hold_config: &hold_config,
            inventory_config: &inventory_config,
        };
        if tick.0 < pilot.next_think_tick {
            continue;
        }
        pilot.next_think_tick = tick.0 + config.think_interval_ticks as u64;
        pilot.aim_error = rng.random_range(-config.aim_error..=config.aim_error);
        let here = position.0;
        let nearest = |candidates: &mut dyn Iterator<Item = (Entity, Vec2)>| {
            candidates
                .map(|(entity, p)| (entity, p.distance(here)))
                .min_by(|a, b| a.1.total_cmp(&b.1))
        };

        // A seeker shows itself with its flame while it hunts, so a pilot sees the one
        // hunting it as long as the seeker sees the pilot.
        let seeker = sight.visible.iter().copied().find(
            |&e| matches!(seekers.get(e), Ok(Seeker::Hunting { target, .. }) if *target == ship),
        );
        // A scout shows itself with its pulse while it signals.
        let scout = sight.visible.iter().copied().find(|&e| {
            scouts
                .get(e)
                .is_ok_and(|scout| scout.signalling() == Some(ship))
        });
        let enemy_in_sight = sight.visible.iter().any(|&e| ships.contains(e));
        let weapon = combat_weapon(weapons, hold, &weapon_configs);
        // Of the enemies in reach, the weakest: the one our weapon breaks soonest, so a
        // pilot finishes the one whose shield it broke rather than turning to the next.
        // Between equals, the nearest.
        let enemy = sight
            .visible
            .iter()
            .filter_map(|&e| {
                let (p, _, enemy_shield, enemy_health, _) = ships.get(e).ok()?;
                let break_secs = time_to_break(
                    &weapon_configs,
                    weapon,
                    enemy_shield.charge,
                    enemy_health.current,
                );
                Some((e, p.0.distance(here), break_secs))
            })
            .filter(|(_, distance, _)| *distance <= config.engage_range)
            .min_by(|a, b| a.2.total_cmp(&b.2).then(a.1.total_cmp(&b.1)))
            .map(|(e, distance, _)| (e, distance));
        // Look for the enemy we fought where we lost it, otherwise where we heard something
        // we can't see since we last thought, then keep at it for a while.
        let heard = noises
            .heard(
                ship,
                here,
                sight,
                tick.0.saturating_sub(config.think_interval_ticks as u64)..tick.0,
            )
            .map(|noise| AiGoal::Search {
                point: noise.position,
                until_tick: tick.0 + config.search_ticks as u64,
            });
        let search = match pilot.goal {
            AiGoal::Engage { enemy, .. } => sight
                .contact(enemy)
                .map(|contact| AiGoal::Search {
                    point: contact.search_point(&light_config),
                    until_tick: tick.0 + config.search_ticks as u64,
                })
                .or(heard),
            AiGoal::Search { until_tick, .. } if tick.0 < until_tick => heard.or(Some(pilot.goal)),
            AiGoal::Idle
            | AiGoal::ShootSeeker { .. }
            | AiGoal::ShootScout { .. }
            | AiGoal::Flee { .. }
            | AiGoal::Search { .. }
            | AiGoal::CallTransport { .. }
            | AiGoal::Evacuate { .. }
            | AiGoal::Stash { .. }
            | AiGoal::Raid { .. }
            | AiGoal::Bank { .. }
            | AiGoal::Collect { .. }
            | AiGoal::Salvage { .. }
            | AiGoal::Mine { .. }
            | AiGoal::Wander { .. } => heard,
        };
        let fill = hold.fill(&hold_config);
        let has_room_for_crystals = hold.room_for_crystals(&hold_config) > 0;
        // One transport per ship: meet ours if it is coming (or still takes cargo as it
        // leaves), otherwise call one. After a blocked lane, get on with something else until
        // the beacon can be used again.
        let evacuation = match transports.iter().find(|(_, transport, ..)| {
            transport.caller == ship
                && (transport.holds_off_caller(*tick) || transport.state.takes_cargo(tick.0))
        }) {
            Some((transport, ours, ..))
                if ours.is_coming_for_caller() || ours.state.takes_cargo(tick.0) =>
            {
                Some(AiGoal::Evacuate { transport })
            }
            Some(_) => None,
            None => {
                // The zone with the shortest route (round the megastructure if it is in the
                // way), counting the enemies in sight near it and the rival transports
                // called there as a detour each.
                let heading_for = match pilot.goal {
                    AiGoal::CallTransport { zone } => Some(zone),
                    _ => None,
                };
                zones
                    .iter()
                    .map(|(entity, zone)| {
                        let route = match openings.waypoint(
                            here,
                            zone.centre(),
                            config.megastructure_clearance,
                            arena.radius,
                        ) {
                            Some(waypoint) => {
                                here.distance(waypoint) + waypoint.distance(zone.centre())
                            }
                            None => here.distance(zone.centre()),
                        };
                        let enemies = sight
                            .visible
                            .iter()
                            .filter_map(|&e| ships.get(e).ok())
                            .filter(|(p, ..)| {
                                p.0.distance(zone.centre()) <= config.zone_danger_range
                            })
                            .count();
                        let rivals = transports
                            .iter()
                            .filter(|(_, transport, ..)| {
                                transport.caller != ship && zone.contains(transport.beacon)
                            })
                            .count();
                        let stay = if heading_for == Some(entity) {
                            config.zone_stickiness
                        } else {
                            0.0
                        };
                        let cost =
                            route + (enemies + rivals) as f32 * config.zone_danger_cost - stay;
                        (entity, cost)
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(zone, _)| AiGoal::CallTransport { zone })
            }
        };
        let loose = || canisters.iter();
        // No transport to be had: put the hold somewhere safer than the ship, a canister on a
        // mount first (no trip), else the nearest loose one (reeled onto a free mount once
        // beamed, `fly_to_goals`).
        let mounted_with_room = mounts
            .mounted()
            .find(|(_, canister)| canister.crystals.units() < canister_config.capacity)
            .map(|(mount, _)| (CarriedCanister::Mounted(mount), 0.0));
        let stash = mounted_with_room
            .or_else(|| {
                nearest(
                    &mut loose()
                        .filter(|(_, canister, _)| canister.has_room(&canister_config))
                        .map(|(e, _, p)| (e, p.0)),
                )
                .map(|(canister, distance)| (CarriedCanister::Towed(canister), distance))
            })
            .filter(|(_, distance)| {
                evacuation.is_none()
                    && !hold.crystals().is_empty()
                    && *distance <= config.collect_range
            });
        // Canisters near our transport, ours or anyone's, are as good as banked once towed there.
        let bank = transports
            .iter()
            .find(|(_, transport, ..)| {
                transport.caller == ship && transport.state.collects_canisters(tick.0)
            })
            .and_then(|(transport, _, transport_position, rotation, ..)| {
                let near = loose()
                    .filter(|(_, canister, _)| !canister.crystals.is_empty())
                    .map(|(e, _, p)| {
                        (
                            e,
                            transport_config.distance_to_hull(transport_position.0, *rotation, p.0),
                        )
                    })
                    .filter(|(_, distance)| *distance <= config.bank_range)
                    .min_by(|a, b| a.1.total_cmp(&b.1));
                near.map(|(canister, _)| AiGoal::Bank {
                    canister,
                    transport,
                })
            });
        // A rival's transport with a load, which we can shoot down before it leaves the arena:
        // get there, then break its shield and hull at our best weapon's sustained rate.
        let damage_rate = |surface| {
            (weapon_configs.sustained_damage_rate(weapon, surface) * config.raid_hit_fraction)
                .max(1e-3)
        };
        let raid = nearest(
            &mut transports
                .iter()
                .filter(|(_, transport, transport_position, _, shield, health)| {
                    let Some(time_left) = transport_config.time_left_under_fire(
                        transport.state,
                        transport_position.0,
                        shield,
                        damage_rate(HitSurface::Shield),
                        &arena,
                        tick.0,
                    ) else {
                        return false;
                    };
                    let approach = (transport_position.0.distance(here) - config.raid_standoff)
                        .max(0.0)
                        / config.cruise_speed;
                    let shooting = shield.charge.max(0.0) / damage_rate(HitSurface::Shield)
                        + health.current / damage_rate(HitSurface::Hull);
                    transport.caller != ship
                        && !transport.load().is_empty()
                        && approach + shooting <= time_left
                })
                .map(|(transport, _, transport_position, ..)| (transport, transport_position.0)),
        )
        .filter(|(_, distance)| *distance <= config.raid_range && has_room_for_crystals);
        // Crystals while there is room, and whatever it wants and can make room for.
        let pickup = nearest(
            &mut pickups
                .iter()
                .filter(|(.., pickup)| match pickup.thing() {
                    None => pickup.fits(hold, &hold_config),
                    Some(thing) => sense.room_for(thing) != Room::None,
                })
                .map(|(e, p, _)| (e, p.0)),
        )
        .filter(|(_, distance)| *distance <= config.collect_range);
        // The best vein in reach: worth going further for a rarer kind.
        let rock = asteroids
            .iter()
            .filter(|(_, _, deposit, _)| deposit.reserve > 0)
            .map(|(rock, position, deposit, _)| {
                (rock, position.0.distance(here), deposit.kind.credits())
            })
            .filter(|(_, distance, _)| *distance <= config.mine_range && has_room_for_crystals)
            .min_by(|a, b| {
                let cost = |(_, distance, credits): &(Entity, f32, u32)| {
                    distance / (1.0 + *credits as f32 * 0.25)
                };
                cost(a).total_cmp(&cost(b))
            })
            .map(|(rock, distance, _)| (rock, distance));
        // A derelict with hatches still to open, or open ones holding something it wants.
        let worth_salvaging = |derelict: &Derelict, contents: &HatchContents| {
            derelict.has_sealed_spots()
                || contents
                    .0
                    .iter()
                    .flatten()
                    .any(|&loot| sense.room_for_loot(loot) != Room::None)
        };
        // Once the beam is on, keep at it until the derelict is empty.
        let salvaging = match pilot.goal {
            AiGoal::Salvage { body }
                if derelicts.get(body).is_ok_and(|(_, derelict, contents, _)| {
                    worth_salvaging(derelict, contents)
                }) && !enemy_in_sight =>
            {
                Some(AiGoal::Salvage { body })
            }
            AiGoal::Idle
            | AiGoal::ShootSeeker { .. }
            | AiGoal::ShootScout { .. }
            | AiGoal::Flee { .. }
            | AiGoal::Engage { .. }
            | AiGoal::Search { .. }
            | AiGoal::CallTransport { .. }
            | AiGoal::Evacuate { .. }
            | AiGoal::Stash { .. }
            | AiGoal::Raid { .. }
            | AiGoal::Bank { .. }
            | AiGoal::Collect { .. }
            | AiGoal::Salvage { .. }
            | AiGoal::Mine { .. }
            | AiGoal::Wander { .. } => None,
        };
        let salvage = nearest(
            &mut derelicts
                .iter()
                .filter(|(_, derelict, contents, _)| worth_salvaging(derelict, contents))
                .map(|(body, _, _, p)| (body, p.0)),
        )
        .filter(|(_, distance)| *distance <= config.salvage_range && !enemy_in_sight);

        // Flee an enemy that would win the fight, and keep fleeing while it is in sight. The
        // Guards fight together, so the ones in sight count as one enemy. The fuller the
        // hold, the more there is to lose: the better the odds it takes to fight. Better
        // gear makes a pilot bolder: the worse the odds it takes.
        let odds = config.flee_odds * (1.0 + config.cargo_caution * fill)
            / (1.0 + config.gear_boldness * gear_grade(fitting.spine()) as f32);
        let outmatched = |enemy: Entity| {
            let Ok((.., guard)) = ships.get(enemy) else {
                return false;
            };
            let enemies: Vec<_> = if guard.is_some() {
                sight
                    .visible
                    .iter()
                    .filter_map(|&e| ships.get(e).ok())
                    .filter(|(.., guard)| guard.is_some())
                    .collect()
            } else {
                ships.get(enemy).into_iter().collect()
            };
            let shield_charges = hold.count(ItemKind::ShieldCharge) as f32
                * item_config.shield_charge_amount.min(shield.max);
            let enemy_rate = |surface| {
                enemies
                    .iter()
                    .map(|(_, enemy_weapons, .., guard)| {
                        weapon_configs.sustained_damage_rate(enemy_weapons.fitted(), surface)
                            * firepower(*guard)
                    })
                    .sum::<f32>()
                    .max(1e-3)
            };
            let survive_secs = (shield.charge + shield_charges).max(0.0)
                / enemy_rate(HitSurface::Shield)
                + health.current.max(0.0) / enemy_rate(HitSurface::Hull);
            let win_secs: f32 = enemies
                .iter()
                .map(|(_, _, enemy_shield, enemy_health, _)| {
                    time_to_break(
                        &weapon_configs,
                        weapon,
                        enemy_shield.charge,
                        enemy_health.current,
                    )
                })
                .sum();
            survive_secs < win_secs * odds
        };
        let fleeing = matches!(pilot.goal, AiGoal::Flee { .. });
        let flee = match enemy {
            Some((threat, _)) if fleeing || outmatched(threat) => {
                let threat_position = ships.get(threat).map_or(here, |(p, ..)| p.0);
                let cover = asteroids.iter().filter_map(|(_, p, _, shape)| {
                    let radius = shape?
                        .vertices
                        .iter()
                        .map(|v| v.length())
                        .fold(0.0, f32::max);
                    (radius >= config.cover_radius).then_some((p.0, radius))
                });
                Some(AiGoal::Flee {
                    threat,
                    hide_at: hiding_spot(here, threat_position, cover, &config, &arena),
                    until_tick: tick.0 + config.flee_ticks as u64,
                })
            }
            Some(_) | None => match pilot.goal {
                AiGoal::Flee { until_tick, .. } if tick.0 < until_tick => Some(pilot.goal),
                AiGoal::Idle
                | AiGoal::ShootSeeker { .. }
                | AiGoal::ShootScout { .. }
                | AiGoal::Flee { .. }
                | AiGoal::Engage { .. }
                | AiGoal::Search { .. }
                | AiGoal::CallTransport { .. }
                | AiGoal::Evacuate { .. }
                | AiGoal::Stash { .. }
                | AiGoal::Raid { .. }
                | AiGoal::Bank { .. }
                | AiGoal::Collect { .. }
                | AiGoal::Salvage { .. }
                | AiGoal::Mine { .. }
                | AiGoal::Wander { .. } => None,
            },
        };

        pilot.goal = if let Some(seeker) = seeker {
            AiGoal::ShootSeeker { seeker }
        } else if let Some(scout) = scout {
            let fire_from_tick = if let AiGoal::ShootScout {
                scout: shooting,
                fire_from_tick,
            } = pilot.goal
                && shooting == scout
            {
                fire_from_tick
            } else {
                tick.0 + config.reaction_ticks as u64
            };
            AiGoal::ShootScout {
                scout,
                fire_from_tick,
            }
        } else if let Some(flee) = flee {
            flee
        } else if let Some((enemy, _)) = enemy {
            let fire_from_tick = match pilot.goal {
                AiGoal::Engage {
                    enemy: engaged,
                    fire_from_tick,
                } if engaged == enemy => fire_from_tick,
                AiGoal::Idle
                | AiGoal::ShootSeeker { .. }
                | AiGoal::ShootScout { .. }
                | AiGoal::Flee { .. }
                | AiGoal::Engage { .. }
                | AiGoal::Search { .. }
                | AiGoal::CallTransport { .. }
                | AiGoal::Evacuate { .. }
                | AiGoal::Stash { .. }
                | AiGoal::Raid { .. }
                | AiGoal::Bank { .. }
                | AiGoal::Collect { .. }
                | AiGoal::Salvage { .. }
                | AiGoal::Mine { .. }
                | AiGoal::Wander { .. } => tick.0 + config.reaction_ticks as u64,
            };
            AiGoal::Engage {
                enemy,
                fire_from_tick,
            }
        } else if let Some(salvaging) = salvaging {
            salvaging
        } else if let Some(search) = search {
            search
        } else if let Some(evacuation) = evacuation.filter(|_| {
            // Once at it, keep loading until the hold is empty, though it drops below the fill.
            let evacuating =
                matches!(pilot.goal, AiGoal::Evacuate { .. }) && !hold.crystals().is_empty();
            fill >= config.evacuate_fill || evacuating
        }) {
            evacuation
        } else if let Some((canister, _)) = stash.filter(|_| {
            // Once at it, keep filling until the hold is empty.
            fill >= config.evacuate_fill || matches!(pilot.goal, AiGoal::Stash { .. })
        }) {
            AiGoal::Stash { canister }
        } else if let Some((transport, _)) = raid {
            AiGoal::Raid { transport }
        } else if let Some(bank) = bank {
            bank
        } else if let Some((pickup, _)) = pickup {
            AiGoal::Collect { pickup }
        } else if let Some((body, _)) = salvage {
            AiGoal::Salvage { body }
        } else if let Some((asteroid, _)) = rock {
            AiGoal::Mine { asteroid }
        } else {
            match pilot.goal {
                // Keep wandering towards the same point until close.
                AiGoal::Wander { point } if point.distance(here) > 10.0 => AiGoal::Wander { point },
                // Somewhere it can get to: not in the megastructure.
                _ => {
                    let mut point = Vec2::ZERO;
                    for _ in 0..8 {
                        point = Vec2::from_angle(rng.random_range(0.0..TAU))
                            * rng.random_range(0.0..arena.radius * 0.8);
                        if footprint.is_clear(point, config.megastructure_clearance) {
                            break;
                        }
                    }
                    AiGoal::Wander { point }
                }
            }
        };
    }
}

/// The weapon a pilot fights with: of the fitted one and its spares, the one that wears a
/// shield down fastest (the fitted one on a tie).
fn combat_weapon(weapons: &Weapons, hold: &Hold, configs: &WeaponConfigs) -> WeaponKind {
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

fn fly_to_goals(
    tick: Res<SimTick>,
    config: Res<AiConfig>,
    weapon_configs: WeaponConfigs,
    transport_config: Res<TransportConfig>,
    mine_config: Res<MineConfig>,
    (beam_config, drill_config, hold_config, inventory_config): (
        Res<BeamConfig>,
        Res<DrillConfig>,
        Res<HoldConfig>,
        Res<InventoryConfig>,
    ),
    modules: Res<ModuleConfig>,
    (arena, openings): (Res<ArenaConfig>, Res<MegastructureOpenings>),
    spatial: SpatialQuery,
    mut pilots: Query<
        (
            Entity,
            &AiPilot,
            &mut ShipInput,
            &Position,
            &Turret,
            &LinearVelocity,
            &Sight,
            &Weapons,
            (&Hold, &CanisterMounts),
            &TractorBeam,
            &Drill,
        ),
        Without<ShipInactive>,
    >,
    bodies: Query<(&Position, Option<&LinearVelocity>)>,
    transports: Query<(&Transport, &Position, &Rotation)>,
    asteroids: Query<(&Position, &Rotation, &CrystalDeposit)>,
    derelicts: Query<(
        &Derelict,
        &HatchContents,
        &Position,
        &Rotation,
        &LinearVelocity,
    )>,
    (mines, pickups, zones): (
        Query<&Position, With<Mine>>,
        Query<&Pickup>,
        Query<&ExtractionZone>,
    ),
    obstacles: Query<(), Or<(With<Asteroid>, With<MegastructureSegment>)>>,
) {
    for (
        ship,
        pilot,
        mut input,
        position,
        turret,
        velocity,
        sight,
        weapons,
        (hold, mounts),
        beam,
        drill,
    ) in &mut pilots
    {
        let here = position.0;
        let barrel = turret.direction();
        let weapon = weapons.active().kind();
        let sense = LootSense {
            hold,
            weapons,
            hold_config: &hold_config,
            inventory_config: &inventory_config,
        };
        // How the pilot gets what it wants into the hold: take it, or first throw out what
        // makes room. A press acts once, so it lets go every other tick to press again.
        let press_for = |room: Room, take: InventoryAction| {
            let press = match room {
                Room::Fits => Some(take),
                Room::Drop(action) => Some(action),
                Room::None => None,
            };
            press.filter(|_| tick.0.is_multiple_of(2))
        };
        // Each shot is led by its own flight time (the slow shell most, the beam not at all).
        let flight_time = |distance| weapon_configs.flight_time(weapon, distance);
        let range = weapon_configs.range(weapon);
        // Where a shot may land, at the least, so its blast spares us.
        let min_fire_distance = match weapon {
            WeaponKind::GrenadeLauncher => {
                weapon_configs.grenade_launcher.blast.radius + config.blast_margin
            }
            WeaponKind::MiningLaser | WeaponKind::Cannon | WeaponKind::ChargeCannon => 0.0,
        };
        let in_range = |distance: f32| distance > min_fire_distance && distance < range;
        // Seek `target`, by way of an opening if the megastructure is in the way.
        let steer = |velocity: Vec2, target: Vec2, speed: f32, arrival_radius: f32| match openings
            .waypoint(here, target, config.megastructure_clearance, arena.radius)
        {
            Some(waypoint) => seek(here, velocity, waypoint, speed, 0.0),
            None => seek(here, velocity, target, speed, arrival_radius),
        };
        let mut next = ShipInput::default();
        // Fight with the best weapon aboard: equip it once (a press acts once).
        let wanted_weapon = match pilot.goal {
            AiGoal::ShootSeeker { .. }
            | AiGoal::ShootScout { .. }
            | AiGoal::Flee { .. }
            | AiGoal::Engage { .. }
            | AiGoal::Raid { .. } => Some(combat_weapon(weapons, hold, &weapon_configs)),
            AiGoal::Mine { .. }
            | AiGoal::Idle
            | AiGoal::Search { .. }
            | AiGoal::CallTransport { .. }
            | AiGoal::Evacuate { .. }
            | AiGoal::Stash { .. }
            | AiGoal::Bank { .. }
            | AiGoal::Collect { .. }
            | AiGoal::Salvage { .. }
            | AiGoal::Wander { .. } => None,
        };
        next.inventory = wanted_weapon
            .filter(|&wanted| wanted != weapons.fitted())
            .map(InventoryAction::Equip);
        // World-space thrust: AI pilots fly twin-stick (`Steering::Absolute`).
        let mut thrust = Vec2::ZERO;

        match pilot.goal {
            AiGoal::Idle => {}
            AiGoal::ShootSeeker { seeker } => {
                if let Ok((target, target_velocity)) = bodies.get(seeker) {
                    // Perfect aim and no reaction time: a seeker is small and closes fast.
                    let offset = target.0 - here;
                    let relative_velocity =
                        target_velocity.map_or(Vec2::ZERO, |v| v.0) - velocity.0;
                    next.aim = offset + relative_velocity * flight_time(offset.length());
                    next.fire = barrel.angle_to(next.aim).abs() < config.fire_tolerance
                        && in_range(next.aim.length());
                    // Backing away buys time to shoot it before it gets close.
                    let away = here - offset.normalize_or(Vec2::X) * config.engage_range;
                    thrust = steer(velocity.0, away, config.cruise_speed, 0.0);
                }
            }
            AiGoal::ShootScout {
                scout,
                fire_from_tick,
            } => {
                if let Ok((target, target_velocity)) = bodies.get(scout) {
                    // Perfect aim, like at a seeker, after the reaction time: a pilot gets
                    // about half a second to kill it before its signal is done. Close in
                    // while it is out of range.
                    let offset = target.0 - here;
                    let relative_velocity =
                        target_velocity.map_or(Vec2::ZERO, |v| v.0) - velocity.0;
                    next.aim = offset + relative_velocity * flight_time(offset.length());
                    next.fire = tick.0 >= fire_from_tick
                        && barrel.angle_to(next.aim).abs() < config.fire_tolerance
                        && in_range(next.aim.length());
                    if !in_range(offset.length() * 1.5) {
                        thrust = steer(velocity.0, target.0, config.cruise_speed, 0.0);
                    }
                }
            }
            AiGoal::Flee {
                threat, hide_at, ..
            } => {
                // Lights off, full speed to cover; fire back only at a threat that is close
                // and in sight, so as not to show where we are.
                thrust = steer(velocity.0, hide_at, config.cruise_speed, 3.0);
                next.aim = thrust;
                let close_threat = sight
                    .visible
                    .contains(&threat)
                    .then(|| bodies.get(threat).ok())
                    .flatten()
                    .filter(|(target, _)| target.0.distance(here) < config.cornered_range);
                if let Some((target, target_velocity)) = close_threat {
                    let offset = target.0 - here;
                    let relative_velocity =
                        target_velocity.map_or(Vec2::ZERO, |v| v.0) - velocity.0;
                    let intercept = offset + relative_velocity * flight_time(offset.length());
                    next.aim = Rot2::radians(pilot.aim_error) * intercept;
                    let on_target = barrel.angle_to(next.aim).abs() < config.fire_tolerance
                        && in_range(intercept.length());
                    next.fire =
                        weapon_configs.sustained_trigger(weapons.active(), on_target, tick.0);
                }
            }
            AiGoal::Search { point, .. } => {
                thrust = steer(velocity.0, point, config.search_speed, 6.0);
                let offset = point - here;
                let sweep = tick.0 as f32 / TICK_HZ as f32 * config.search_sweep_rate;
                next.aim = if offset.length() > 6.0 {
                    Rot2::radians(config.search_sweep_angle * sweep.sin()) * offset
                } else {
                    Vec2::from_angle(sweep)
                };
                next.lights = true;
            }
            AiGoal::Wander { point } => {
                thrust = steer(velocity.0, point, config.cruise_speed * 0.6, 8.0);
                next.aim = thrust;
            }
            AiGoal::Collect { pickup } => {
                if let Ok((target, _)) = bodies.get(pickup) {
                    thrust = steer(velocity.0, target.0, config.cruise_speed * 0.6, 4.0);
                    next.aim = target.0 - here;
                    // Crystals come in on contact; the rest it takes once within reach.
                    if let Some(thing) = pickups.get(pickup).ok().and_then(Pickup::thing)
                        && within_reach(&inventory_config, here, beam, pickup, target.0)
                    {
                        next.inventory =
                            press_for(sense.room_for(thing), InventoryAction::Take(pickup));
                    }
                }
            }
            AiGoal::Salvage { body } => {
                // The open hatches holding something it wants, each with its press.
                let wanted: Vec<(usize, Room)> = derelicts
                    .get(body)
                    .map(|(derelict, contents, ..)| {
                        (0..derelict.spots.len())
                            .filter(|&spot| derelict.spots[spot].state == SpotState::Open)
                            .map(|spot| (spot, sense.room_for_loot(contents.of(spot))))
                            .filter(|(_, room)| *room != Room::None)
                            .collect()
                    })
                    .unwrap_or_default();
                if let Ok((derelict, _, body_position, rotation, body_velocity)) =
                    derelicts.get(body)
                    && let Some(spot) = derelict
                        .nearest_sealed_spot(here, body_position, rotation)
                        .or(wanted.first().map(|(spot, _)| *spot))
                {
                    // Keep a standoff from the drifting hull on our side and beam the hatch
                    // nearest to us.
                    let hatch = derelict.spot_position(spot, body_position, rotation);
                    let outward = (here - body_position.0).normalize_or(Vec2::X);
                    let station = body_position.0
                        + outward
                            * (derelict.kind.bounding_radius(&modules) + config.salvage_standoff);
                    let relative_velocity = velocity.0 - body_velocity.0;
                    thrust = steer(relative_velocity, station, config.cruise_speed * 0.6, 6.0);
                    next.aim = hatch - here;
                    // Let go of anything else the beam caught (a rock in the way), then fire again.
                    next.beam = match *beam {
                        TractorBeam::Attached { target, .. } => target == body,
                        TractorBeam::Broken => false,
                        TractorBeam::Idle | TractorBeam::Searching { .. } => {
                            hatch.distance(here) < beam_config.range * 0.9
                        }
                    };
                    // With the beam on it, take what it wants from the open hatches.
                    if beam.target() == Some(body)
                        && let Some(&(spot, room)) = wanted.first()
                    {
                        next.inventory = press_for(
                            room,
                            InventoryAction::TakeFromHatch {
                                derelict: body,
                                spot,
                            },
                        );
                    }
                }
            }
            AiGoal::CallTransport { zone } => {
                if let Ok(zone) = zones.get(zone) {
                    // Into the zone the shortest way, then stop and call.
                    let area = zone.area();
                    if area.inflate(-config.zone_inset).contains(here) {
                        next.beacon = true;
                        next.brake = true;
                    } else {
                        let inner = area.inflate(-config.zone_inset * 2.0);
                        let inside = here.clamp(inner.min, inner.max);
                        thrust = steer(velocity.0, inside, config.cruise_speed, 4.0);
                        next.aim = thrust;
                    }
                }
            }
            AiGoal::Evacuate { transport: entity } => {
                if let Ok((transport, transport_position, _)) = transports.get(entity) {
                    // The warp hurts ships in the lane, so wait beside it at the beacon,
                    // close enough to dock once the transport is there.
                    let meeting_point = match transport.state {
                        TransportState::WarpingIn { lane, .. } => {
                            let approach = lane.direction();
                            let side = if approach.perp_dot(here - transport.beacon) >= 0.0 {
                                1.0
                            } else {
                                -1.0
                            };
                            let clearance = transport_config.lane_width * 0.5
                                + transport_config.docking_range * 0.6;
                            transport.beacon + approach.perp() * side * clearance
                        }
                        // Hold off the hull and keep the beam on it while the hold empties,
                        // and follow it a little way as it leaves.
                        TransportState::Loading { .. } | TransportState::Hauling { .. } => {
                            let away = (here - transport_position.0).normalize_or(Vec2::X);
                            transport_position.0 + away * config.tether_standoff
                        }
                        TransportState::Aborted { .. }
                        | TransportState::Waiting { .. }
                        | TransportState::Departing { .. }
                        | TransportState::LeavingEmpty { .. } => transport.beacon,
                    };
                    thrust = steer(velocity.0, meeting_point, config.cruise_speed, 6.0);
                    next.aim = thrust;
                    if transport.state.takes_cargo(tick.0) {
                        next.aim = transport_position.0 - here;
                        // Let go of a snapped beam, or one that caught something else on the
                        // way, to fire again.
                        next.beam = match *beam {
                            TractorBeam::Attached { target, .. } => target == entity,
                            TractorBeam::Broken => false,
                            TractorBeam::Idle | TractorBeam::Searching { .. } => {
                                barrel.angle_to(next.aim).abs() < config.fire_tolerance
                                    && here.distance(meeting_point) < config.tether_standoff
                            }
                        };
                    }
                }
            }
            AiGoal::Stash {
                canister: CarriedCanister::Mounted(mount),
            } => {
                // Fill it where it hangs, holding still.
                next.brake = true;
                next.inventory =
                    hold.crystals()
                        .best_kind()
                        .map(|kind| InventoryAction::FillCanister {
                            canister: CarriedCanister::Mounted(mount),
                            kind,
                        });
            }
            AiGoal::Stash {
                canister: CarriedCanister::Towed(canister),
            } => {
                if let Ok((target, _)) = bodies.get(canister) {
                    // Hold still near it, beam it and fill it, reeling it onto a free mount
                    // meanwhile (where it fills on).
                    thrust = steer(velocity.0, target.0, config.cruise_speed * 0.6, 6.0);
                    next.aim = target.0 - here;
                    let holding = beam.target() == Some(canister);
                    next.beam = beam_onto(
                        beam,
                        canister,
                        barrel,
                        next.aim,
                        config.fire_tolerance,
                        beam_config.range * 0.5,
                    );
                    next.inventory = hold.crystals().best_kind().filter(|_| holding).map(|kind| {
                        InventoryAction::FillCanister {
                            canister: CarriedCanister::Towed(canister),
                            kind,
                        }
                    });
                    if holding && mounts.has_free_mount() {
                        next.reel = 1.0;
                    }
                    next.brake = holding;
                }
            }
            AiGoal::Bank {
                canister,
                transport: entity,
            } => {
                if let (Ok((target, _)), Ok((_, transport_position, rotation))) =
                    (bodies.get(canister), transports.get(entity))
                {
                    next.aim = target.0 - here;
                    if beam.target() == Some(canister) {
                        // Tow it to just off the hull and let the transport draw it in.
                        let hull = transport_config.nearest_hull_point(
                            transport_position.0,
                            *rotation,
                            here,
                        );
                        let outward = (here - hull).normalize_or(Vec2::X);
                        let station = hull + outward * config.bank_standoff;
                        thrust = steer(velocity.0, station, config.cruise_speed * 0.5, 6.0);
                        next.beam = true;
                        next.reel = 1.0;
                    } else {
                        thrust = steer(velocity.0, target.0, config.cruise_speed * 0.6, 6.0);
                        next.beam = beam_onto(
                            beam,
                            canister,
                            barrel,
                            next.aim,
                            config.fire_tolerance,
                            beam_config.range * 0.5,
                        );
                    }
                }
            }
            AiGoal::Raid { transport } => {
                if let Ok((target, target_velocity)) = bodies.get(transport) {
                    // Keep pace at a standoff on our side, lead it and keep up a steady fire.
                    let offset = target.0 - here;
                    let target_velocity = target_velocity.map_or(Vec2::ZERO, |v| v.0);
                    let relative_velocity = target_velocity - velocity.0;
                    let intercept = offset + relative_velocity * flight_time(offset.length());
                    next.aim = Rot2::radians(pilot.aim_error) * intercept;
                    let on_target = barrel.angle_to(next.aim).abs() < config.fire_tolerance
                        && in_range(intercept.length())
                        && intercept.length() < config.raid_standoff * 2.0;
                    next.fire =
                        weapon_configs.sustained_trigger(weapons.active(), on_target, tick.0);
                    let station = target.0 - offset.normalize_or(Vec2::X) * config.raid_standoff;
                    thrust = steer(-relative_velocity, station, config.cruise_speed, 6.0);
                }
            }
            AiGoal::Mine { asteroid } => {
                if let Ok((rock, rock_rotation, deposit)) = asteroids.get(asteroid) {
                    let vein = deposit
                        .vein
                        .iter()
                        .map(|point| rock.0 + *rock_rotation * *point)
                        .min_by(|a, b| a.distance(here).total_cmp(&b.distance(here)));
                    if let Some(vein) = vein {
                        next.aim = vein - here;
                        match *drill {
                            // On its way, or clamped on: the drill flies the ship.
                            Drill::Approaching { .. }
                            | Drill::Drilling { .. }
                            | Drill::Releasing { .. } => {}
                            // Head for the vein, beam it and press drill.
                            Drill::Idle => {
                                let outward = (vein - rock.0).normalize_or(Vec2::X);
                                let station = vein + outward * config.mining_standoff;
                                thrust = steer(velocity.0, station, config.cruise_speed * 0.6, 6.0);
                                let held_by_vein = match *beam {
                                    TractorBeam::Attached {
                                        target,
                                        local_anchor,
                                        ..
                                    } => {
                                        target == asteroid
                                            && deposit.nearest_vein_point(local_anchor).is_some_and(
                                                |(_, distance)| distance <= drill_config.vein_reach,
                                            )
                                    }
                                    TractorBeam::Idle
                                    | TractorBeam::Searching { .. }
                                    | TractorBeam::Broken => false,
                                };
                                // Let go of the rock if the beam caught it off the vein.
                                next.beam = if beam.target() == Some(asteroid) {
                                    held_by_vein
                                } else {
                                    beam_onto(
                                        beam,
                                        asteroid,
                                        barrel,
                                        next.aim,
                                        config.fire_tolerance,
                                        beam_config.range * 0.5,
                                    )
                                };
                                // A fresh press: the drill starts on a press.
                                next.drill = held_by_vein && !input.drill;
                            }
                        }
                    }
                }
            }
            AiGoal::Engage {
                enemy,
                fire_from_tick,
            } => {
                if let Ok((target, target_velocity)) = bodies.get(enemy) {
                    let offset = target.0 - here;
                    let relative_velocity =
                        target_velocity.map_or(Vec2::ZERO, |v| v.0) - velocity.0;
                    let intercept = offset + relative_velocity * flight_time(offset.length());
                    next.aim = Rot2::radians(pilot.aim_error) * intercept;
                    let burst_cycle = (config.burst_ticks + config.burst_pause_ticks).max(1) as u64;
                    let in_burst = tick
                        .0
                        .checked_sub(fire_from_tick)
                        .is_some_and(|since| since % burst_cycle < config.burst_ticks as u64);
                    let trigger = match weapon {
                        WeaponKind::MiningLaser => true,
                        WeaponKind::Cannon
                        | WeaponKind::ChargeCannon
                        | WeaponKind::GrenadeLauncher => in_burst,
                    };
                    next.fire = trigger
                        && barrel.angle_to(next.aim).abs() < config.fire_tolerance
                        && in_range(intercept.length());
                    // Keep a medium distance, within reach: close in if far, back off if close.
                    // The laser only hits hard up close.
                    let reach = match weapon {
                        WeaponKind::MiningLaser => weapon_configs.mining_laser.full_strength_range,
                        WeaponKind::Cannon
                        | WeaponKind::ChargeCannon
                        | WeaponKind::GrenadeLauncher => range * 0.75,
                    };
                    let preferred = (config.engage_range * 0.6).min(reach);
                    let station = target.0 - offset.normalize_or(Vec2::X) * preferred;
                    thrust = steer(velocity.0, station, config.cruise_speed, 6.0);
                }
            }
        }

        // Steer around rocks (except the one being mined) and the megastructure in the way.
        let mining = match pilot.goal {
            AiGoal::Mine { asteroid } => Some(asteroid),
            AiGoal::Idle
            | AiGoal::ShootSeeker { .. }
            | AiGoal::ShootScout { .. }
            | AiGoal::Flee { .. }
            | AiGoal::Engage { .. }
            | AiGoal::Search { .. }
            | AiGoal::CallTransport { .. }
            | AiGoal::Evacuate { .. }
            | AiGoal::Stash { .. }
            | AiGoal::Raid { .. }
            | AiGoal::Bank { .. }
            | AiGoal::Collect { .. }
            | AiGoal::Salvage { .. }
            | AiGoal::Wander { .. } => None,
        };
        // A drill busy on a rock the pilot no longer mines is aborted: a fresh press.
        let drill_busy = match *drill {
            Drill::Approaching { .. } | Drill::Drilling { .. } => true,
            Drill::Idle | Drill::Releasing { .. } => false,
        };
        if drill_busy && drill.rock() != mining {
            next.drill = !input.drill;
        }
        thrust = steer_around_rocks(&spatial, ship, here, velocity.0, thrust, |e| {
            obstacles.contains(e) && Some(e) != mining
        });

        // Keep clear of the mines in sight.
        let keep_out = mine_config.trigger_radius + config.mine_margin;
        for mine in sight.visible.iter().filter_map(|&e| mines.get(e).ok()) {
            thrust = avoid_mine(here, velocity.0, thrust, mine.0, keep_out);
        }

        next.steering = Steering::Absolute { thrust };
        input.set_if_neq(next);
    }
}

/// Whether to hold the beam to get it onto `target`, `aim` away: keep it while it holds the
/// target, let go of anything else it caught (or a snapped beam) to fire again, and fire
/// once the barrel points at the target within `range`.
fn beam_onto(
    beam: &TractorBeam,
    target: Entity,
    barrel: Vec2,
    aim: Vec2,
    tolerance: f32,
    range: f32,
) -> bool {
    match *beam {
        TractorBeam::Attached { target: held, .. } => held == target,
        TractorBeam::Broken => false,
        TractorBeam::Idle | TractorBeam::Searching { .. } => {
            barrel.angle_to(aim).abs() < tolerance && aim.length() < range
        }
    }
}

/// Use a shield charge as soon as the shield breaks, and a repair kit once the hull is
/// low; fleeing from a threat in sight, drop smoke, or else a mine. Runs after
/// `fly_to_goals`, which releases the button every tick.
pub(crate) fn use_items(
    config: Res<AiConfig>,
    mut pilots: Query<
        (
            &AiPilot,
            &mut ShipInput,
            &ItemUse,
            &Hold,
            &Shield,
            &Health,
            &Sight,
        ),
        Without<ShipInactive>,
    >,
) {
    for (pilot, mut input, item_use, hold, shield, health, sight) in &mut pilots {
        let carried = |kind: ItemKind| hold.count(kind) > 0;
        let repair = match item_use {
            ItemUse::Using { .. } => None,
            ItemUse::Idle => [
                (ItemKind::ShieldCharge, shield.is_broken()),
                (ItemKind::RepairKit, health.fraction() < config.repair_below),
            ]
            .into_iter()
            .find(|&(kind, needed)| needed && carried(kind))
            .map(|(kind, _)| kind),
        };
        let chased = if let AiGoal::Flee { threat, .. } = pilot.goal {
            sight.visible.contains(&threat)
        } else {
            false
        };
        let cover = [ItemKind::Smoke, ItemKind::Mine]
            .into_iter()
            .find(|&kind| chased && carried(kind));
        let wanted = repair.or(cover);
        if input.use_item != wanted {
            input.use_item = wanted;
        }
    }
}

/// `thrust` adjusted to steer a ship at `here` round the first rock (`is_rock`) ahead on
/// its course: sideways, harder the closer it is.
pub(crate) fn steer_around_rocks(
    spatial: &SpatialQuery,
    ship: Entity,
    here: Vec2,
    velocity: Vec2,
    thrust: Vec2,
    is_rock: impl Fn(Entity) -> bool,
) -> Vec2 {
    let Ok(direction) = Dir2::new(velocity) else {
        return thrust;
    };
    let look_ahead = 5.0 + velocity.length() * 1.2;
    let filter = SpatialQueryFilter::from_excluded_entities([ship]);
    let Some(hit) =
        spatial.cast_ray_predicate(here, direction, look_ahead, true, &filter, &is_rock)
    else {
        return thrust;
    };
    let urgency = 1.0 - hit.distance / look_ahead;
    let side = if direction.perp().dot(hit.normal) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    (thrust + direction.perp() * side * urgency * 1.5 + hit.normal * urgency).clamp_length_max(1.0)
}

/// `thrust` adjusted to keep a ship at `here` out of the `keep_out` radius around a mine:
/// straight away from it once inside, sideways if the course leads too close.
pub(crate) fn avoid_mine(
    here: Vec2,
    velocity: Vec2,
    thrust: Vec2,
    mine: Vec2,
    keep_out: f32,
) -> Vec2 {
    let from_mine = here - mine;
    if from_mine.length() < keep_out {
        return from_mine.normalize_or(Vec2::X);
    }
    let Ok(direction) = Dir2::new(velocity) else {
        return thrust;
    };
    let look_ahead = 5.0 + velocity.length() * 1.2;
    let ahead = (mine - here).dot(*direction);
    if ahead <= 0.0 || ahead > look_ahead {
        return thrust;
    }
    // Where the course passes the mine, seen from the mine.
    let miss = here + *direction * ahead - mine;
    if miss.length() >= keep_out {
        return thrust;
    }
    let side = Dir2::new(miss).map_or(direction.perp(), |side| *side);
    let urgency = 1.0 - ahead / look_ahead;
    (thrust + side * urgency * 2.0 - *direction * urgency).clamp_length_max(1.0)
}

/// Thrust (length <= 1) towards `target`, aiming for `speed` and slowing down within
/// `arrival_radius`.
pub(crate) fn seek(
    here: Vec2,
    velocity: Vec2,
    target: Vec2,
    speed: f32,
    arrival_radius: f32,
) -> Vec2 {
    let offset = target - here;
    let distance = offset.length();
    let desired_speed = if arrival_radius > 0.0 {
        speed * (distance / arrival_radius).min(1.0)
    } else {
        speed
    };
    let desired = offset.normalize_or_zero() * desired_speed;
    ((desired - velocity) * 0.25).clamp_length_max(1.0)
}
