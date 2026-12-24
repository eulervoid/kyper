//! What a pilot does while nothing is urgent: of the jobs in reach (raiding, stealing,
//! banking canisters, collecting, salvaging, mining, setting and tending a rig) the one that pays best, in expected credits per
//! second, travel and the risk of losing it all to an enemy included.
//!
//! A pilot judges by what a player could know: what a sealed hatch holds is reckoned from its
//! table, not looked up. How rich a rock is shows, and a hidden vein is a bare rock to it
//! unless its own prospector found it.

use bevy::prelude::*;

use super::{GoalWorld, Situation, operation, thefts};
use crate::TICK_HZ;
use crate::ai::AiGoal;
use crate::clamp::Clamp;
use crate::crystal::CrystalKind;
use crate::drill::Drill;
use crate::fitting::Module;
use crate::hold::Thing;
use crate::pickup::Pickup;
use crate::salvage::{Derelict, HatchContents, Loot, Salvage, SpotState};
use crate::ship_end::ShipEnd;
use crate::weapon::HitSurface;

/// Something to earn credits with.
pub(super) struct Job {
    pub goal: AiGoal,
    /// Where it takes the pilot.
    pub site: Vec2,
    pub credits: f32,
    /// How long it takes (s), the way there included.
    pub secs: f32,
    /// How many times as much the pilot's temperament makes of it as of others that pay the
    /// same.
    pub appeal: f32,
}

impl Job {
    /// Expected credits per second: if an enemy gets the pilot, it earns nothing and loses
    /// the cargo it has, so the fuller the hold, the more a risk costs. The pilot's
    /// temperament makes some jobs count for more and a risk for less, or the other way round.
    pub(super) fn pay(&self, situation: &Situation, world: &GoalWorld) -> f32 {
        let leanings = situation.leanings;
        let risk = (risk(situation, world, self.site) + self.noise_risk(situation, world))
            * leanings.job_risk;
        let risk = risk.min(1.0);
        let gain = self.credits * (1.0 - risk) - situation.cargo_credits * risk;
        // Nothing is done in less than a second: a pilot has to aim, brake and turn.
        self.appeal * gain / self.secs.max(1.0)
    }

    /// The odds (0..1) that the job's noise draws an enemy the pilot minds. Work already
    /// begun has been heard.
    fn noise_risk(&self, situation: &Situation, world: &GoalWorld) -> f32 {
        if !self.is_loud() || self.goal == situation.goal && work_begun(situation) {
            return 0.0;
        }
        let config = &world.config;
        let nearest = situation
            .suspicions
            .iter()
            .map(|suspicion| suspicion.position.distance(self.site))
            .fold(f32::INFINITY, f32::min);
        config.loud_job_risk * (1.0 - nearest / config.loud_job_range).max(0.0)
    }

    /// Whether it takes the beam, the drill or the gun, which give the pilot away.
    fn is_loud(&self) -> bool {
        match self.goal {
            AiGoal::Raid { .. }
            | AiGoal::Bank { .. }
            | AiGoal::Salvage { .. }
            | AiGoal::Mine { .. }
            | AiGoal::SetMachine { .. }
            | AiGoal::TendRig { .. }
            | AiGoal::PackMachine { .. }
            | AiGoal::StealMachine { .. }
            | AiGoal::TakeCanister { .. } => true,
            AiGoal::Collect { .. }
            | AiGoal::Guard { .. }
            | AiGoal::Idle
            | AiGoal::ShootSeeker { .. }
            | AiGoal::ShootScout { .. }
            | AiGoal::ShootDrone { .. }
            | AiGoal::Flee { .. }
            | AiGoal::Engage { .. }
            | AiGoal::TakeCover { .. }
            | AiGoal::Ambush { .. }
            | AiGoal::Search { .. }
            | AiGoal::CallTransport { .. }
            | AiGoal::Evacuate { .. }
            | AiGoal::Stash { .. }
            | AiGoal::Wander { .. } => false,
        }
    }
}

