//! What tunes the AI pilots: ranges, handicaps, odds (PLAN §8).

use bevy::prelude::*;

use super::gear::StartingGearOdds;
use super::temperament::{Leanings, Stance, Temperament};
use crate::TICK_HZ;

/// When a pilot whose run ended in a permadeath match flies the next one, on the free loadout.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextRunConfig {
    /// How long (ticks) after its last run ended.
    pub after_ticks: u32,
    /// How much of the match (ticks) has to be left by then: enough to mine and get out.
    pub least_left_ticks: u32,
}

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
    /// `burst_pause_ticks`. The charge cannon charges fully for every shot instead, and the
    /// mining laser burns for as long as it is on target.
    pub burst_ticks: u32,
    pub burst_pause_ticks: u32,
    /// Call a transport and evacuate once the hold is this full (0..1).
    pub evacuate_fill: f32,
    /// A pilot leaves early enough to be out this long (s) before the match ends, or, with
    /// `precious_cargo` (credits) or more aboard, before the Guards' Lockdown.
    pub leave_margin_secs: f32,
    pub precious_cargo: f32,
    /// AI pilots fly on after a run in a permadeath match, unlike players, so that a long
    /// match doesn't empty. `None`: one run each.
    pub next_run: Option<NextRunConfig>,
    /// How fast (m/s) a pilot reckons it gets across the arena, rocks and all.
    pub travel_speed: f32,
    /// How long (s) a pilot reckons it takes from its transport's arrival to its departure:
    /// beaming the stern, being reeled in and gripped.
    pub docking_secs: f32,
    /// Share of its price that gear counts for against crystals when a pilot weighs its jobs:
    /// it helps to stay alive and fight, but only crystals are banked.
    pub gear_worth: f32,
    /// The job a pilot is at counts this many times what it pays: it turns only to one that
    /// pays clearly better.
    pub job_stickiness: f32,
    /// An enemy a pilot knows of this close (m) to a job or the way there makes it worth
    /// less, the closer the enemy the more.
    pub danger_range: f32,
    /// How long (s) a pilot reckons it takes to beam a rock and clamp the drill on, once at
    /// it, and to collect the spill of a transport it shot down.
    pub drill_setup_secs: f32,
    pub spill_secs: f32,
    /// Choosing an extraction zone to call from, a pilot weighs each zone's route (m) plus
    /// this (m) for each enemy it sees within `zone_danger_range` (m) of the zone and each
    /// rival transport called there.
    pub zone_danger_cost: f32,
    pub zone_danger_range: f32,
    /// Each metre of the route to a zone in the reach of an enemy or a sentry it knows of
    /// weighs as much as this many more.
    pub route_danger_cost: f32,
    /// A pilot keeps to the zone it is heading for unless another is this much (m) better.
    pub zone_stickiness: f32,
    /// Once this far (m) inside its zone's rim, a pilot stops and holds the beacon.
    pub zone_inset: f32,
    pub collect_range: f32,
    pub mine_range: f32,
    /// Distance (m) off the rock to head for while beaming it, before the drill flies the
    /// ship in.
    pub mining_standoff: f32,
    /// Salvage derelicts this close (m).
    pub salvage_range: f32,
    /// Distance (m) to keep off a derelict's hull (its bounding radius) while beaming it.
    pub salvage_standoff: f32,
    /// Distance (m) from a loading transport's centre to hold while tethered to it.
    pub tether_standoff: f32,
    /// Distance (m) from its nose to the stern of a waiting transport to hold while beaming it
    /// to dock.
    pub dock_standoff: f32,
    /// Loose canisters this close (m) to its transport, while it collects them, a pilot
    /// tows there.
    pub bank_range: f32,
    /// Distance (m) off the transport's hull to tow a canister to: the canister trails
    /// behind, within the transport's pull.
    pub bank_standoff: f32,
    /// Rival transports with a load this close (m) are raided, if the pilot can shoot them
    /// down before they leave the arena, and so are rivals' machines in sight.
    pub raid_range: f32,
    /// Distance (m) from a raided transport's centre to hold while shooting it.
    pub raid_standoff: f32,
    /// Share of its shots a raiding pilot counts on landing, when it reckons whether it can
    /// shoot a transport down in time.
    pub raid_hit_fraction: f32,
    /// Distance (m) to keep from a mine beyond its trigger radius.
    pub mine_margin: f32,
    /// Room (m) to leave between the hull and a rock at cruise speed. Slower, less will do.
    pub rock_margin: f32,
    /// A pilot that has not got away from a spot for this long (ticks) though it wants to
    /// tries another way, sideways off its course for `detour_ticks`.
    pub stuck_ticks: u32,
    pub detour_ticks: u32,
    /// A pilot that has not got nearer to its goal for this long (ticks), nor to work on
    /// it, gives it up and leaves it alone for `given_up_ticks`. As long it keeps away from
    /// where it fled a stronger rival.
    pub give_up_ticks: u32,
    pub given_up_ticks: u32,
    /// Shoot a grappler that comes for the pilot from this close (m).
    pub grappler_range: f32,
    /// How long (s) a pilot expects to be busy at a rock or a wreck: a sentry whose rock
    /// turns it that way within this counts as covering the spot.
    pub errand_secs: f32,
    /// How long (ticks) a pilot remembers a sentry it no longer sees. Its rock drifts and
    /// turns, so where it aims gets less certain.
    pub sentry_memory_ticks: u32,
    /// Distance (m) to keep off the megastructure's cross-sections while flying through
    /// its openings.
    pub megastructure_clearance: f32,
    /// The temperaments of the AI ships in a match: shuffled and dealt, none twice before
    /// all are out.
    pub temperaments: Vec<Temperament>,
    /// How each temperament shifts the weights in here.
    pub miner: Leanings,
    pub scavenger: Leanings,
    pub hunter: Leanings,
    pub ghost: Leanings,
    /// Relative odds of the weapon and the fitting each AI ship starts a match with, before
    /// its temperament shifts them (`StartingGearOdds::suited_to`). Both
    /// are its own, so killing one pays off with them (a destroyed ship drops no free
    /// loadout).
    pub starting_gear: StartingGearOdds,
    /// In a fight a pilot circles its enemy at this speed (m/s), relative to it, and turns
    /// round after a random time between `shortest_weave_ticks` and `weave_ticks`, checked
    /// each time it thinks.
    pub strafe_speed: f32,
    pub shortest_weave_ticks: u32,
    pub weave_ticks: u32,
    /// Top speed (m/s) in a fight: faster than cruising, to stay on an enemy that runs.
    pub fight_speed: f32,
    /// Distance (m) to close in to on an enemy that runs or can't answer: its shield is
    /// broken, or its gun overheated, being swapped in or still charging. Out of an AI
    /// ship's `cornered_range`.
    pub press_range: f32,
    /// How long (ticks) a pilot takes to notice a shell or rocket coming, or a gun charging:
    /// drawn anew from this range each time it thinks, so it dodges some and not others.
    pub shortest_dodge_reaction_ticks: u32,
    pub longest_dodge_reaction_ticks: u32,
    /// It dodges a shell or rocket that gets to it within this long (s).
    pub dodge_secs: f32,
    /// With its shield broken and a charge to use, a pilot takes cover behind a rock (at
    /// least `cover_radius` across) if the spot is this close (m), for at most `cover_ticks`.
    pub cover_range: f32,
    pub cover_ticks: u32,
    /// Break off a fight that has gone on this long (ticks) with a hold full enough to
    /// evacuate.
    pub stalemate_ticks: u32,
    /// Hold a grenade launcher's fire while the target is closer than its blast radius
    /// plus this (m), out of its own blast.
    pub blast_margin: f32,
    /// Flee an enemy that would break the pilot's shield and main parts in less than this times
    /// as long as the pilot would take to break the enemy's (both at their weapons'
    /// sustained rates, the pilot's shield charges counted in).
    pub flee_odds: f32,
    /// Finishing a rival carefully, a pilot charges its shots to this share of the damage that
    /// blows a ship up (`ShipEndConfig::explosive_damage`): below 1, as the rival may have a
    /// rocket or mine aboard.
    pub careful_damage_share: f32,
    /// It is careful if what that saves of the loot comes to this many credits for each second
    /// it takes longer, the time to search the derelict included.
    pub careful_kill_pay: f32,
    /// A hold full of crystals makes a pilot careful: it raises the odds it takes to fight
    /// by this share (`flee_odds × (1 + cargo_caution × share of the hold they fill)`).
    pub cargo_caution: f32,
    /// Lost thrust makes a pilot careful too, as it can't get away later: it raises the odds
    /// it takes to fight by this share (`flee_odds × (1 + crippled_caution × thrust lost)`).
    pub crippled_caution: f32,
    /// A pilot with less than this share of its thrust left and no repair kit goes home.
    pub leave_crippled_below: f32,
    /// Better gear makes a pilot bold: each grade of its fitting's modules above the free
    /// fitting's (`gear::gear_grade`) lowers the odds it takes to fight by this share
    /// (`odds / (1 + gear_boldness × grade)`).
    pub gear_boldness: f32,
    /// A fleeing pilot turns to fight once its odds are this much better than what it takes
    /// a fight at.
    pub rally_margin: f32,
    /// How long (ticks) a fleeing pilot keeps hiding once it no longer sees the enemy, and
    /// how long it keeps away from one it broke off a stalemate with.
    pub flee_ticks: u32,
    /// A fleeing pilot hides behind a rock at least `cover_radius` (m) across, within
    /// `hide_range` (m), this far (m) beyond the rock's far side from the enemy.
    pub hide_range: f32,
    pub cover_radius: f32,
    pub hide_standoff: f32,
    /// A fleeing pilot fires back at an enemy closer than this (m).
    pub cornered_range: f32,
    /// Use a repair kit once the main parts are below this fraction, out of the enemies' sight.
    pub repair_below: f32,
    /// Or once an engine, jets or a cargo pod that isn't broken yet is below this one.
    pub repair_part_below: f32,
    /// Below this fraction of the main parts, a pilot repairs and recharges whoever is watching.
    pub repair_at_once_below: f32,
    /// How long (ticks) a pilot waits after launching or dropping an item before the next,
    /// so it sees what the first one did.
    pub launch_pause_ticks: u32,
    /// Farthest (m) a pilot fires a rocket at something.
    pub rocket_range: f32,
    /// A rocket is wasted on a target whose shield and hull together take less than this
    /// share of its blast.
    pub rocket_min_effect: f32,
    /// How fast (m/s) an enemy must be flying away from the pilot to count as escaping, or
    /// towards it to count as chasing it.
    pub chase_speed: f32,
    /// A gap (m) between solid bodies this narrow is a choke: a mine in it catches whoever
    /// follows through it (a mine's trigger radius covers most of it).
    pub choke_width: f32,
    /// How far (m) from the mines it sees a pilot drops the next.
    pub mine_spacing: f32,
    /// How far (m) a decoy must have a clear way ahead to be worth launching.
    pub decoy_clear_range: f32,
    /// A spot lit less than this (0..1) is dark enough for a flare.
    pub flare_below_light: f32,
    /// Come back to a rig once it has pushed out this many canisters.
    pub rig_canisters_per_visit: u32,
    /// How close (m) to its rock a pilot looks for a rig's canisters, and how far from the
    /// rock they drift.
    pub rig_visit_radius: f32,
    /// How long (s) a pilot reckons a visit to its rig takes once there: beam the canisters
    /// and reel them in.
    pub rig_visit_secs: f32,
    /// With this long (s) left beyond what it takes to pack its rig up, a pilot goes to do it.
    pub rig_pack_window_secs: f32,
    /// A pilot with several machines aboard picks the rock for the first rig by what its rigs
    /// get out of it in this long (s).
    pub operation_secs: f32,
    /// With less time (s) than this left before it has to leave, it sets up no more machines.
    pub least_operation_secs: f32,
    /// It sets its machines up this close (m) to the first one, and keeps watch from there.
    pub operation_range: f32,
    /// While its operation runs, a pilot takes jobs this close (m) to it only.
    pub guard_range: f32,
    /// How long (s) a pilot reckons it takes from one of its machines to the next, packing up.
    pub next_machine_secs: f32,
    /// How long (ticks) after an alarm of one of its machines a pilot looks for the trouble.
    pub alarm_ticks: u32,
    /// Cruise speed (m/s).
    pub cruise_speed: f32,
    /// How long (ticks) a pilot searches for an enemy it lost before it gives up, if it
    /// doesn't run out of places to look sooner, and for the source of a noise.
    pub search_ticks: u32,
    pub noise_search_ticks: u32,
    /// It looks in the hiding places this close (m) to where it lost the enemy, or heard it.
    pub search_radius: f32,
    /// With nowhere left to look it has one last look round, this long (ticks).
    pub last_look_ticks: u32,
    /// Speed (m/s) while searching: slower than cruising, so a searching ship reads as
    /// one.
    pub search_speed: f32,
    /// On the way to where it lost the enemy, a searching pilot sweeps its headlight this
    /// far (rad) either side of its course; once there, it turns it all around.
    pub search_sweep_angle: f32,
    /// How fast (rad/s) the headlight sweep goes.
    pub search_sweep_rate: f32,
    /// How long (ticks) a pilot minds an enemy it saw, lost or heard.
    pub suspicion_ticks: u32,
    /// With such an enemy this close (m), it flies with at most `quiet_thrust` (0..1), below
    /// what exposes a ship (`LightConfig::exposure_thrust`).
    pub suspicion_range: f32,
    pub quiet_thrust: f32,
    /// On its way somewhere, a pilot counts a lit metre as this many more metres, and with a
    /// hold full of crystals as `light_cost_full_hold` more on top, so it takes a detour
    /// through the dark.
    pub light_cost: f32,
    pub light_cost_full_hold: f32,
    /// A job that makes noise is worth less near an enemy the pilot minds: `loud_job_risk`
    /// (0..1) more risk right next to it, none this far (m) away.
    pub loud_job_range: f32,
    pub loud_job_risk: f32,
    /// A pilot goes after a rival that can't see it from this close (m), and after one with
    /// something to gain (at a drill, by its transport) from `rich_prey_range`.
    pub ambush_range: f32,
    pub rich_prey_range: f32,
    /// To go out of its way for an ambush it asks for this many times better odds than for a
    /// fight that came to it.
    pub ambush_margin: f32,
    /// How long (ticks) it stalks or waits for a rival before it leaves it alone.
    pub ambush_ticks: u32,
    /// How much longer (ticks) than `flee_ticks` a fleeing pilot holds still in the dark
    /// while its hunter is within `hunted_range` (m), as far as it knows.
    pub hold_still_ticks: u32,
    pub hunted_range: f32,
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
            leave_margin_secs: 12.0,
            precious_cargo: 40.0,
            next_run: Some(NextRunConfig {
                after_ticks: 45 * TICK_HZ as u32,
                least_left_ticks: 4 * 60 * TICK_HZ as u32,
            }),
            travel_speed: 10.0,
            docking_secs: 7.0,
            // An average wreck hatch counts for about 48 credits, and valuables for 19 more.
            gear_worth: 0.45,
            job_stickiness: 1.5,
            danger_range: 50.0,
            drill_setup_secs: 5.0,
            spill_secs: 6.0,
            // Worth flying about half the arena round to avoid a fight.
            zone_danger_cost: 150.0,
            zone_danger_range: 60.0,
            route_danger_cost: 1.0,
            zone_stickiness: 30.0,
            zone_inset: 6.0,
            collect_range: 40.0,
            mine_range: 90.0,
            mining_standoff: 6.0,
            salvage_range: 40.0,
            salvage_standoff: 6.0,
            // Clear of the hull (7 m to the nose), well within beam range.
            tether_standoff: 11.0,
            dock_standoff: 5.0,
            bank_range: 40.0,
            bank_standoff: 3.0,
            raid_range: 80.0,
            // Off the hull (7 m to the nose) and out of a grenade's blast.
            raid_standoff: 15.0,
            raid_hit_fraction: 0.8,
            mine_margin: 2.5,
            rock_margin: 1.5,
            stuck_ticks: 2 * TICK_HZ as u32,
            detour_ticks: TICK_HZ as u32,
            give_up_ticks: 20 * TICK_HZ as u32,
            given_up_ticks: 45 * TICK_HZ as u32,
            grappler_range: 35.0,
            errand_secs: 20.0,
            sentry_memory_ticks: 40 * TICK_HZ as u32,
            // The hull reaches 1.4 m out from the centre; the openings are at least 18 m wide.
            megastructure_clearance: 4.0,
            temperaments: vec![
                Temperament::Miner,
                Temperament::Scavenger,
                Temperament::Hunter,
                Temperament::Ghost,
            ],
            miner: Leanings {
                stance: Stance::Peaceful,
                mining: 1.6,
                salvaging: 0.6,
                raiding: 0.4,
                flee_odds: 1.15,
                evacuate_fill: 0.8,
                patience: 0.6,
                ..Leanings::NONE
            },
            scavenger: Leanings {
                mining: 0.6,
                salvaging: 2.0,
                raiding: 0.6,
                job_risk: 1.3,
                flee_odds: 1.3,
                patience: 0.6,
                ..Leanings::NONE
            },
            hunter: Leanings {
                mining: 0.7,
                raiding: 2.0,
                job_risk: 0.5,
                flee_odds: 0.75,
                engage_range: 1.5,
                patience: 1.6,
                ..Leanings::NONE
            },
            ghost: Leanings {
                raiding: 0.6,
                job_risk: 1.3,
                patience: 1.6,
                light_cost: 5.0,
                ambush_range: 2.0,
                ..Leanings::NONE
            },
            starting_gear: StartingGearOdds::default(),
            strafe_speed: 10.0,
            shortest_weave_ticks: 24,
            weave_ticks: 72,
            fight_speed: 18.0,
            press_range: 13.0,
            shortest_dodge_reaction_ticks: 16,
            longest_dodge_reaction_ticks: 48,
            dodge_secs: 1.0,
            // The spot behind a rock right beside it is some 18 m off.
            cover_range: 30.0,
            cover_ticks: 5 * TICK_HZ as u32,
            stalemate_ticks: 15 * TICK_HZ as u32,
            blast_margin: 2.5,
            // Even odds are worth a fight; worse are not.
            flee_odds: 1.0,
            // Shots of 30, which spare a ship with one rocket aboard (it goes up at 32).
            careful_damage_share: 0.75,
            // A quarter of a medium hold full of common crystals is worth it, or a weapon the
            // pilot has a use for.
            careful_kill_pay: 1.5,
            // A full hold needs twice the odds.
            cargo_caution: 1.0,
            crippled_caution: 1.0,
            leave_crippled_below: 0.5,
            // A ram bow and strong jets (grade 3) take a fight at about 0.7 odds.
            gear_boldness: 0.15,
            rally_margin: 1.25,
            flee_ticks: 6 * TICK_HZ as u32,
            hide_range: 70.0,
            cover_radius: 3.0,
            hide_standoff: 4.0,
            cornered_range: 12.0,
            repair_below: 0.7,
            repair_part_below: 0.5,
            repair_at_once_below: 0.35,
            launch_pause_ticks: 2 * TICK_HZ as u32,
            // A little beyond where fights take place (`engage_range`).
            rocket_range: 40.0,
            rocket_min_effect: 0.5,
            chase_speed: 4.0,
            choke_width: 10.0,
            mine_spacing: 10.0,
            decoy_clear_range: 25.0,
            flare_below_light: 0.5,
            // About 80 s of drilling.
            rig_canisters_per_visit: 1,
            rig_visit_radius: 40.0,
            rig_visit_secs: 10.0,
            rig_pack_window_secs: 10.0,
            operation_secs: 240.0,
            least_operation_secs: 90.0,
            // Well within reach of a depot's collectors (60 m).
            operation_range: 40.0,
            guard_range: 60.0,
            next_machine_secs: 8.0,
            alarm_ticks: 12 * TICK_HZ as u32,
            cruise_speed: 14.0,
            // Three or four places.
            search_ticks: 12 * TICK_HZ as u32,
            noise_search_ticks: 4 * TICK_HZ as u32,
            search_radius: 35.0,
            last_look_ticks: 3 * TICK_HZ as u32 / 2,
            search_speed: 7.0,
            search_sweep_angle: 0.7,
            search_sweep_rate: 2.0,
            suspicion_ticks: 12 * TICK_HZ as u32,
            // As far as a ship in plain view is seen.
            suspicion_range: 100.0,
            quiet_thrust: 0.7,
            // At most a third farther if all of it is dark, two thirds with a full hold.
            light_cost: 0.35,
            light_cost_full_hold: 0.35,
            // As far as a drill is heard.
            loud_job_range: 55.0,
            loud_job_risk: 0.5,
            ambush_range: 45.0,
            rich_prey_range: 80.0,
            ambush_margin: 1.2,
            ambush_ticks: 10 * TICK_HZ as u32,
            hold_still_ticks: 10 * TICK_HZ as u32,
            hunted_range: 40.0,
        }
    }
}
