//! GuardProbes (PLAN §9.4): buoys roaming squads drop, which scan like a player's probe
//! (§7.6), through shadow and fog but not rock, and report what they find to
//! [`GuardIntel`]. They hold where they were dropped and never run down, so from Search on
//! they pile up from the edge inwards, up to the alert's cap: a net that tightens as the
//! match goes on.
//!
//! A probe glows (a small [`LightSource`]), so it is seen from afar like a working sentry;
//! it can be shot down or towed away with the beam. Dropping and scanning are
//! authoritative; the body is predicted like a rock's.

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use super::intel::{GuardContact, GuardIntel, IntelSource};
use super::squad::{GuardSquad, SquadTask};
use super::{GuardConfig, GuardShip};
use crate::SimTick;
use crate::arena::{ArenaConfig, ArenaPart};
use crate::breakup::Breakable;
use crate::health::{Destroyed, Health};
use crate::light::{LightSource, Observable};
use crate::match_loop::{MatchState, RunningMatch};
use crate::ship::{Ship, ShipInactive};
use crate::slice::CrossSection;

/// A Guards' buoy: it scans every [`GuardConfig::probe_scan_interval_ticks`] from when it
/// was dropped.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(Observable, Breakable = Breakable::GuardProbe, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct GuardProbe {
    pub dropped_tick: u64,
    /// The last scan that found a ship, so players see it flash.
    pub found_tick: Option<u64>,
}

impl GuardProbe {
    /// Whether it scans at `tick`.
    pub fn scans(&self, tick: u64, config: &GuardConfig) -> bool {
        tick >= self.dropped_tick
            && (tick - self.dropped_tick)
                .is_multiple_of(config.probe_scan_interval_ticks.max(1) as u64)
    }
}

/// Physics and glow of a GuardProbe: a heavy, damped body that drifts to a stop where it is
/// left. Network clients add this to replicated probes (the light is derived, not sent).
pub fn guard_probe_body(config: &GuardConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::circle(config.probe_radius),
        ColliderDensity(config.probe_density),
        LinearDamping(config.probe_damping),
        AngularDamping(config.probe_damping),
        LightSource {
            pool_radius: config.probe_glow_radius,
            cone_direction: Vec2::Y,
            cone_range: 0.0,
            cone_half_angle: 0.0,
        },
    )
}

/// A GuardProbe at `position`, scanning from `tick`.
pub fn spawn_guard_probe(
    commands: &mut Commands,
    config: &GuardConfig,
    position: Vec2,
    tick: u64,
) -> Entity {
    commands
        .spawn((
            Name::new("Guard probe"),
            GuardProbe {
                dropped_tick: tick,
                found_tick: None,
            },
            guard_probe_body(config),
            Health::new(config.probe_health),
            Position(position),
            Rotation::IDENTITY,
            Transform::from_translation(position.extend(0.0)),
        ))
        .id()
}

/// A roaming squad's leader drops a probe behind it while the alert's cap allows, far
/// enough inside the edge and from every other probe, so they spread into a net.
#[allow(clippy::too_many_arguments)]
pub(crate) fn drop_probes(
    mut commands: Commands,
    tick: Res<SimTick>,
    running: Option<Res<RunningMatch>>,
    config: Res<GuardConfig>,
    arena: Res<ArenaConfig>,
    spatial: SpatialQuery,
    squads: Query<&GuardSquad>,
    leaders: Query<(&Position, &LinearVelocity), (With<GuardShip>, Without<ShipInactive>)>,
    probes: Query<&Position, With<GuardProbe>>,
) {
    let Some(stage) = running
        .and_then(|running| running.guard_alert(&config, tick.0))
        .and_then(|alert| alert.stage(&config))
    else {
        return;
    };
    let mut placed: Vec<Vec2> = probes.iter().map(|position| position.0).collect();
    let clearance = Collider::circle(config.probe_radius + 0.5);
    for squad in &squads {
        if placed.len() >= stage.probes {
            return;
        }
        let SquadTask::Roam { .. } = squad.task else {
            continue;
        };
        let Some((leader, velocity)) = squad
            .members
            .first()
            .and_then(|&leader| leaders.get(leader).ok())
        else {
            continue;
        };
        let behind = -velocity.0.try_normalize().unwrap_or(Vec2::ZERO);
        let at = leader.0 + behind * config.probe_drop_behind;
        let inside_edge = arena.is_inside(ArenaPart::Whole, at, config.probe_edge_clearance);
        let spaced = placed
            .iter()
            .all(|probe| probe.distance(at) >= config.probe_spacing);
        if !inside_edge
            || !spaced
            || !spatial
                .shape_intersections(&clearance, at, 0.0, &SpatialQueryFilter::default())
                .is_empty()
        {
            continue;
        }
        spawn_guard_probe(&mut commands, &config, at, tick.0);
        placed.push(at);
    }
}

/// Every scan, each probe reports the active ships within its scan range that no rock
/// hides from it to [`GuardIntel`]. Light and fog don't matter to the scan, only rocks.
#[allow(clippy::type_complexity)]
pub(crate) fn scan_guard_probes(
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    spatial: SpatialQuery,
    sections: Query<(), With<CrossSection>>,
    mut intel: ResMut<GuardIntel>,
    mut probes: Query<(Entity, &mut GuardProbe, &Position)>,
    ships: Query<
        (Entity, &Position, &LinearVelocity),
        (With<Ship>, Without<GuardShip>, Without<ShipInactive>),
    >,
) {
    let range_squared = config.probe_scan_range * config.probe_scan_range;
    for (probe, mut guard_probe, here) in &mut probes {
        if !guard_probe.scans(tick.0, &config) {
            continue;
        }
        let mut found = false;
        for (ship, position, velocity) in &ships {
            if position.0.distance_squared(here.0) > range_squared {
                continue;
            }
            let filter = SpatialQueryFilter::from_excluded_entities([probe, ship]);
            if crate::light::blocked_by_cross_section(
                &spatial, &sections, here.0, position.0, &filter,
            ) {
                continue;
            }
            intel.report(GuardContact {
                ship,
                position: position.0,
                velocity: velocity.0,
                tick: tick.0,
                source: IntelSource::Probed { by: probe },
            });
            found = true;
        }
        if found {
            guard_probe.found_tick = Some(tick.0);
        }
    }
}

/// Probes shot down are gone.
pub(crate) fn retire_guard_probes(
    mut commands: Commands,
    mut destroyed: MessageReader<Destroyed>,
    probes: Query<(), With<GuardProbe>>,
) {
    for event in destroyed.read() {
        if probes.contains(event.entity) {
            commands.entity(event.entity).despawn();
        }
    }
}