/// The job that pays best and is done within `spare_secs`, when the pilot has to leave.
/// The one it is at counts `job_stickiness` times as much, so it only turns to a clearly
/// better one.
pub(super) fn best_job(
    situation: &Situation,
    world: &GoalWorld,
    spare_secs: f32,
) -> Option<AiGoal> {
    raids(situation, world)
        .chain(bank(situation, world))
        .chain(collections(situation, world))
        .chain(salvages(situation, world))
        .chain(operation::visits(situation, world))
        .chain(thefts::machines(situation, world))
        .chain(thefts::canisters(situation, world))
        .filter(|job| job.secs <= spare_secs)
        .chain(operation::first_rigs(situation, world, spare_secs))
        .chain(drilling(situation, world, spare_secs).map(|(_, job)| job))
        .filter(|job| is_open(job, situation, world))
        .map(|job| {
            let stickiness = if job.goal == situation.goal {
                world.config.job_stickiness
            } else {
                1.0
            };
            (job.goal, job.pay(situation, world) * stickiness)
        })
        .filter(|(_, pay)| *pay > 0.0)
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(goal, _)| goal)
}

/// How far off (m) a pilot goes for jobs that count `worth` times as much to it, if others go
/// `range` for them: farther for those it likes.
pub(super) fn reach(range: f32, worth: f32) -> f32 {
    range * worth.max(1.0)
}

/// Whether the pilot can take a job: it hasn't just given up on it, no sentry it knows of
/// covers the place where it would hold still for it, it didn't just flee a stronger rival
/// there, and it isn't too far from the operation it runs.
pub(super) fn is_open(job: &Job, situation: &Situation, world: &GoalWorld) -> bool {
    let gave_up = job
        .goal
        .errand()
        .is_some_and(|target| situation.gave_up_on(target));
    let covered = match job.goal {
        AiGoal::Mine { asteroid: rock } => !situation.has_safe_surface(world, rock),
        AiGoal::Collect { .. }
        | AiGoal::Salvage { .. }
        | AiGoal::TendRig { .. }
        | AiGoal::PackMachine { .. }
        | AiGoal::StealMachine { .. }
        | AiGoal::TakeCanister { .. } => situation.is_covered(world, job.site),
        AiGoal::Raid { .. } | AiGoal::Bank { .. } => false,
        // It chose a spot that none covers.
        AiGoal::SetMachine { .. } => false,
        AiGoal::Idle
        | AiGoal::Guard { .. }
        | AiGoal::ShootSeeker { .. }
        | AiGoal::ShootScout { .. }
        | AiGoal::ShootDrone { .. }
        | AiGoal::Flee { .. }
        | AiGoal::Engage { .. }
        | AiGoal::TakeCover { .. }
        | AiGoal::Ambush { .. }
        | AiGoal::Search { .. }
        | AiGoal::CallTransport { .. }
        | AiGoal::Evacuate { .. }
        | AiGoal::Stash { .. }
        | AiGoal::Wander { .. } => false,
    };
    // Transports are soon gone, with or without the pilot.
    let near_fled_rival = !matches!(job.goal, AiGoal::Raid { .. } | AiGoal::Bank { .. })
        && situation.is_near_fled_rival(world, job.site);
    // It keeps an eye on its operation.
    let strays = operation::runs_operation(situation)
        && operation::site(situation, world)
            .is_some_and(|site| site.distance(job.site) > world.config.guard_range);
    !gave_up && !covered && !near_fled_rival && !strays
}

/// Whether the pilot is clamped on and drilling, or has a hatch half open, for its goal: leaving
/// now would waste that.
pub(super) fn work_begun(situation: &Situation) -> bool {
    match situation.goal {
        AiGoal::Mine { asteroid } => rock_at_work(situation.clamp) == Some(asteroid),
        AiGoal::Salvage { body } => opening_hatch(situation, body),
        AiGoal::Idle
        | AiGoal::ShootSeeker { .. }
        | AiGoal::ShootScout { .. }
        | AiGoal::ShootDrone { .. }
        | AiGoal::Flee { .. }
        | AiGoal::Engage { .. }
        | AiGoal::TakeCover { .. }
        | AiGoal::Ambush { .. }
        | AiGoal::Search { .. }
        | AiGoal::CallTransport { .. }
        | AiGoal::Evacuate { .. }
        | AiGoal::Stash { .. }
        | AiGoal::SetMachine { .. }
        | AiGoal::TendRig { .. }
        | AiGoal::PackMachine { .. }
        | AiGoal::StealMachine { .. }
        | AiGoal::TakeCanister { .. }
        | AiGoal::Guard { .. }
        | AiGoal::Raid { .. }
        | AiGoal::Bank { .. }
        | AiGoal::Collect { .. }
        | AiGoal::Wander { .. } => false,
    }
}

fn opening_hatch(situation: &Situation, body: Entity) -> bool {
    situation
        .salvage
        .hatch()
        .is_some_and(|(working, _)| working == body)
}

