//! How a pilot chooses its goal (PLAN §8): every `AiConfig::think_interval_ticks` it
//! takes the first of these it has a candidate for: the emergencies (seeker, scout, flee,
//! fight), getting out in time ([`extraction`]), searching for an enemy, then whichever job
//! pays best ([`jobs`]). Each has its own function, which says what it wants and whether it
//! can have it. The pilot's temperament ([`Leanings`]) shifts the weights they go by.

mod ambush;
mod extraction;
mod finish;
mod jobs;
pub(super) mod operation;
mod thefts;

use std::cell::RefCell;

use avian2d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;
use rand::RngExt;

use super::combat::{StationaryFighter, is_charging};
use super::flying::safe_surface;
use super::foes::{Judgement, update_foes};
use super::gear::gear_grade;
use super::hiding::{HidingPlaces, Suspicion, update_suspicions};
use super::loot::LootSense;
use super::routes::RouteMap;
use super::sentries::{KnownSentry, SentryQuery, remember_sentries};
use super::{
    AiConfig, AiGoal, AiPilot, Alarm, FledRival, FleeReason, GivenUp, Leanings, NoRoom, OwnMachine,
    Progress, Stance,
};
use crate::SimTick;
use crate::arena::{ArenaConfig, ArenaPart};
use crate::asteroid::Asteroid;
use crate::canister::{Canister, CanisterConfig};
use crate::canister_mount::CanisterMounts;
use crate::clamp::Clamp;
use crate::decoy::Decoy;
use crate::depot::DepotConfig;
use crate::drill::DrillConfig;
use crate::extraction_zone::ExtractionZone;
use crate::fitting::Fitting;
use crate::grappler::Grappler;
use crate::grudge::Grudges;
use crate::guards::{GuardConfig, GuardScout, GuardShip, firepower};
use crate::health::{Health, Shield};
use crate::hold::{Hold, HoldConfig, Thing};
use crate::inventory::InventoryConfig;
use crate::item::{ItemConfig, ItemKind, ItemUse};
use crate::light::{Contact, ContactKind, Exposure, LightConfig, Sight};
use crate::machine::{Machine, MachineAlarm, MachineBodies, MachineConfig};
use crate::match_loop::RunningMatch;
use crate::megastructure::MegastructureFootprint;
use crate::mooring::MooringRoom;
use crate::noise::{Noise, Noises};
use crate::pickup::Pickup;
use crate::rig::{RigConfig, RigKind};
use crate::rng::SimRng;
use crate::salvage::{Derelict, HatchContents, Salvage, SalvageConfig};
use crate::seeker::Seeker;
use crate::sentry::{SentriesAtWork, SentryConfig};
use crate::ship::{Ship, ShipInactive};
use crate::ship_end::ShipEndConfig;
use crate::ship_stats::{ModuleConfig, ShipOutput, ShipStats};
use crate::slice::CrossSection;
use crate::substance::SubstanceDeposit;
use crate::survey::Survey;
use crate::transport::{Transport, TransportConfig};
use crate::tug::{Tug, TugKind};
use crate::weapon::{HitSurface, WeaponConfigs, WeaponKind, Weapons};

/// A ship as `GoalWorld::ships` has it.
type EnemyShip<'a> = (
    &'a Position,
    &'a Weapons,
    &'a Shield,
    &'a Health,
    Option<&'a GuardShip>,
);

/// What goal choice knows of the world, besides the pilots' own ships.
#[derive(SystemParam)]
pub(crate) struct GoalWorld<'w, 's> {
    tick: Res<'w, SimTick>,
    running: Res<'w, RunningMatch>,
    guard_config: Res<'w, GuardConfig>,
    config: Res<'w, AiConfig>,
    rig_config: Res<'w, RigConfig>,
    machine_config: Res<'w, MachineConfig>,
    light_config: Res<'w, LightConfig>,
    noises: Res<'w, Noises>,
    arena: Res<'w, ArenaConfig>,
    hold_config: Res<'w, HoldConfig>,
    canister_config: Res<'w, CanisterConfig>,
    transport_config: Res<'w, TransportConfig>,
    weapon_configs: WeaponConfigs<'w>,
    item_config: Res<'w, ItemConfig>,
    footprint: Res<'w, MegastructureFootprint>,
    hiding: HidingPlaces<'w, 's>,
    routes: RouteMap<'w>,
    inventory_config: Res<'w, InventoryConfig>,
    drill_config: Res<'w, DrillConfig>,
    salvage_config: Res<'w, SalvageConfig>,
    ship_end_config: Res<'w, ShipEndConfig>,
    modules: Res<'w, ModuleConfig>,
    /// What the pilots' ships can still do of what they could undamaged.
    outputs: Query<'w, 's, (&'static ShipStats, &'static ShipOutput), With<Ship>>,
    /// Of the ships in sight, how they move and whether they are drilling, as anyone sees.
    ship_moves: Query<'w, 's, (&'static LinearVelocity, &'static Clamp), With<Ship>>,
    /// Of the ships in sight, what shows of what they carry ([`jobs::spoils`]).
    ship_loads: Query<
        'w,
        's,
        (
            &'static Fitting,
            &'static Weapons,
            &'static Hold,
            &'static CanisterMounts,
            Has<GuardShip>,
        ),
        With<Ship>,
    >,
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
    /// Every rock, with the substances that show in it.
    rocks: Query<
        'w,
        's,
        (
            Entity,
            &'static Position,
            Option<&'static SubstanceDeposit>,
            &'static Rotation,
            &'static CrossSection,
        ),
        With<Asteroid>,
    >,
    seekers: Query<'w, 's, &'static Seeker>,
    scouts: Query<'w, 's, &'static GuardScout>,
    grapplers: Query<'w, 's, (&'static Grappler, &'static Position)>,
    tugs: Query<'w, 's, (&'static Tug, &'static Position)>,
    sentry_config: Res<'w, SentryConfig>,
    sentries: SentryQuery<'w, 's>,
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
    machines: Query<'w, 's, (Entity, &'static Machine, &'static Position)>,
    rotations: Query<'w, 's, &'static Rotation, With<Machine>>,
    machine_bodies: MachineBodies<'w>,
    mooring_room: MooringRoom<'w, 's>,
    depot_config: Res<'w, DepotConfig>,
    sentries_at_work: Query<'w, 's, &'static SentriesAtWork>,
    /// Who did whom harm, of which a pilot notices what it sees ([`super::foes`]).
    grudges: Res<'w, Grudges>,
    ship_names: Query<'w, 's, &'static Name, With<Ship>>,
    decoys: Query<'w, 's, &'static Decoy>,
}

