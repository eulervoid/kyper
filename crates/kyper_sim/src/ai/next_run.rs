//! AI pilots fly on: a while after its run ended, a pilot flies the next one if there is time,
//! so that a long match doesn't empty (PLAN §10.2). Players have one run per match, and the
//! Guards send new ships instead (PLAN §9.4).

use avian2d::prelude::*;
use bevy::prelude::*;

use super::{AiConfig, AiPilot, Temperament};
use crate::SimTick;
use crate::arena::ArenaConfig;
use crate::asteroid::AsteroidFieldConfig;
use crate::canister_mount::CanisterMounts;
use crate::fitting::Fitting;
use crate::grappler::Grappler;
use crate::health::{Health, Shield};
use crate::hold::Hold;
use crate::loadout::{Gear, Loadout};
use crate::machine::Machine;
use crate::match_loop::RunningMatch;
use crate::mine::Mine;
use crate::part_damage::PartConditions;
use crate::rng::SimRng;
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipControls, ShipInactive, Turret, find_free_spot};

/// When a pilot whose run ended flies the next one, on the free loadout.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextRunConfig {
    /// How long (ticks) after its last run ended.
    pub after_ticks: u32,
    /// How much of the match (ticks) has to be left by then: enough to mine and get out.
    pub least_left_ticks: u32,
}

/// As a pilot's run ends, settles when it flies the next one ([`AiPilot::next_run_tick`]). An
/// observer, so that nothing sees the pilot out of play without knowing whether it comes back.
pub(super) fn plan_next_run(
    trigger: On<Insert<ShipInactive>>,
    tick: Res<SimTick>,
    config: Res<AiConfig>,
    running: Option<Res<RunningMatch>>,
    mut pilots: Query<(&mut AiPilot, &ShipInactive)>,
) {
    let Ok((mut pilot, inactive)) = pilots.get_mut(trigger.entity) else {
        return;
    };
    pilot.next_run_tick = config
        .next_run
        .zip(running)
        .filter(|_| inactive.has_ended_run())
        .and_then(|(next_run, running)| {
            let starts_at = tick.0 + next_run.after_ticks as u64;
            let in_time = starts_at + next_run.least_left_ticks as u64 <= running.end_tick();
            in_time.then_some(starts_at)
        });
}

/// Brings the ships of pilots whose next run is due back into the arena, whole and with the
/// free fitting.
pub(crate) fn start_next_runs(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut rng: ResMut<SimRng>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    spatial: SpatialQuery,
    hazards: Query<&Position, Or<(With<Mine>, With<Seeker>, With<Grappler>)>>,
    in_play: Query<&Position, (With<Ship>, Without<ShipInactive>)>,
    mut ships: Query<
        (
            Entity,
            &mut AiPilot,
            (&mut Health, &mut PartConditions),
            &mut Shield,
            (&mut Turret, &mut ShipControls),
            &mut LinearVelocity,
            &mut AngularVelocity,
            &mut CanisterMounts,
            &Fitting,
            &Loadout,
        ),
        With<ShipInactive>,
    >,
) {
    for (
        entity,
        mut pilot,
        (mut health, mut conditions),
        mut shield,
        (mut turret, mut controls),
        mut lin,
        mut ang,
        mut mounts,
        fitting,
        loadout,
    ) in &mut ships
    {
        if pilot
            .next_run_tick
            .is_none_or(|starts_at| tick.0 < starts_at)
        {
            continue;
        }
        pilot.next_run_tick = None;
        lin.0 = Vec2::ZERO;
        ang.0 = 0.0;
        // Clear of the other ships like of the hazards, so nobody appears next to one.
        let hazards: Vec<Vec2> = hazards
            .iter()
            .chain(&in_play)
            .map(|position| position.0)
            .collect();
        let spawn = find_free_spot(
            &mut rng,
            &spatial,
            &arena,
            4.0,
            &hazards,
            field.hazard_clearance,
        );
        health.current = health.max;
        conditions.restore_all();
        shield.charge = shield.max;
        *turret = Turret::default();
        *controls = ShipControls::default();
        // A run ends with the mounts emptied (destroyed or docked); this only makes sure.
        mounts.release_all();
        // Position/Rotation are written via commands: SpatialQuery already reads them.
        commands.entity(entity).remove::<ShipInactive>().insert((
            Position(spawn),
            Rotation::IDENTITY,
            Transform::from_translation(spawn.extend(0.0)),
        ));
        // The run that ended took its own modules (out, or lost): back to the free fitting.
        let comes_back_with = loadout.fitting.fitting();
        if *fitting != comes_back_with {
            commands.entity(entity).insert(comes_back_with);
        }
    }
}

/// Hands a miner that comes back for another run machines for another
/// operation: the first is over early in the match, and the others would have nothing to come
/// across after that. If some of its last one still stand, it goes on with those.
pub(super) fn equip_miners_for_next_run(
    config: Res<AiConfig>,
    mut rng: ResMut<SimRng>,
    mut back_in_play: RemovedComponents<ShipInactive>,
    machines: Query<&Machine>,
    mut pilots: Query<(&Name, &AiPilot, &mut Hold), Without<ShipInactive>>,
) {
    for ship in back_in_play.read() {
        let Ok((name, pilot, mut hold)) = pilots.get_mut(ship) else {
            continue;
        };
        if pilot.temperament != Temperament::Miner
            || machines.iter().any(|machine| machine.owner.is(name))
        {
            continue;
        }
        hold.put_gear(&Gear {
            items: config.starting_gear.roll_operation(&mut rng),
            ..default()
        });
    }
}
