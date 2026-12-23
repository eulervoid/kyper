//! What a pilot does while nothing is urgent: of the jobs in reach (raiding, banking
//! canisters, collecting, salvaging, mining, setting and tending a rig) the one that pays best, in expected credits per
//! second, travel and the risk of losing it all to an enemy included.
//!
//! A pilot judges by what a player could know: what a sealed hatch holds and how much is
//! left in a vein are reckoned from their tables, not looked up.

use bevy::prelude::*;

use super::{GoalWorld, Situation, rigs};
use crate::TICK_HZ;
use crate::ai::{AiGoal, Leanings};
use crate::canister::Canister;
use crate::drill::Drill;
use crate::pickup::Pickup;
use crate::salvage::{Derelict, HatchContents, Loot, Salvage, SpotState};
use crate::weapon::HitSurface;

/// Something to earn credits with.
pub(super) struct Job {
    pub goal: AiGoal,
    /// Where it takes the pilot.
    pub site: Vec2,
    pub credits: f32,
    /// How long it takes (s), the way there included.
    pub secs: f32,
}

impl Job {
    /// Expected credits per second: if an enemy gets the pilot, it earns nothing and loses
    /// the cargo it has, so the fuller the hold, the more a risk costs. The pilot's
    /// temperament makes some jobs count for more and a risk for less, or the other way round.
    fn pay(&self, situation: &Situation, world: &GoalWorld) -> f32 {
        let leanings = situation.leanings;
        let risk = (risk(situation, world, self.site) + self.noise_risk(situation, world))
            * leanings.job_risk;
        let risk = risk.min(1.0);
        let gain = self.credits * (1.0 - risk) - situation.cargo_credits * risk;
        // Nothing is done in less than a second: a pilot has to aim, brake and turn.
        self.worth(leanings) * self.worth_of_dark(situation, world) * gain / self.secs.max(1.0)
    }

    /// How much more the pilot makes of the job for how dark it is where it does it.
    fn worth_of_dark(&self, situation: &Situation, world: &GoalWorld) -> f32 {
        let dark_sites = situation.leanings.dark_sites;
        // Most pilots don't care, and looking at the light takes time.
        if dark_sites == 1.0 {
            return 1.0;
        }
        let spot = match self.goal {
            AiGoal::Mine { asteroid: rock } | AiGoal::SetRig { rock } => {
                situation.mining_spot(world, rock).unwrap_or(self.site)
            }
            AiGoal::Bank { .. }
            | AiGoal::Raid { .. }
            | AiGoal::Salvage { .. }
            | AiGoal::Collect { .. }
            | AiGoal::TendRig { .. }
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
            | AiGoal::Wander { .. } => self.site,
        };
        1.0 + (dark_sites - 1.0) * world.hiding.concealment_at(spot)
    }

    /// How much more a pilot of these `leanings` makes of the job than of others that pay
    /// the same.
    fn worth(&self, leanings: &Leanings) -> f32 {
        match self.goal {
            AiGoal::Mine { .. } | AiGoal::SetRig { .. } | AiGoal::TendRig { .. } => leanings.mining,
            AiGoal::Salvage { .. } | AiGoal::Collect { .. } => leanings.salvaging,
            AiGoal::Raid { .. } => leanings.raiding,
            AiGoal::Bank { .. }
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
            | AiGoal::Wander { .. } => 1.0,
        }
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
            | AiGoal::SetRig { .. }
            | AiGoal::TendRig { .. } => true,
            AiGoal::Collect { .. }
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
        .chain(rigs::visit(situation, world, world.tick.0))
        .filter(|job| job.secs <= spare_secs)
        .chain(rigs::settings(situation, world, spare_secs))
        .chain(veins(situation, world, spare_secs).map(|(_, job)| job))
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
fn reach(range: f32, worth: f32) -> f32 {
    range * worth.max(1.0)
}

/// Whether the pilot can take a job: it hasn't just given up on it, and no sentry it knows of
/// covers the place where it would hold still for it.
fn is_open(job: &Job, situation: &Situation, world: &GoalWorld) -> bool {
    let gave_up = job
        .goal
        .errand()
        .is_some_and(|target| situation.gave_up_on(target));
    let covered = match job.goal {
        AiGoal::Mine { asteroid: rock } | AiGoal::SetRig { rock } => {
            !situation.has_safe_vein(world, rock)
        }
        AiGoal::Collect { .. } | AiGoal::Salvage { .. } | AiGoal::TendRig { .. } => {
            situation.is_covered(world, job.site)
        }
        AiGoal::Raid { .. } | AiGoal::Bank { .. } => false,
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
        | AiGoal::Wander { .. } => false,
    };
    !gave_up && !covered
}

/// Whether the pilot has its drill clamped on or a hatch half open for its goal: leaving
/// now would waste that.
pub(super) fn work_begun(situation: &Situation) -> bool {
    match situation.goal {
        AiGoal::Mine { asteroid } => {
            situation.drill.is_anchored() && situation.drill.rock() == Some(asteroid)
        }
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
        | AiGoal::SetRig { .. }
        | AiGoal::TendRig { .. }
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
            .sustained_damage_rate(situation.weapon, surface)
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
            })
        })
}