impl GoalWorld<'_, '_> {
    /// The substances a ship with this `survey` knows of in `rock`: those that show, or a hidden
    /// vein its own prospectors found.
    fn known_deposit(&self, survey: &Survey, rock: Entity) -> Option<SubstanceDeposit> {
        let (_, _, showing, ..) = self.rocks.get(rock).ok()?;
        showing.or_else(|| survey.deposit_in(rock)).copied()
    }

    /// The rocks it knows to hold substances: each with where it is and its deposit.
    fn known_deposits(
        &self,
        survey: &Survey,
    ) -> impl Iterator<Item = (Entity, Vec2, SubstanceDeposit)> {
        self.rocks
            .iter()
            .filter_map(|(rock, position, showing, ..)| {
                let deposit = showing.or_else(|| survey.deposit_in(rock))?;
                Some((rock, position.0, *deposit))
            })
    }
}

/// A pilot about to choose: its ship, its goal so far, and what it makes of what it sees.
struct Situation<'a> {
    ship: Entity,
    name: &'a Name,
    /// How its temperament shifts the weights it decides by.
    leanings: &'a Leanings,
    /// Whom it takes for an enemy.
    judgement: Judgement<'a>,
    /// The goal it chose last time.
    goal: AiGoal,
    here: Vec2,
    hold: &'a Hold,
    mounts: &'a CanisterMounts,
    sight: &'a Sight,
    survey: &'a Survey,
    shield: &'a Shield,
    health: &'a Health,
    item_use: &'a ItemUse,
    /// How much of its thrust the ship has left (0..1), and of that forwards.
    thrust_left: f32,
    forward_left: f32,
    /// Whether it can clamp onto a rock to drill it.
    can_clamp: bool,
    fitting: &'a Fitting,
    /// Fights like a [`StationaryFighter`].
    stationary: bool,
    sense: LootSense<'a>,
    /// The weapons it fights with.
    arsenal: Arsenal,
    /// How full its hold is (0..1), the machines aboard left out.
    fill: f32,
    /// How full (0..1) it has to be for it to leave.
    evacuate_fill: f32,
    /// How many more substances it can take.
    substance_room: u32,
    /// Credits of the substances it carries, in the hold and on its mounts, and of the
    /// materials and valuables.
    cargo_credits: f32,
    clamp: &'a Clamp,
    salvage: &'a Salvage,
    /// Where the enemies are that it sees or remembers.
    enemies: Vec<Vec2>,
    /// The enemy it would fight ([`target_enemy`]).
    enemy: Option<Entity>,
    /// The machines it set up.
    machines: &'a [OwnMachine],
    /// Where one of its machines raised the alarm lately.
    alarm: Option<Vec2>,
    /// What it gave up on for now.
    given_up: &'a [GivenUp],
    /// Where it found no room for a machine lately: grows as it looks for some.
    no_room: RefCell<Vec<NoRoom>>,
    /// The stronger rival it fled lately.
    fled_rival: Option<FledRival>,
    /// The sentries it knows of.
    sentries: &'a [KnownSentry],
    /// The enemies it saw, lost or heard lately.
    suspicions: &'a [Suspicion],
    /// Whether it just did something that exposes it.
    exposed: bool,
    /// The nearest noise since it last thought that is worth looking into.
    heard: Option<Noise>,
    /// Where it has looked already in the search it is on.
    searched: &'a [Vec2],
}

impl Situation<'_> {
    /// Whether a sentry the pilot knows of covers `spot`, or will while the pilot is there.
    fn is_covered(&self, world: &GoalWorld, spot: Vec2) -> bool {
        self.sentries.iter().any(|sentry| {
            sentry.reaches(
                &world.sentry_config,
                *world.tick,
                spot,
                world.config.errand_secs,
            )
        })
    }

    /// Whether `rock` can be drilled out of the sentries' reach.
    fn has_safe_surface(&self, world: &GoalWorld, rock: Entity) -> bool {
        world
            .rocks
            .get(rock)
            .is_ok_and(|(_, position, _, rotation, section)| {
                safe_surface(
                    section,
                    Isometry2d::new(position.0, Rot2::from(*rotation)),
                    self.here,
                    self.sentries,
                    |surface| self.is_clear_of_machines(world, surface.point),
                    &world.config,
                    &world.sentry_config,
                    *world.tick,
                )
                .is_some()
            })
    }

    /// Whether no machine it set up or sees stands so near `spot` that it would be in the way.
    fn is_clear_of_machines(&self, world: &GoalWorld, spot: Vec2) -> bool {
        world.machines.iter().all(|(entity, machine, position)| {
            position.0.distance(spot) >= operation::machine_spacing(machine.kind)
                || !self.sight.visible.contains(&entity)
                    && !self.machines.iter().any(|own| own.machine == entity)
        })
    }

    /// Whether it knows of an enemy so near `spot` that work there would be dangerous.
    fn has_enemy_near(&self, world: &GoalWorld, spot: Vec2) -> bool {
        self.enemies
            .iter()
            .any(|enemy| enemy.distance(spot) <= world.config.danger_range)
    }

    /// Whether an enemy at `watcher` can't see the pilot, as far as it can tell.
    fn is_hidden_from(&self, world: &GoalWorld, watcher: Vec2) -> bool {
        !world.hiding.could_see(watcher, self.here, self.exposed)
    }

    fn enemy_in_sight(&self, world: &GoalWorld) -> bool {
        self.sight.visible.iter().any(|&e| world.ships.contains(e))
    }

    fn gave_up_on(&self, target: Entity) -> bool {
        self.given_up
            .iter()
            .any(|given_up| given_up.target == target)
    }

    /// Whether `spot` is so close to where the pilot fled a stronger rival lately that it
    /// would have to flee it there again.
    fn is_near_fled_rival(&self, world: &GoalWorld, spot: Vec2) -> bool {
        self.fled_rival.is_some_and(|fled| {
            fled.position.distance(spot) <= rival_range(self.leanings, &world.config)
        })
    }
}