/// The odds (0..1) that an enemy the pilot knows of gets it on its way to `site` or there:
/// certain right next to one, none `danger_range` away.
fn risk(situation: &Situation, world: &GoalWorld, site: Vec2) -> f32 {
    let here = situation.here;
    let via = world.routes.waypoint(here, site).unwrap_or(here);
    situation
        .enemies
        .iter()
        .map(|&enemy| {
            let distance = distance_to_leg(enemy, here, via).min(distance_to_leg(enemy, via, site));
            (1.0 - distance / world.config.danger_range).max(0.0)
        })
        .sum::<f32>()
        .min(1.0)
}

/// Distance from `point` to the straight leg from `from` to `to`.
fn distance_to_leg(point: Vec2, from: Vec2, to: Vec2) -> f32 {
    let leg = to - from;
    let along = (point - from).dot(leg) / leg.length_squared().max(1e-6);
    point.distance(from + leg * along.clamp(0.0, 1.0))
}

/// How long (s) the pilot takes to get within `standoff` (m) of `site`, at the speed it
/// approaches its jobs with (`flying`).
pub(super) fn approach_secs(
    situation: &Situation,
    world: &GoalWorld,
    site: Vec2,
    standoff: f32,
) -> f32 {
    let route = (world.routes.length(situation.here, site) - standoff).max(0.0);
    route / (world.config.cruise_speed * 0.6)
}

/// Rivals' transports with a load, which the pilot can shoot down before they leave the
/// arena: get there, then break the shield and hull at its best weapon's sustained rate,
/// then collect the spill.
fn raids(situation: &Situation, world: &GoalWorld) -> impl Iterator<Item = Job> {
    let config = &world.config;
    let damage_rate = |surface| {
        (world
            .weapon_configs
            .sustained_damage_rate(situation.arsenal.against(surface), surface)
            * config.raid_hit_fraction)
            .max(1e-3)
    };
    let (shield_rate, hull_rate) = (
        damage_rate(HitSurface::Shield),
        damage_rate(HitSurface::Hull),
    );
    world
        .transports
        .iter()
        .filter_map(move |(entity, transport, position, _, shield, health)| {
            let load = transport.load();
            if transport.caller == situation.ship
                || !situation.judgement.is_enemy(transport.caller)
                || load.is_empty()
                || position.0.distance(situation.here)
                    > reach(config.raid_range, situation.leanings.raiding)
            {
                return None;
            }
            let time_left = world.transport_config.time_left_under_fire(
                transport.state,
                position.0,
                shield,
                shield_rate,
                &world.arena,
                world.tick.0,
            )?;
            let approach = (position.0.distance(situation.here) - config.raid_standoff).max(0.0)
                / config.cruise_speed;
            let shooting = shield.charge.max(0.0) / shield_rate + health.current / hull_rate;
            let mut spill = load;
            let share = spill.take(situation.crystal_room);
            (approach + shooting <= time_left).then(|| Job {
                goal: AiGoal::Raid { transport: entity },
                site: position.0,
                credits: share.credits() as f32,
                secs: approach + shooting + config.spill_secs,
                appeal: situation.leanings.raiding,
            })
        })
}

/// What a pilot gets out of a rival it destroys.
pub(super) struct Spoils {
    pub credits: f32,
    /// How long (s) it takes to collect.
    pub secs: f32,
}

