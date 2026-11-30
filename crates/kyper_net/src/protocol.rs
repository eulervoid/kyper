//! Network protocol: which components replicate/predict, and the input type.

use bevy::prelude::*;
use kyper_sim::canister::CanisterDeployer;
use kyper_sim::transport::{Course, Transport, TransportState, WarpOut};
use kyper_sim::{
    beam::TractorBeam,
    input::{PreviousShipInput, ShipInput},
    prelude::*,
    weapon::{Projectile, Weapons},
};
use lightyear::prelude::input::InputConfig;
use lightyear::prelude::input::native::InputPlugin;
use lightyear::prelude::*;
use serde::{Deserialize, Serialize};

/// Which client owns a ship.
#[derive(Component, Serialize, Deserialize, Clone, Debug, PartialEq, Reflect)]
pub struct PlayerId(pub PeerId);

/// The match the host is running, on an entity of its own for as long as it runs: clients
/// start and end their match with it.
#[derive(Component, Serialize, Deserialize, Clone, Copy, Debug, PartialEq)]
pub struct HostMatch(pub RunningMatch);

pub struct ProtocolPlugin;

/// Roll back on a different beam state/target or a noticeably different rope length;
/// tension is visual only.
fn beam_should_rollback(confirmed: &TractorBeam, predicted: &TractorBeam) -> bool {
    match (confirmed, predicted) {
        (
            TractorBeam::Attached {
                target: t1,
                length: l1,
                local_anchor: a1,
                ..
            },
            TractorBeam::Attached {
                target: t2,
                length: l2,
                local_anchor: a2,
                ..
            },
        ) => t1 != t2 || (l1 - l2).abs() > 0.05 || a1.distance(*a2) > 0.05,
        (TractorBeam::Searching { .. }, TractorBeam::Searching { .. }) => false,
        _ => std::mem::discriminant(confirmed) != std::mem::discriminant(predicted),
    }
}

/// Roll back on a different state, target, shot timing or weld strain, or a noticeably
/// different aim.
fn sentry_should_rollback(confirmed: &Sentry, predicted: &Sentry) -> bool {
    match (confirmed, predicted) {
        (
            Sentry::Active {
                mount: m1,
                aim: a1,
                mode: s1,
            },
            Sentry::Active {
                mount: m2,
                aim: a2,
                mode: s2,
            },
        ) => m1 != m2 || s1 != s2 || (a1 - a2).abs() > 0.01,
        (Sentry::Dead, Sentry::Dead) => false,
        (Sentry::Active { .. }, Sentry::Dead) | (Sentry::Dead, Sentry::Active { .. }) => true,
    }
}

/// Roll back on any difference but a slightly different planned heading: both sides plan
/// from their own view of the drifting rocks.
fn transport_should_rollback(confirmed: &Transport, predicted: &Transport) -> bool {
    let split = |transport: &Transport| match transport.state {
        TransportState::Departing { course } => (
            TransportState::Departing {
                course: Course::Holding,
            },
            Some(course),
        ),
        TransportState::Hauling {
            course,
            loads_until_tick,
        } => (
            TransportState::Hauling {
                course: Course::Holding,
                loads_until_tick,
            },
            Some(course),
        ),
        TransportState::LeavingEmpty { course } => (TransportState::leaving_empty(), Some(course)),
        state @ (TransportState::WarpingIn { .. }
        | TransportState::Aborted { .. }
        | TransportState::Waiting { .. }
        | TransportState::Loading { .. }) => (state, None),
    };
    let ((confirmed_state, confirmed_course), (predicted_state, predicted_course)) =
        (split(confirmed), split(predicted));
    let course_differs = match (confirmed_course, predicted_course) {
        (Some(Course::Heading(a)), Some(Course::Heading(b))) => a.angle_to(*b).abs() > 0.01,
        (a, b) => a != b,
    };
    confirmed.caller != predicted.caller
        || confirmed.beacon != predicted.beacon
        || confirmed_state != predicted_state
        || confirmed.containers != predicted.containers
        || course_differs
}

/// Roll back on a zone shot open, or a noticeably different damage to one.
fn hit_zones_should_rollback(confirmed: &HitZones, predicted: &HitZones) -> bool {
    confirmed.0.len() != predicted.0.len()
        || confirmed.0.iter().zip(&predicted.0).any(|(a, b)| {
            (a.health.current <= 0.0) != (b.health.current <= 0.0)
                || (a.health.current - b.health.current).abs() > 0.5
        })
}