pub(crate) fn choose_goals(
    world: GoalWorld,
    mut rng: ResMut<SimRng>,
    mut alarms: MessageReader<MachineAlarm>,
    mut pilots: Query<
        (
            (Entity, &Name),
            &mut AiPilot,
            &Position,
            (&Hold, &CanisterMounts, &Clamp, &Salvage),
            &Weapons,
            (&Sight, &Survey),
            (&Shield, &Health, &ItemUse, &Exposure),
            &Fitting,
            Has<StationaryFighter>,
        ),
        Without<ShipInactive>,
    >,
) {
    let (tick, config) = (world.tick.0, &world.config);
    for alarm in alarms.read() {
        for ((_, name), mut pilot, ..) in &mut pilots {
            if *name == alarm.owner {
                pilot.alarm = Some(Alarm {
                    kind: alarm.kind,
                    tick,
                });
            }
        }
    }
    for (
        (ship, name),
        mut pilot,
        position,
        (hold, mounts, clamp, salvage),
        weapons,
        (sight, survey),
        (shield, health, item_use, exposure),
        fitting,
        stationary,
    ) in &mut pilots
    {
        if tick < pilot.next_think_tick {
            continue;
        }
        pilot.next_think_tick = tick + config.think_interval_ticks as u64;
        pilot.aim_error = rng.random_range(-config.aim_error..=config.aim_error);
        pilot.dodge_reaction_ticks = rng.random_range(
            config.shortest_dodge_reaction_ticks..=config.longest_dodge_reaction_ticks,
        );
        let here = position.0;
        let leanings = config.leanings(pilot.temperament);
        pilot.given_up.retain(|given_up| tick < given_up.until_tick);
        pilot.fled_rival = pilot.fled_rival.filter(|fled| tick < fled.until_tick);
        remember_sentries(
            &mut pilot.sentries,
            name,
            sight,
            &world.sentries,
            *world.tick,
            config.sentry_memory_ticks,
        );
        let arsenal = Arsenal::of(weapons, hold, &world.weapon_configs);
        update_foes(
            &mut pilot.foes,
            name,
            sight,
            &world.grudges,
            |ship| world.ship_names.get(ship).ok(),
            *world.tick,
            config,
            world.sentry_config.grudge_ticks,
        );
        let judgement = Judgement {
            stance: leanings.stance,
            foes: &pilot.foes.clone(),
        };
        // Before it forgets the one that is gone.
        let alarm = pilot
            .alarm
            .filter(|alarm| tick < alarm.tick + config.alarm_ticks as u64)
            .and_then(|alarm| {
                operation::place_of_alarm(&pilot.machines, alarm.kind, sight, &world)
            });
        operation::update_machines(&mut pilot.machines, name, here, sight, survey, &world);
        // A peaceful one goes about its business.
        let heard = match leanings.stance {
            Stance::Hostile => noise_heard(ship, name, here, sight, &world),
            Stance::Peaceful => None,
        };
        let enemies = known_enemies(sight, judgement, &world);
        update_suspicions(
            &mut pilot.suspicions,
            enemies
                .iter()
                .copied()
                .chain(heard.map(|noise| noise.position)),
            *world.tick,
            config,
        );
        // It waited for that one long enough.
        if let AiGoal::Ambush {
            prey, until_tick, ..
        } = pilot.goal
            && tick >= until_tick
        {
            pilot.given_up.push(GivenUp {
                target: prey,
                until_tick: tick + config.given_up_ticks as u64,
            });
        }
        if let AiGoal::Search { point, .. } = pilot.goal
            && has_looked_at(here, point, &world)
            && !pilot.searched.contains(&point)
        {
            pilot.searched.push(point);
        }
        let (thrust_left, forward_left, can_clamp) =
            world
                .outputs
                .get(ship)
                .map_or((1.0, 1.0, true), |(stats, output)| {
                    let forward = output.forward.force / stats.whole.forward.force.max(1e-6);
                    (
                        output.thrust_left(&stats.whole),
                        forward.min(1.0),
                        output.can_strafe(&stats.whole),
                    )
                });
        let mut no_room = std::mem::take(&mut pilot.no_room);
        no_room.retain(|no_room| tick < no_room.until_tick);
        let situation = Situation {
            ship,
            name,
            leanings,
            judgement,
            goal: pilot.goal,
            here,
            hold,
            mounts,
            sight,
            survey,
            shield,
            health,
            item_use,
            thrust_left,
            forward_left,
            can_clamp,
            fitting,
            stationary,
            sense: LootSense {
                hold,
                weapons,
                hold_config: &world.hold_config,
                inventory_config: &world.inventory_config,
                gear_worth: config.gear_worth,
            },
            arsenal,
            fill: fill_without_machines(hold, &world.hold_config),
            evacuate_fill: config.evacuate_fill * leanings.evacuate_fill,
            substance_room: hold.room_for_substances(&world.hold_config),
            cargo_credits: cargo_credits(hold, mounts),
            clamp,
            salvage,
            enemies,
            enemy: target_enemy(here, sight, arsenal, leanings, judgement, &world),
            machines: &pilot.machines,
            alarm,
            given_up: &pilot.given_up,
            no_room: RefCell::new(no_room),
            fled_rival: pilot.fled_rival,
            sentries: &pilot.sentries,
            suspicions: &pilot.suspicions,
            exposed: tick < exposure.until_tick,
            heard,
            searched: &pilot.searched,
        };
        let way_out = extraction::way_out(&situation, &world);
        let spare_secs = extraction::spare_secs(&situation, &world, way_out);
        let under_charge = situation.enemy.is_some_and(|enemy| {
            world.ships.get(enemy).is_ok_and(|(_, weapons, ..)| {
                is_charging(weapons.active(), *world.tick, pilot.dodge_reaction_ticks)
            })
        });
        let goal = shoot_seeker(&situation, &world)
            .or_else(|| shoot_scout(&situation, &world))
            .or_else(|| shoot_grappler(&situation, &world))
            .or_else(|| flee(&situation, &world))
            .or_else(|| take_cover(&situation, &world))
            .or_else(|| ambush::ambush(&situation, &world, spare_secs))
            .or_else(|| engage(&situation, &world))
            .or_else(|| answer_alarm(&situation, &world))
            .or_else(|| operation::fetch_before_leaving(&situation, &world, spare_secs))
            .or_else(|| operation::pack_before_leaving(&situation, &world, spare_secs))
            .or_else(|| extraction::leave(&situation, &world, way_out, spare_secs))
            .or_else(|| shoot_scavenger(&situation, &world))
            .or_else(|| search(&situation, &world))
            .or_else(|| operation::complete(&situation, &world, spare_secs))
            .or_else(|| extraction::stash(&situation, &world, way_out))
            .or_else(|| jobs::best_job(&situation, &world, spare_secs))
            .or_else(|| operation::guard(&situation, &world))
            .or_else(|| extraction::leave_with_precious_cargo(&situation, &world, way_out))
            .unwrap_or_else(|| wander(&situation, &world, &mut rng));
        pilot.no_room = situation.no_room.into_inner();
        // The reaction time holds for the items it fights and flees with, too.
        if goal.fights() && !pilot.goal.fights() {
            pilot.next_launch_tick = pilot
                .next_launch_tick
                .max(tick + config.reaction_ticks as u64);
        }
        let same_search = match (goal, pilot.goal) {
            (AiGoal::Search { lead, .. }, AiGoal::Search { lead: before, .. }) => lead == before,
            _ => false,
        };
        if !same_search {
            pilot.searched.clear();
        }
        if !goal.same_as(pilot.goal) {
            pilot.progress = Progress::new(here, tick);
        }
        pilot.fled_rival = remember_fled_rival(pilot.fled_rival, goal, sight, &world);
        pilot.goal = goal;
        pilot
            .weave
            .advance(*world.tick, under_charge, config, &mut rng);
    }
}