/// What destroying `rival` brings the pilot if it comes to `end`, by what anyone can see of the
/// ship: how far its cargo pods are filled (taken for common crystals; a ship without pods
/// doesn't show it), the gun on its turret and the canisters on its mounts, which come off
/// either way. Its modules are of no use to a pilot, but each has a hatch of the derelict to
/// open. A Guard shows only whether it has a data core aboard, by its light, and leaves no gun.
pub(super) fn spoils(
    situation: &Situation,
    world: &GoalWorld,
    rival: Entity,
    end: ShipEnd,
) -> Option<Spoils> {
    let (fitting, weapons, hold, mounts, is_guard) = world.ship_loads.get(rival).ok()?;
    let modules = fitting.spine().modules();
    // The fill strips on the pods show no more than this of the hold.
    let shown_fill = if modules.contains(&Module::CargoPod) {
        hold.fill(&world.hold_config)
    } else {
        0.0
    };
    let hold_units = hold.capacity_grams() / world.hold_config.crystal_grams.max(1);
    let units = shown_fill * hold_units as f32;
    let (share_left, secs) = match end {
        ShipEnd::Explosion => (
            world.ship_end_config.survival_chance,
            world.config.spill_secs,
        ),
        ShipEnd::Derelict => {
            let hatches = if is_guard {
                // The crystals, the scrap and the data core.
                3
            } else {
                // One for each module, one for the weapon and one for the crystals.
                modules.len() as u32 + 2
            };
            let ticks = hatches * world.salvage_config.ship_ticks;
            (1.0, ticks as f32 / TICK_HZ as f32)
        }
    };
    if is_guard {
        let cores = hold.valuables().iter();
        let cores: f32 = cores
            .map(|&core| situation.sense.gain_of(Thing::Valuable(core)))
            .sum();
        return Some(Spoils {
            credits: cores * share_left,
            secs,
        });
    }
    let crystals = situation.sense.gain_from(Loot::Crystals {
        kind: CrystalKind::Common,
        units: (units * share_left) as u32,
    });
    let weapon = situation.sense.gain_of(Thing::Weapon(weapons.fitted())) * share_left;
    let mounted = mounts.crystals().credits() as f32;
    Some(Spoils {
        credits: crystals + weapon + mounted,
        secs,
    })
}

/// Canisters near our transport, ours or anyone's, are as good as banked once towed there, as
/// far as they fit.
fn bank(situation: &Situation, world: &GoalWorld) -> impl Iterator<Item = Job> {
    let ours = world.transports.iter().find(|(_, transport, ..)| {
        transport.caller == situation.ship
            && transport.collects_canisters(world.tick.0, world.transport_config.container_capacity)
    });
    ours.into_iter().flat_map(
        move |(our_transport, transport, transport_position, rotation, ..)| {
            let room = transport.room(world.transport_config.container_capacity);
            world
                .canisters
                .iter()
                .filter_map(move |(entity, canister, position)| {
                    let tow = world.transport_config.distance_to_hull(
                        transport_position.0,
                        *rotation,
                        position.0,
                    );
                    let mut crystals = canister.crystals;
                    let fitting = crystals.take(room);
                    let may_take = situation
                        .judgement
                        .may_take(situation.name, &canister.custody);
                    (may_take && !fitting.is_empty() && tow <= world.config.bank_range).then(|| {
                        Job {
                            goal: AiGoal::Bank {
                                canister: entity,
                                transport: our_transport,
                            },
                            site: position.0,
                            credits: fitting.credits() as f32,
                            // Towed at half the cruise speed.
                            secs: approach_secs(situation, world, position.0, 0.0)
                                + tow / (world.config.cruise_speed * 0.5),
                            appeal: 1.0,
                        }
                    })
                })
        },
    )
}

/// Crystals while there is room, and whatever the pilot wants and can make room for.
fn collections(situation: &Situation, world: &GoalWorld) -> impl Iterator<Item = Job> {
    world
        .pickups
        .iter()
        .filter(|(_, position, _)| {
            position.0.distance(situation.here)
                <= reach(world.config.collect_range, situation.leanings.salvaging)
        })
        .filter_map(|(entity, position, pickup)| {
            let credits = match *pickup {
                Pickup::Crystals { kind, units } => {
                    situation.sense.gain_from(Loot::Crystals { kind, units })
                }
                Pickup::Item(_)
                | Pickup::Weapon(_)
                | Pickup::Module(_)
                | Pickup::DamagedPart(_)
                | Pickup::Valuable(_)
                | Pickup::Material(_) => situation.sense.gain_of(pickup.thing()?),
            };
            (credits > 0.0).then(|| Job {
                goal: AiGoal::Collect { pickup: entity },
                site: position.0,
                credits,
                secs: approach_secs(situation, world, position.0, 0.0),
                appeal: situation.leanings.salvaging,
            })
        })
}

/// Derelicts with hatches still to open, or open ones holding something the pilot wants.
fn salvages(situation: &Situation, world: &GoalWorld) -> impl Iterator<Item = Job> {
    let config = &world.config;
    world
        .derelicts
        .iter()
        .filter(|(.., position)| {
            position.0.distance(situation.here)
                <= reach(config.salvage_range, situation.leanings.salvaging)
        })
        .map(|(body, derelict, contents, position)| {
            let (credits, work) = hatches(situation, world, body, derelict, contents);
            let standoff = derelict.kind.bounding_radius(&world.modules) + config.salvage_standoff;
            Job {
                goal: AiGoal::Salvage { body },
                site: position.0,
                credits,
                secs: approach_secs(situation, world, position.0, standoff) + work,
                appeal: situation.leanings.salvaging,
            }
        })
}