/// Canisters near our transport, ours or anyone's, are as good as banked once towed there.
fn bank(situation: &Situation, world: &GoalWorld) -> impl Iterator<Item = Job> {
    let ours = world.transports.iter().find(|(_, transport, ..)| {
        transport.caller == situation.ship && transport.state.collects_canisters(world.tick.0)
    });
    ours.into_iter()
        .flat_map(move |(transport, _, transport_position, rotation, ..)| {
            world
                .canisters
                .iter()
                .filter_map(move |(entity, canister, position)| {
                    let tow = world.transport_config.distance_to_hull(
                        transport_position.0,
                        *rotation,
                        position.0,
                    );
                    let Canister { crystals, .. } = canister;
                    (!crystals.is_empty() && tow <= world.config.bank_range).then(|| Job {
                        goal: AiGoal::Bank {
                            canister: entity,
                            transport,
                        },
                        site: position.0,
                        credits: crystals.credits() as f32,
                        // Towed at half the cruise speed.
                        secs: approach_secs(situation, world, position.0, 0.0)
                            + tow / (world.config.cruise_speed * 0.5),
                    })
                })
        })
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
                Pickup::Item(_) | Pickup::Weapon(_) | Pickup::Module(_) => {
                    situation.sense.gain_of(pickup.thing()?)
                }
            };
            (credits > 0.0).then(|| Job {
                goal: AiGoal::Collect { pickup: entity },
                site: position.0,
                credits,
                secs: approach_secs(situation, world, position.0, 0.0),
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
        .expected_gain(salvage_config.loot_table(&derelict.kind));
    let wanted: f32 = contents
        .0
        .iter()
        .flatten()
        .map(|&loot| situation.sense.gain_from(loot))
        .sum();
    let hatch_ticks = salvage_config.salvage_ticks(&derelict.kind) as f32;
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

/// The vein that pays the pilot best to drill itself, leaving out `except`.
pub(super) fn best_vein(
    situation: &Situation,
    world: &GoalWorld,
    spare_secs: f32,
    except: Option<Entity>,
) -> Option<Entity> {
    veins(situation, world, spare_secs)
        .filter(|(rock, job)| Some(*rock) != except && is_open(job, situation, world))
        .map(|(rock, job)| (rock, job.pay(situation, world)))
        .max_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(rock, _)| rock)
}

/// Veins to drill until the hold is full, the vein dry (as much as one of its kind holds on
/// average) or the pilot has to leave, in `spare_secs`, each with its rock. The one its own
/// rig drills it leaves to the rig.
fn veins(
    situation: &Situation,
    world: &GoalWorld,
    spare_secs: f32,
) -> impl Iterator<Item = (Entity, Job)> {
    let (config, drill_config) = (&world.config, &world.drill_config);
    let clamped = match *situation.drill {
        Drill::Drilling { .. } => situation.drill.rock(),
        Drill::Idle | Drill::Approaching { .. } | Drill::Releasing { .. } => None,
    };
    let unit_secs = drill_config.unit_ticks as f32 / TICK_HZ as f32;
    world
        .asteroids
        .iter()
        .filter(|(rock, position, deposit, ..)| {
            deposit.reserve > 0
                && situation.rig.is_none_or(|rig| rig.rock != *rock)
                && position.0.distance(situation.here) <= config.mine_range
        })
        .filter_map(move |(rock, position, deposit, ..)| {
            let setup = if clamped == Some(rock) {
                0.0
            } else {
                approach_secs(situation, world, position.0, config.mining_standoff)
                    + config.drill_setup_secs
            };
            let vein_units =
                rigs::expected_units(&world.crystal_config, deposit.kind, drill_config.efficiency);
            let units = (vein_units as f32)
                .min(situation.crystal_room as f32)
                .min((spare_secs - setup) / unit_secs);
            let job = Job {
                goal: AiGoal::Mine { asteroid: rock },
                site: position.0,
                credits: units * deposit.kind.credits() as f32,
                secs: setup + units * unit_secs,
            };
            (units >= 1.0).then_some((rock, job))
        })
}
