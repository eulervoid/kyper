//! `KYPER_MOTION_REPORT=<secs>`: how smoothly bodies are drawn, to check the netcode by what
//! a player sees. (`kyper_net report` compares positions at the same tick, which can agree
//! while the picture judders.)
//!
//! Flies the own ship on a fixed course that turns like a player would, and after `secs` of
//! the match prints, per kind of body, how far (m) each frame's step was off the body's
//! velocity (`jitter`), the main thread's work per frame, and the rollbacks. A local match
//! (`KYPER_QUICKSTART`) gives the values a networked one (`KYPER_JOIN`) should reach.
//! `KYPER_LATENCY=<ms>` delays what the server sends by that much. With `KYPER_AIM` on a rock and
//! `KYPER_HOLD=beam@0-1.9,interact@1-1.1`, the ship clamps onto it and pushes it around instead.

use std::collections::HashMap;
use std::time::Duration;

use avian2d::prelude::*;
use bevy::platform::time::Instant;
use bevy::prelude::*;
use kyper_net::protocol::PlayerId;
use kyper_sim::prelude::*;
use lightyear::prelude::PredictionMetrics;
use lightyear::prelude::input::native::ActionState;

use crate::input::WriteShipInput;
use crate::{GameState, LocalShip};

/// The match's first seconds are left out: everything spawns and lightyear's clocks settle.
const WARM_UP: Duration = Duration::from_secs(2);
/// How long the scripted flight holds each direction.
const LEG_SECS: f32 = 0.8;
/// The flight's directions (radians), turning now a little, now a lot.
const LEGS: [f32; 8] = [0.3, 1.9, 1.0, 2.8, 4.0, 5.2, 3.4, 5.9];

pub(super) fn plugin(app: &mut App) {
    let Ok(value) = std::env::var("KYPER_MOTION_REPORT") else {
        return;
    };
    let after = value.parse().ok();
    let Some(after) = after.and_then(|secs| Duration::try_from_secs_f32(secs).ok()) else {
        warn!("KYPER_MOTION_REPORT: {value:?} is no number of seconds");
        return;
    };
    app.insert_resource(MotionReport {
        after,
        match_time: Duration::ZERO,
        frame_start: Instant::now(),
        drawn_at: HashMap::new(),
        jitter: HashMap::new(),
        work_ms: Vec::new(),
        frame_ms: Vec::new(),
    })
    .add_systems(
        First,
        (|mut report: ResMut<MotionReport>| {
            report.frame_start = Instant::now();
        })
        .run_if(resource_exists::<MotionReport>),
    )
    .add_systems(
        PreUpdate,
        fly.after(WriteShipInput).run_if(in_state(GameState::Match)),
    )
    .add_systems(
        Last,
        (sample, print_report)
            .chain()
            .run_if(in_state(GameState::Match))
            .run_if(resource_exists::<MotionReport>),
    );
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum BodyKind {
    OwnShip,
    OtherPlayer,
    AiShip,
    Rock,
    /// The one the own ship is clamped to.
    ClampedRock,
    Derelict,
}

#[derive(Resource)]
struct MotionReport {
    /// Printed this long into the match.
    after: Duration,
    match_time: Duration,
    frame_start: Instant,
    drawn_at: HashMap<Entity, Vec2>,
    jitter: HashMap<BodyKind, Vec<f32>>,
    work_ms: Vec<f32>,
    frame_ms: Vec<f32>,
}

/// Holds still while it warms up, so a beam can catch a rock.
fn fly(
    time: Res<Time<Real>>,
    report: Option<Res<MotionReport>>,
    mut ships: Query<(&mut ShipInput, Option<&mut ActionState<ShipInput>>), With<LocalShip>>,
) {
    let leg = (time.elapsed_secs() / LEG_SECS) as usize % LEGS.len();
    let warming_up = report.is_some_and(|report| report.match_time < WARM_UP);
    let steering = Steering::Absolute {
        thrust: if warming_up {
            Vec2::ZERO
        } else {
            Vec2::from_angle(LEGS[leg])
        },
    };
    for (mut input, action) in &mut ships {
        input.steering = steering;
        if let Some(mut action) = action {
            action.0.steering = steering;
        }
    }
}

type DrawnBody<'a> = (
    Entity,
    &'a GlobalTransform,
    &'a LinearVelocity,
    Has<LocalShip>,
    Has<PlayerId>,
    Has<Ship>,
    Has<Asteroid>,
    Has<Derelict>,
);

fn sample(
    time: Res<Time<Real>>,
    mut report: ResMut<MotionReport>,
    bodies: Query<DrawnBody, Without<ShipInactive>>,
    own_clamps: Query<&Clamp, With<LocalShip>>,
) {
    let frame = time.delta();
    report.match_time += frame;
    if report.match_time < WARM_UP {
        return;
    }
    let work = report.frame_start.elapsed();
    report.work_ms.push(work.as_secs_f32() * 1000.0);
    report.frame_ms.push(frame.as_secs_f32() * 1000.0);
    // Bodies hidden or gone in between have no step to compare.
    let drawn_before = std::mem::take(&mut report.drawn_at);
    for (entity, transform, velocity, own, player, ship, rock, derelict) in &bodies {
        let kind = match (own, player, ship, rock, derelict) {
            (true, ..) => BodyKind::OwnShip,
            (false, true, true, ..) => BodyKind::OtherPlayer,
            (false, false, true, ..) => BodyKind::AiShip,
            (.., true, _)
                if own_clamps
                    .iter()
                    .any(|clamp| clamp.is_welded() && clamp.rock() == Some(entity)) =>
            {
                BodyKind::ClampedRock
            }
            (.., true, _) => BodyKind::Rock,
            (.., true) => BodyKind::Derelict,
            _ => continue,
        };
        let at = transform.translation().truncate();
        report.drawn_at.insert(entity, at);
        if let Some(before) = drawn_before.get(&entity) {
            let off = (at - before).distance(velocity.0 * frame.as_secs_f32());
            report.jitter.entry(kind).or_default().push(off);
        }
    }
}

fn print_report(
    report: Res<MotionReport>,
    prediction: Res<PredictionMetrics>,
    mut commands: Commands,
) {
    if report.match_time < report.after {
        return;
    }
    println!("motion report");
    println!("  work_ms          {}", spread(&report.work_ms));
    println!("  frame_ms         {}", spread(&report.frame_ms));
    for kind in [
        BodyKind::OwnShip,
        BodyKind::OtherPlayer,
        BodyKind::AiShip,
        BodyKind::Rock,
        BodyKind::ClampedRock,
        BodyKind::Derelict,
    ] {
        if let Some(jitter) = report.jitter.get(&kind) {
            println!("  jitter_m {:<11} {}", format!("{kind:?}"), spread(jitter));
        }
    }
    println!(
        "  rollbacks        {} ({} ticks resimulated)",
        prediction.rollbacks, prediction.rollback_ticks
    );
    commands.remove_resource::<MotionReport>();
}

/// The median, the 95th and 99th percentile and the biggest of `samples`.
fn spread(samples: &[f32]) -> String {
    let mut sorted = samples.to_vec();
    sorted.sort_by(f32::total_cmp);
    let at = |share: f32| {
        let index = (sorted.len() as f32 * share) as usize;
        sorted
            .get(index.min(sorted.len().saturating_sub(1)))
            .copied()
            .unwrap_or(0.0)
    };
    format!(
        "p50 {:.4}  p95 {:.4}  p99 {:.4}  max {:.4}  (n {})",
        at(0.5),
        at(0.95),
        at(0.99),
        at(1.0),
        sorted.len()
    )
}