/// What a derelict's hatches are worth to the pilot (credits) and how long (s) they take:
/// the sealed ones as its loot table has it on average, the open ones what they hold.
fn hatches(
    situation: &Situation,
    world: &GoalWorld,
    body: Entity,
    derelict: &Derelict,
    contents: &HatchContents,
) -> (f32, f32) {
    let salvage_config = &world.salvage_config;
    let sealed = derelict
        .spots
        .iter()
        .filter(|spot| spot.state == SpotState::Sealed)
        .count() as f32;
    let expected = situation
        .sense
        .expected_gain(salvage_config, &derelict.kind);
    let wanted: f32 = contents
        .0
        .iter()
        .flatten()
        .map(|&stowage| situation.sense.gain_from_hatch(stowage))
        .sum();
    let hatch_ticks =
        salvage_config.salvage_ticks(&derelict.kind, situation.fitting.spine().bow) as f32;
    // What is already done of the hatch it is opening.
    let done_ticks = match *situation.salvage {
        Salvage::Working {
            body: working,
            done_tick,
            ..
        } if working == body => {
            (hatch_ticks - done_tick.saturating_sub(world.tick.0) as f32).max(0.0)
        }
        Salvage::Working { .. } | Salvage::Idle => 0.0,
    };
    let secs = (sealed * hatch_ticks - done_ticks).max(0.0) / TICK_HZ as f32;
    (sealed * expected + wanted, secs)
}

/// The rock a pilot drills, or is about to as its arms grip it.
fn rock_at_work(clamp: &Clamp) -> Option<Entity> {
    match clamp {
        Clamp::Gripping { weld, .. }
        | Clamp::Clamped {
            weld,
            drill: Drill::Drilling { .. },
            ..
        } => Some(weld.base),
        Clamp::Open
        | Clamp::Approaching { .. }
        | Clamp::Clamped {
            drill: Drill::Idle | Drill::Retracting { .. },
            ..
        }
        | Clamp::Releasing { .. } => None,
    }
}

/// The rock that pays the pilot best to drill itself, leaving out `except`.
pub(super) fn best_rock_to_drill(
    situation: &Situation,
    world: &GoalWorld,
    spare_secs: f32,
    except: Option<Entity>,
) -> Option<Entity> {
    drilling(situation, world, spare_secs)
        .filter(|(rock, job)| Some(*rock) != except && is_open(job, situation, world))
        .map(|(rock, job)| (rock, job.pay(situation, world)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(rock, _)| rock)
}

/// Rocks to drill until the hold is full or the pilot has to leave, in `spare_secs`, each with
/// its rock. How fast goes by what the rock yields beside the rigs on it. The ones its own
/// rigs drill it leaves to them, unless there is enough for all. If its ship can't clamp on,
/// only the one it is on already.
fn drilling(
    situation: &Situation,
    world: &GoalWorld,
    spare_secs: f32,
) -> impl Iterator<Item = (Entity, Job)> {
    let (config, drill_config) = (&world.config, &world.drill_config);
    let clamped = rock_at_work(situation.clamp);
    world
        .known_deposits(situation.survey)
        .filter(move |(rock, position, _)| {
            (situation.can_clamp || clamped == Some(*rock))
                && position.distance(situation.here)
                    <= reach(config.mine_range, situation.leanings.mining)
        })
        .filter_map(move |(rock, position, deposit)| {
            let setup = if clamped == Some(rock) {
                0.0
            } else {
                approach_secs(situation, world, position, config.mining_standoff)
                    + config.drill_setup_secs
            };
            let own_rate = drill_config.rate(deposit.kind);
            let total_rate = own_rate + operation::rigs_rate(world, rock, deposit.kind);
            let own_rig_drills = situation
                .machines
                .iter()
                .any(|own| own.canisters_due.is_some() && own.rock == rock);
            if own_rig_drills && deposit.richness < total_rate {
                return None;
            }
            let rate = deposit.yield_to(own_rate, total_rate).max(1e-6);
            let units = (situation.crystal_room as f32).min((spare_secs - setup) * rate);
            let job = Job {
                goal: AiGoal::Mine { asteroid: rock },
                site: position,
                credits: units * deposit.kind.credits() as f32,
                secs: setup + units / rate,
                appeal: situation.leanings.mining,
            };
            (units >= 1.0).then_some((rock, job))
        })
}