/// The rival a pilot keeps away from, now that it chose `goal`: the stronger one it flees,
/// where it sees it, until it takes it on after all. The Guards don't stay in one place, so
/// they don't count.
fn remember_fled_rival(
    fled: Option<FledRival>,
    goal: AiGoal,
    sight: &Sight,
    world: &GoalWorld,
) -> Option<FledRival> {
    if let AiGoal::Flee {
        threat,
        reason: FleeReason::Outmatched,
        ..
    } = goal
        && sight.visible.contains(&threat)
        && let Ok((position, .., None)) = world.ships.get(threat)
    {
        return Some(FledRival {
            rival: threat,
            position: position.0,
            until_tick: world.tick.0 + world.config.given_up_ticks as u64,
        });
    }
    fled.filter(|fled| !matches!(goal, AiGoal::Engage { enemy, .. } if enemy == fled.rival))
}

/// How close (m) a rival has to be for a pilot of these `leanings` to fight or flee it.
fn rival_range(leanings: &Leanings, config: &AiConfig) -> f32 {
    config.engage_range * leanings.engage_range
}

/// The nearest of `candidates` to `here`, with its distance.
fn nearest(here: Vec2, candidates: impl Iterator<Item = (Entity, Vec2)>) -> Option<(Entity, f32)> {
    candidates
        .map(|(entity, p)| (entity, p.distance(here)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// How full `hold` is (0..1) with what the pilot collects. Machines are heavy, and counted
/// in, they would send the pilot home with that many substances less.
fn fill_without_machines(hold: &Hold, config: &HoldConfig) -> f32 {
    let machines_grams: u32 = RigKind::ALL
        .into_iter()
        .map(RigKind::item)
        .chain([ItemKind::CanisterDepot, ItemKind::SentryKit])
        .map(|item| hold.count(item) * config.grams(Thing::Item(item)))
        .sum();
    let load = hold.load_grams(config).saturating_sub(machines_grams);
    (load as f32 / hold.capacity_grams().max(1) as f32).min(1.0)
}

/// Credits of the substances, materials and valuables in `hold` and of the canisters on `mounts`.
fn cargo_credits(hold: &Hold, mounts: &CanisterMounts) -> f32 {
    let mounted: u32 = mounts
        .mounted()
        .map(|(_, canister)| canister.substances.credits())
        .sum();
    let valuables: u32 = hold.valuables().iter().map(|kind| kind.credits()).sum();
    (hold.substances().credits() + hold.materials().credits() + valuables + mounted) as f32
}

/// Where the enemies in sight are, and where it expects those it lost sight of.
fn known_enemies(sight: &Sight, judgement: Judgement, world: &GoalWorld) -> Vec<Vec2> {
    let is_enemy = |ship| {
        let is_guard = matches!(world.ships.get(ship), Ok((.., Some(_))));
        is_guard || judgement.is_enemy(ship)
    };
    let seen = sight
        .visible
        .iter()
        .filter(|&&ship| is_enemy(ship))
        .filter_map(|&e| world.ships.get(e).ok())
        .map(|(position, ..)| position.0);
    let remembered = sight
        .contacts
        .iter()
        .filter(|contact| is_enemy(contact.ship))
        .map(|contact| contact.search_point(&world.light_config));
    seen.chain(remembered).collect()
}

/// Of the enemies in reach, the weakest: the one our weapon breaks soonest, so a pilot
/// finishes the one whose shield it broke rather than turning to the next. Between
/// equals, the nearest.
fn target_enemy(
    here: Vec2,
    sight: &Sight,
    arsenal: Arsenal,
    leanings: &Leanings,
    judgement: Judgement,
    world: &GoalWorld,
) -> Option<Entity> {
    sight
        .visible
        .iter()
        .filter_map(|&e| {
            let (p, _, enemy_shield, enemy_health, guard) = world.ships.get(e).ok()?;
            let reach = match guard {
                // Seldom anything to gain from those, and they come in squads.
                Some(_) => world.config.engage_range,
                None if judgement.is_enemy(e) => rival_range(leanings, &world.config),
                None => return None,
            };
            let distance = p.0.distance(here);
            if distance > reach {
                return None;
            }
            let break_secs = time_to_break(
                &world.weapon_configs,
                arsenal,
                enemy_shield.charge,
                enemy_health.current,
            );
            Some((e, distance, break_secs))
        })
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

/// When to open fire on `drone`: the reaction time after it first went for it.
fn drone_fire_from_tick(situation: &Situation, world: &GoalWorld, drone: Entity) -> u64 {
    if let AiGoal::ShootDrone {
        drone: shooting,
        fire_from_tick,
    } = situation.goal
        && shooting == drone
    {
        fire_from_tick
    } else {
        world.tick.0 + world.config.reaction_ticks as u64
    }
}

/// A grappler that holds the ship, or, with no enemy in sight, one that comes for it: it
/// closes in faster than a ship gets away, but two or three hits do for it.
fn shoot_grappler(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let ship = situation.ship;
    let threat = |entity: Entity| {
        let (grappler, position) = world.grapplers.get(entity).ok()?;
        match *grappler {
            Grappler::Reeling { target } if target == ship => Some(-1.0),
            Grappler::Approaching { target }
                if target == ship && !situation.enemy_in_sight(world) =>
            {
                Some(position.0.distance(situation.here))
                    .filter(|&distance| distance <= world.config.grappler_range)
            }
            Grappler::Drifting
            | Grappler::Searching { .. }
            | Grappler::Approaching { .. }
            | Grappler::Reeling { .. }
            | Grappler::Retreating { .. } => None,
        }
    };
    let (drone, _) = situation
        .sight
        .visible
        .iter()
        .filter_map(|&entity| Some((entity, threat(entity)?)))
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    Some(AiGoal::ShootDrone {
        drone,
        fire_from_tick: drone_fire_from_tick(situation, world, drone),
    })
}

/// A scavenger in sight that tows substances away, while there is room for them and the hold
/// isn't full enough to leave: shot down, it drops them. It is soon home, so this comes before
/// looking into a noise, which is often its beam's.
fn shoot_scavenger(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    if situation.enemy_in_sight(world) || situation.fill >= situation.evacuate_fill {
        return None;
    }
    let (drone, _) = nearest(
        situation.here,
        situation.sight.visible.iter().filter_map(|&entity| {
            let (tug, position) = world.tugs.get(entity).ok()?;
            let loot = match tug.kind {
                TugKind::Scavenger => tug.task.load()?,
                // A rival's, not a thief.
                TugKind::MachineCollector { .. } | TugKind::ShipCollector { .. } => return None,
            };
            // Of what loose things there are, scavengers take only substances.
            let worth_having = world
                .pickups
                .get(loot)
                .is_ok_and(|(.., pickup)| pickup.fits(situation.hold, &world.hold_config));
            (worth_having && !situation.is_covered(world, position.0))
                .then_some((entity, position.0))
        }),
    )
    .filter(|(_, distance)| *distance <= world.config.collect_range)?;
    Some(AiGoal::ShootDrone {
        drone,
        fire_from_tick: drone_fire_from_tick(situation, world, drone),
    })
}

/// Flee an enemy that would win the fight, until the odds have clearly turned or, once it is
/// out of sight, for `flee_ticks` more. Also break off a fight that drags on with a hold full
/// enough to evacuate, for `flee_ticks`.
fn flee(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let (tick, config) = (world.tick.0, &world.config);
    let flee_from = |threat, reason, until_tick| {
        let threat_position = world
            .ships
            .get(threat)
            .map_or(situation.here, |(p, ..)| p.0);
        // Where it can't be seen, it holds still rather than run on.
        let hide_at = if !situation.stationary
            && situation.here.distance(threat_position) > config.cornered_range
            && situation.is_hidden_from(world, threat_position)
        {
            situation.here
        } else {
            hiding_spot(situation.here, threat_position, world)
        };
        AiGoal::Flee {
            threat,
            reason,
            hide_at,
            until_tick,
        }
    };
    let for_a_while = tick + config.flee_ticks as u64;
    if let AiGoal::Flee {
        threat,
        reason,
        hide_at,
        until_tick,
    } = situation.goal
    {
        let threat_near = situation.sight.visible.contains(&threat)
            && world
                .ships
                .get(threat)
                .is_ok_and(|(p, ..)| p.0.distance(situation.here) <= config.engage_range);
        let chaser = if threat_near {
            Some(threat)
        } else {
            situation.enemy
        };
        return match (chaser, reason) {
            (Some(chaser), FleeReason::Outmatched) => (situation.stationary
                || outmatched(situation, world, chaser, config.rally_margin))
            .then(|| flee_from(chaser, reason, for_a_while)),
            (Some(chaser), FleeReason::Stalemate) => {
                if outmatched(situation, world, chaser, 1.0) {
                    Some(flee_from(chaser, FleeReason::Outmatched, for_a_while))
                } else {
                    (tick < until_tick).then(|| flee_from(chaser, reason, until_tick))
                }
            }
            // Keep hiding for a while once it is out of sight.
            (None, _) if situation.stationary => (tick < until_tick).then_some(situation.goal),
            (None, _) => hide(situation, world, threat, reason, hide_at, until_tick),
        };
    }
    let enemy = situation.enemy?;
    if outmatched(situation, world, enemy, 1.0) {
        return Some(flee_from(enemy, FleeReason::Outmatched, for_a_while));
    }
    let drags_on = if let AiGoal::Engage {
        enemy: engaged,
        fire_from_tick,
        ..
    } = situation.goal
    {
        engaged == enemy
            && tick >= fire_from_tick + situation.leanings.patient_ticks(config.stalemate_ticks)
    } else {
        false
    };
    (drags_on && situation.fill >= situation.evacuate_fill && !situation.stationary)
        .then(|| flee_from(enemy, FleeReason::Stalemate, for_a_while))
}

/// Out of its sight, flee on until `until_tick`, or hold still once in the dark where no
/// enemy it minds could see it, and then for longer while one is close: a ship that moves off
/// under the nose of its hunter is found.
fn hide(
    situation: &Situation,
    world: &GoalWorld,
    threat: Entity,
    reason: FleeReason,
    hide_at: Vec2,
    until_tick: u64,
) -> Option<AiGoal> {
    let (tick, config, here) = (world.tick.0, &world.config, situation.here);
    let hidden = world.hiding.is_dark(here)
        && world
            .hiding
            .is_hidden_from_all(situation.suspicions, here, situation.exposed);
    let hunted = situation
        .suspicions
        .iter()
        .any(|suspicion| suspicion.position.distance(here) <= config.hunted_range);
    let hide_until = if hidden && hunted {
        until_tick + config.hold_still_ticks as u64
    } else {
        until_tick
    };
    (tick < hide_until).then_some(AiGoal::Flee {
        threat,
        reason,
        hide_at: if hidden { here } else { hide_at },
        until_tick,
    })
}

/// In a fight, with the shield broken and a charge to restore it, get behind a near rock.
/// The charge is used on the way (`items::use_items`), so the shield is back sooner; behind
/// the rock the pilot uses the others it has room for, then comes back.
fn take_cover(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let (tick, config) = (world.tick.0, &world.config);
    if situation.stationary {
        return None;
    }
    let restoring = match situation.item_use {
        ItemUse::Using { kind, .. } => *kind == ItemKind::ShieldCharge,
        ItemUse::Idle => false,
    };
    let charges = situation.hold.count(ItemKind::ShieldCharge);
    let spot = |enemy| {
        let (enemy_position, ..) = world.ships.get(enemy).ok()?;
        spot_behind_rock(
            situation.here,
            enemy_position.0,
            world.hiding.cover(),
            config,
        )
        .filter(|spot| spot.distance(situation.here) <= config.cover_range)
    };
    if let AiGoal::TakeCover {
        enemy,
        fire_from_tick,
        hide_at,
        until_tick,
    } = situation.goal
    {
        let more_to_use =
            charges > 0 && tops_up(situation.shield, world.item_config.shield_charge_amount);
        if tick >= until_tick || !(restoring || more_to_use) {
            return None;
        }
        let sees_enemy = situation.sight.visible.contains(&enemy);
        return Some(AiGoal::TakeCover {
            enemy,
            // Seeing it again takes the reaction time again.
            fire_from_tick: if sees_enemy {
                fire_from_tick
            } else {
                tick + config.reaction_ticks as u64
            },
            hide_at: if sees_enemy {
                spot(enemy).unwrap_or(hide_at)
            } else {
                hide_at
            },
            until_tick,
        });
    }
    let AiGoal::Engage {
        enemy,
        fire_from_tick,
        ..
    } = situation.goal
    else {
        return None;
    };
    let needs_cover = situation.enemy == Some(enemy)
        && situation.shield.is_broken()
        && (restoring || charges > 0);
    if !needs_cover {
        return None;
    }
    Some(AiGoal::TakeCover {
        enemy,
        fire_from_tick,
        hide_at: spot(enemy)?,
        until_tick: tick + config.cover_ticks as u64,
    })
}

/// Whether `shield` has room for all a shield charge restores (`amount`).
pub(super) fn tops_up(shield: &Shield, amount: f32) -> bool {
    shield.charge + amount <= shield.max
}

/// Whether `enemy` would win a fight against the pilot. The Guards fight together, so the
/// ones in sight count as one enemy. The more substances it carries, the more
/// there is to lose: the better the odds it takes to fight. Rockets and other gear are no
/// reason to run. Better gear makes a pilot bolder: the worse the odds
/// it takes. `margin` asks for that much better odds still.
fn outmatched(situation: &Situation, world: &GoalWorld, enemy: Entity, margin: f32) -> bool {
    let Ok((.., guard)) = world.ships.get(enemy) else {
        return false;
    };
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
    let win_secs: f32 = enemies
        .iter()
        .map(|(_, _, enemy_shield, enemy_health, _)| {
            time_to_break(
                &world.weapon_configs,
                situation.arsenal,
                enemy_shield.charge,
                enemy_health.current,
            )
        })
        .sum();
    survive_secs(situation, world, &enemies) < win_secs * margin * caution(situation, world)
}

/// How many times as long as a fight takes the pilot wants to last in it.
fn caution(situation: &Situation, world: &GoalWorld) -> f32 {
    let config = &world.config;
    let cargo = situation.hold.substance_share(&world.hold_config);
    config.flee_odds
        * situation.leanings.flee_odds
        * (1.0 + config.cargo_caution * cargo)
        * (1.0 + config.crippled_caution * (1.0 - situation.thrust_left))
        / (1.0 + config.gear_boldness * gear_grade(situation.fitting.spine()) as f32)
}

/// How long (s) the pilot lasts under the fire of `enemies` at their sustained rates, its
/// shield charges counted in.
fn survive_secs(situation: &Situation, world: &GoalWorld, enemies: &[EnemyShip]) -> f32 {
    let shield = situation.shield;
    let shield_charges = situation.hold.count(ItemKind::ShieldCharge) as f32
        * world.item_config.shield_charge_amount.min(shield.max);
    let enemy_rate = |surface| {
        enemies
            .iter()
            .map(|(_, enemy_weapons, .., guard)| {
                threat_rate(&world.weapon_configs, enemy_weapons.fitted(), surface)
                    * firepower(*guard)
            })
            .sum::<f32>()
            .max(1e-3)
    };
    (shield.charge + shield_charges).max(0.0) / enemy_rate(HitSurface::Shield)
        + situation.health.current.max(0.0) / enemy_rate(HitSurface::Hull)
}

/// Fight the enemy it would, holding fire for the reaction time from when it first went for
/// it.
fn engage(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let enemy = situation.enemy?;
    let fire_from_tick = if let AiGoal::Engage {
        enemy: engaged,
        fire_from_tick,
        ..
    }
    | AiGoal::TakeCover {
        enemy: engaged,
        fire_from_tick,
        ..
    } = situation.goal
        && engaged == enemy
    {
        fire_from_tick
    } else if let AiGoal::Ambush {
        prey,
        fire_from_tick,
        ..
    } = situation.goal
        && prey == enemy
    {
        // It had time to aim: a full burst right away.
        fire_from_tick.max(world.tick.0)
    } else {
        world.tick.0 + world.config.reaction_ticks as u64
    };
    Some(AiGoal::Engage {
        enemy,
        fire_from_tick,
        finish: finish::finish(situation, world, enemy),
    })
}

/// An alarm of one of its machines: to look for the trouble there, whatever it was at. Once it
/// sees who does it, it fights or flees them. Not on its way out, nor where it just fled a
/// stronger rival.
fn answer_alarm(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let leaving = matches!(
        situation.goal,
        AiGoal::CallTransport { .. } | AiGoal::Evacuate { .. }
    );
    let post = situation
        .alarm
        .filter(|&place| !leaving && !situation.is_near_fled_rival(world, place))?;
    Some(AiGoal::Guard { post })
}

/// The nearest noise since the pilot last thought whose source it can't see. Its own decoys
/// and machines are loud too, but nothing to look for.
fn noise_heard(
    ship: Entity,
    name: &Name,
    here: Vec2,
    sight: &Sight,
    world: &GoalWorld,
) -> Option<Noise> {
    let tick = world.tick.0;
    let since = tick.saturating_sub(world.config.think_interval_ticks as u64);
    world
        .noises
        .heard_where(ship, here, sight, since..tick, |source| {
            let own_decoy = world
                .decoys
                .get(source)
                .is_ok_and(|decoy| decoy.owner == ship);
            !own_decoy && !operation::is_own(name, world, source)
        })
        .copied()
}

/// Whether a searching pilot at `here` has had its light on `point`, or got there.
fn has_looked_at(here: Vec2, point: Vec2, world: &GoalWorld) -> bool {
    /// Its headlight shows a ship this far (m) away as in daylight.
    const LIT_UP: f32 = 15.0;
    let distance = point.distance(here);
    distance <= 5.0 || distance <= LIT_UP && !world.hiding.blocked(here, point)
}

/// Look for the enemy we fought where we lost it, or, while looking, where a probe pinged a
/// ship, otherwise where we heard something we can't see since we last thought (unless work is
/// under way, or it comes from around a stronger rival we fled), then in the hiding places
/// around, until time or places run out.
fn search(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    let (tick, config) = (world.tick.0, &world.config);
    let heard = situation
        .heard
        .filter(|noise| {
            !jobs::work_begun(situation) && !situation.is_near_fled_rival(world, noise.position)
        })
        .map(|noise| AiGoal::Search {
            lead: noise.position,
            heading: Vec2::ZERO,
            point: noise.position,
            until_tick: tick + situation.leanings.patient_ticks(config.noise_search_ticks),
        });
    if let AiGoal::Engage { enemy, .. } | AiGoal::TakeCover { enemy, .. } = situation.goal {
        let lost = situation
            .sight
            .contact(enemy)
            .map(|contact| search_for(contact, situation, world));
        return lost.or(heard);
    }
    if let AiGoal::Search {
        lead,
        heading,
        point,
        until_tick,
    } = situation.goal
        && tick < until_tick
    {
        let look_on = || {
            if !situation.searched.contains(&point) {
                return situation.goal;
            }
            let next = world.hiding.next_place_to_search(
                situation.here,
                lead,
                heading,
                situation.searched,
            );
            AiGoal::Search {
                lead,
                heading,
                point: next.unwrap_or(point),
                until_tick: match next {
                    Some(_) => until_tick,
                    // Nowhere left: a last look round.
                    None => until_tick.min(tick + config.last_look_ticks as u64),
                },
            }
        };
        return tracked(situation, world)
            .or(heard)
            .or_else(|| Some(look_on()));
    }
    heard
}

/// Look for a ship the pilot lost or a probe tracks, first where it should be by now.
fn search_for(contact: &Contact, situation: &Situation, world: &GoalWorld) -> AiGoal {
    let point = contact.search_point(&world.light_config);
    AiGoal::Search {
        lead: point,
        heading: contact.velocity,
        point,
        until_tick: world.tick.0 + situation.leanings.patient_ticks(world.config.search_ticks),
    }
}

/// Search where the nearest ship (or what passes for one) is that its probes track.
fn tracked(situation: &Situation, world: &GoalWorld) -> Option<AiGoal> {
    situation
        .sight
        .contacts
        .iter()
        .filter(|contact| contact.kind == ContactKind::Tracked)
        .min_by(|a, b| {
            let distance = |contact: &Contact| {
                contact
                    .search_point(&world.light_config)
                    .distance(situation.here)
            };
            distance(a).total_cmp(&distance(b))
        })
        .map(|contact| search_for(contact, situation, world))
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
        point = world.arena.random_point(ArenaPart::Field, 0.0, rng);
        if world
            .footprint
            .is_clear(point, world.config.megastructure_clearance)
        {
            break;
        }
    }
    AiGoal::Wander { point }
}

/// The weapons a pilot fights with, of the fitted one and its spares. Mostly one for both: the
/// one that wears a shield down fastest. An ion cannon does nothing past a shield, so with one
/// the pilot changes to the best of the others for that.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Arsenal {
    against_shield: WeaponKind,
    against_hull: WeaponKind,
}

impl Arsenal {
    pub(super) fn of(weapons: &Weapons, hold: &Hold, configs: &WeaponConfigs) -> Self {
        let rate = |kind| configs.sustained_damage_rate(kind, HitSurface::Shield);
        // The fitted one on a tie.
        let best = |kinds: &mut dyn Iterator<Item = WeaponKind>| {
            kinds.reduce(
                |best, kind| {
                    if rate(kind) > rate(best) { kind } else { best }
                },
            )
        };
        let aboard = || std::iter::once(weapons.fitted()).chain(hold.weapons().iter().copied());
        let against_shield = best(&mut aboard()).unwrap_or(weapons.fitted());
        let against_hull = match against_shield {
            WeaponKind::IonCannon => {
                best(&mut aboard().filter(|&kind| hurts_hulls(kind))).unwrap_or(against_shield)
            }
            WeaponKind::MiningLaser
            | WeaponKind::Cannon
            | WeaponKind::ChargeCannon
            | WeaponKind::GrenadeLauncher => against_shield,
        };
        Self {
            against_shield,
            against_hull,
        }
    }

    fn against(self, surface: HitSurface) -> WeaponKind {
        match surface {
            HitSurface::Shield => self.against_shield,
            HitSurface::Hull | HitSurface::Rock => self.against_hull,
        }
    }

    /// The weapon to fight something with that has `shield` charge left, with `fitted` in
    /// hand. It changes to the one for shields only if that breaks this one no sooner than
    /// the swap (`equip_secs`) takes: otherwise the shield is as good as down.
    pub(super) fn choose(
        self,
        shield: f32,
        fitted: WeaponKind,
        equip_secs: f32,
        configs: &WeaponConfigs,
    ) -> WeaponKind {
        let worth_a_swap =
            equip_secs * configs.sustained_damage_rate(self.against_shield, HitSurface::Shield);
        if shield > 0.0 && (fitted == self.against_shield || shield > worth_a_swap) {
            self.against_shield
        } else {
            self.against_hull
        }
    }
}

/// Whether a `kind` is of any use against what has no shield.
fn hurts_hulls(kind: WeaponKind) -> bool {
    match kind {
        WeaponKind::MiningLaser
        | WeaponKind::Cannon
        | WeaponKind::ChargeCannon
        | WeaponKind::GrenadeLauncher => true,
        WeaponKind::IonCannon => false,
    }
}

/// What damage per second to expect on a `surface` from an enemy with `weapon` fitted. One with
/// an ion cannon has something else aboard for hulls, a cannon at the least.
fn threat_rate(configs: &WeaponConfigs, weapon: WeaponKind, surface: HitSurface) -> f32 {
    let hurts = match surface {
        HitSurface::Shield => true,
        HitSurface::Hull | HitSurface::Rock => hurts_hulls(weapon),
    };
    let weapon = if hurts { weapon } else { WeaponKind::Cannon };
    configs.sustained_damage_rate(weapon, surface)
}

/// How long (s) a pilot with `arsenal` takes to break `shield` and then `hull` at its
/// sustained rates.
fn time_to_break(configs: &WeaponConfigs, arsenal: Arsenal, shield: f32, hull: f32) -> f32 {
    let rate = |weapon, surface| configs.sustained_damage_rate(weapon, surface).max(1e-3);
    shield.max(0.0) / rate(arsenal.against_shield, HitSurface::Shield)
        + hull.max(0.0) / rate(arsenal.against_hull, HitSurface::Hull)
}

/// Where a pilot at `here` hides from an enemy at `threat`: the nearest spot out of its
/// sight that lies farther from the threat than the pilot, behind a rock, a dark one even if it
/// is a little farther; otherwise straight away from it.
fn hiding_spot(here: Vec2, threat: Vec2, world: &GoalWorld) -> Vec2 {
    /// How much farther (m) it goes for a dark spot.
    const FOR_THE_DARK: f32 = 15.0;
    let config = &world.config;
    let distance = |spot: &Vec2| spot.distance(here);
    let behind_rock = spot_behind_rock(here, threat, world.hiding.cover(), config);
    let dark = world
        .hiding
        .dark_spots(here, config.hide_range)
        .into_iter()
        .filter(|spot| {
            spot.distance(threat) > here.distance(threat) && world.hiding.blocked(threat, *spot)
        })
        .min_by(|a, b| distance(a).total_cmp(&distance(b)));
    let nearest = match (dark, behind_rock) {
        (Some(dark), Some(behind)) if distance(&dark) > distance(&behind) + FOR_THE_DARK => {
            Some(behind)
        }
        (dark, behind) => dark.or(behind),
    };
    nearest.unwrap_or_else(|| run_from(here, threat, config.hide_range, &world.arena))
}

/// Where a pilot at `here` runs from an enemy at `threat` in the open, `range` (m) off:
/// straight away from it, or, where the arena's edge or a corner leaves too little room for
/// that, along the edge.
fn run_from(here: Vec2, threat: Vec2, range: f32, arena: &ArenaConfig) -> Vec2 {
    /// How far (m) off the edge it keeps.
    const EDGE_CLEARANCE: f32 = 20.0;
    let away = (here - threat).normalize_or(Vec2::X);
    [0.0, 45.0, -45.0, 90.0, -90.0]
        .map(|degrees| here + Rot2::degrees(degrees) * away * range)
        .map(|spot| arena.nearest_inside(ArenaPart::Whole, spot, EDGE_CLEARANCE))
        .into_iter()
        // Far from the enemy, but also a long way to run: a corner is no way out.
        .max_by(|a, b| {
            let gain = |spot: &Vec2| spot.distance(threat) + spot.distance(here);
            gain(a).total_cmp(&gain(b))
        })
        .unwrap_or(here)
}

/// The nearest spot behind a rock of `cover` (centre, radius), seen from `threat`, that lies
/// farther from it than a pilot at `here`.
fn spot_behind_rock(
    here: Vec2,
    threat: Vec2,
    cover: impl Iterator<Item = (Vec2, f32)>,
    config: &AiConfig,
) -> Option<Vec2> {
    let away = (here - threat).normalize_or(Vec2::X);
    let threat_distance = here.distance(threat);
    cover
        .filter(|(rock, _)| rock.distance(here) <= config.hide_range)
        .map(|(rock, radius)| {
            rock + (rock - threat).normalize_or(away) * (radius + config.hide_standoff)
        })
        .filter(|spot| spot.distance(threat) > threat_distance)
        .min_by(|a, b| a.distance(here).total_cmp(&b.distance(here)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pilot_runs_straight_away_but_along_the_edge_where_there_is_no_room() {
        let arena = ArenaConfig::default();
        let run = |here, threat| run_from(here, threat, 70.0, &arena);
        let spot = run(Vec2::ZERO, Vec2::new(-10.0, 0.0));
        assert!(spot.distance(Vec2::new(70.0, 0.0)) < 1e-3, "{spot}");
        // Pinned against a side, and in a corner.
        for here in [Vec2::new(245.0, 10.0), Vec2::new(240.0, 240.0)] {
            let threat = here - here.normalize() * 20.0;
            let spot = run(here, threat);
            assert!(arena.is_inside(ArenaPart::Whole, spot, 19.0), "{spot}");
            assert!(spot.distance(here) > 45.0, "stays put at {spot}");
            assert!(spot.distance(threat) > 30.0, "runs into it at {spot}");
        }
    }
}