impl Plugin for ProtocolPlugin {
    fn build(&self, app: &mut App) {
        // Inputs: our own `ShipInput` struct, rebroadcast so clients can predict other ships.
        app.add_plugins(InputPlugin::<ShipInput> {
            config: InputConfig {
                rebroadcast_inputs: true,
                ..default()
            },
        });

        app.component::<Name>().replicate();
        app.component::<HostMatch>().replicate();
        // Ships the server drives itself (local players on the host, AI) send no inputs:
        // clients predict them from their last replicated input. Ships of clients take
        // theirs from `ActionState<ShipInput>` every tick instead.
        app.component::<ShipInput>().replicate().predict();
        app.component::<PlayerId>().replicate();
        app.component::<Ship>().replicate();
        app.component::<Asteroid>().replicate();
        app.component::<AsteroidShape>().replicate();

        // Simulation state that changes during predicted ticks must be predicted
        // (rolled back) too, or replays start from the wrong state.
        // Float state gets a tolerance: exact float equality between two machines would
        // trigger a rollback nearly every tick.
        app.component::<Health>()
            .replicate()
            .predict()
            .with_rollback_condition(|a: &Health, b: &Health| (a.current - b.current).abs() > 0.5);
        app.component::<Shield>()
            .replicate()
            .predict()
            .with_rollback_condition(|a: &Shield, b: &Shield| (a.charge - b.charge).abs() > 0.5);
        app.component::<HitZones>()
            .replicate()
            .predict()
            .with_rollback_condition(hit_zones_should_rollback);
        app.component::<Turret>()
            .replicate()
            .predict()
            .with_rollback_condition(|a: &Turret, b: &Turret| {
                Rot2::radians(a.angle)
                    .angle_to(Rot2::radians(b.angle))
                    .abs()
                    > 0.01
            });
        app.component::<Weapons>().replicate().predict();
        app.component::<Brake>().replicate().predict();
        app.component::<PreviousShipInput>().replicate().predict();
        app.component::<TractorBeam>()
            .replicate()
            .predict()
            .with_rollback_condition(beam_should_rollback);
        app.component::<ShipInactive>().replicate().predict();
        app.component::<Pickup>().replicate();
        app.component::<Transport>()
            .replicate()
            .predict()
            .with_rollback_condition(transport_should_rollback);
        app.component::<BeaconCharge>().replicate().predict();
        app.component::<Banked>().replicate().predict();
        app.component::<Exposure>().replicate().predict();
        app.component::<Radar>().replicate().predict();
        // `Sight` and `BeamInput` are derived every tick on each side; not replicated.
        // `Sight` holds lost contacts, which build up over ticks, so it is rolled back with
        // the predicted world. Each side derives it from what it has, so a client's
        // never holds more than it already saw (PLAN §7.3).
        app.local_rollback::<Sight>();
        // Growth happens in steps (`CrystalConfig::step_ticks`), so this rarely changes.
        app.component::<CrystalDeposit>().replicate().predict();
        app.component::<Cargo>().replicate().predict();
        app.component::<Inventory>().replicate().predict();
        app.component::<ItemUse>().replicate().predict();
        app.component::<CanisterDeployer>().replicate().predict();
        app.component::<Canister>()
            .replicate()
            .predict()
            .with_rollback_condition(|a: &Canister, b: &Canister| {
                a.state != b.state || (a.units - b.units).abs() > 0.5
            });
        app.component::<Mine>().replicate().predict();
        // The target is chosen by the server; steering and fuel are predicted.
        app.component::<Seeker>().replicate().predict();
        // The target is chosen by the server; latching, reeling and retreating are predicted.
        app.component::<Grappler>().replicate().predict();
        // The loot is chosen and delivered by the server; fetching and towing are predicted.
        app.component::<Scavenger>().replicate().predict();
        // The store only changes on delivery, which the server makes.
        app.component::<Nest>().replicate();
        // The target is chosen by the server; sweep, aim and shots are predicted.
        app.component::<Sentry>()
            .replicate()
            .predict()
            .with_rollback_condition(sentry_should_rollback);
        // Spots spent by a predicted salvage are predicted too. The loot behind them
        // (`DerelictLoot`) stays on the server.
        app.component::<Derelict>().replicate().predict();
        app.component::<Salvage>().replicate().predict();
        // Spawned and applied by the server only; clients just show it.
        app.component::<Explosion>().replicate();
        // Shots are pre-spawned: each client spawns the shots it predicts, and the server's
        // copy takes over the one with the same hash (see `shots`). A shot never changes after it
        // is fired; avian's components move it.
        app.component::<Projectile>().replicate();
        app.component::<WarpOut>().replicate();
        app.component::<ProjectileHit>().replicate();
        // Position, Rotation, LinearVelocity, AngularVelocity: LightyearAvianPlugin.
    }
}
