//! Break-ups: how anything that vanishes when it is destroyed (drones, probes, nests, canisters,
//! transports, ...) leaves behind what broke, where, how big it was and how it was moving, for
//! the clients to show it coming apart (PLAN §6.6).
//!
//! - What breaks up requires a [`Breakable`]. That is all a new kind of thing needs here; the
//!   client's effect for it follows from the exhaustive match on the enum.
//! - What goes out with a blast (mines, seekers) leaves an
//!   [`Explosion`](crate::explosion::Explosion) instead, and ships ([`crate::ship_end`]),
//!   the arena's sentries and rocks have ends of their own.
//! - A [`Breakup`] is a short-lived entity rather than a message, for the same reasons as an
//!   `Explosion`. A client can't go by the thing's despawn: things also despawn there when its
//!   ships stop perceiving them, when a battery runs flat and when the match ends.
//! - Its sparks light it up for as long as it lasts: anyone with line of sight to the spot sees
//!   it (PLAN §7.3), nobody else does. Only a transport's is seen by everyone, like the transport,
//!   and heard as far as an explosion, as the clients show it as one.

use std::f32::consts::PI;

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::health::{Destroyed, PartBroken};
use crate::light::{Exposure, Observable};
use crate::match_loop::MatchState;
use crate::rig::RigKind;
use crate::ship_stats::ShipStats;
use crate::{SimSet, SimTick, is_authoritative};

/// How long (ticks) a [`Breakup`] stays around: long enough to replicate and be shown.
pub const BREAKUP_TICKS: u64 = 32;

/// How far (m) a break-up can be heard, by players only: it is no
/// [`NoiseKind`](crate::noise::NoiseKind), as the shots and explosions that break things are. A transport's is a
/// [`NoiseKind::Explosion`](crate::noise::NoiseKind::Explosion).
pub const BREAKUP_HEARING_RANGE: f32 = 50.0;

/// What breaks up when it is destroyed, required by the component that makes it what it is.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[reflect(Component)]
pub enum Breakable {
    Grappler,
    Scavenger,
    /// A canister depot's, a synthesizer's or a ship's drone.
    Collector,
    Nest,
    Canister,
    /// An engine, a pair of jets or a cargo pod of a ship that flies on without it.
    ShipPart,
    Rig(RigKind),
    CanisterDepot,
    Synthesizer,
    /// A ship's. The arena's stay as wrecks.
    Sentry,
    Probe,
    Decoy,
    GuardProbe,
    GuardScout,
    /// The empty derelict of a destroyed ship ([`crate::ship_end`]).
    DerelictShip,
    /// Goes up in a big explosion, with the ship in its arms.
    Transport,
}

/// Something broke up here, at its `Position`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(Observable, Exposure, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Breakup {
    pub of: Breakable,
    /// How it was moving (m/s).
    pub velocity: Vec2,
    /// Radius (m) of a disc as big as it was.
    pub radius: f32,
    /// Despawned at this tick.
    pub until_tick: u64,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Breakable>()
        .register_type::<Breakup>()
        .add_systems(
            FixedUpdate,
            (
                // Before `Destruction` despawns what was destroyed.
                break_up_destroyed
                    .in_set(SimSet::Damage)
                    .after(crate::health::apply_damage),
                break_up_ship_parts
                    .in_set(SimSet::Damage)
                    .after(crate::health::apply_damage),
                expire_breakups.in_set(SimSet::Destruction),
            )
                .run_if(is_authoritative),
        );
}

fn break_up_destroyed(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut destroyed: MessageReader<Destroyed>,
    breakables: Query<(&Breakable, &Position, Option<&LinearVelocity>, &Collider)>,
) {
    for event in destroyed.read() {
        let Ok((&of, position, velocity, collider)) = breakables.get(event.entity) else {
            continue;
        };
        // At a density of 1, the mass is the area.
        let area = collider.mass(1.0);
        let velocity = velocity.map_or(Vec2::ZERO, |velocity| velocity.0);
        spawn_breakup(&mut commands, *tick, of, position.0, velocity, area);
    }
}

/// A part of a ship breaks where it sits; it stays on the ship, dead.
fn break_up_ship_parts(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut broken: MessageReader<PartBroken>,
    ships: Query<(&ShipStats, &Position, &Rotation, &LinearVelocity)>,
) {
    for event in broken.read() {
        let Ok((stats, position, rotation, velocity)) = ships.get(event.ship) else {
            continue;
        };
        let part = &stats.breakable_parts[event.part];
        spawn_breakup(
            &mut commands,
            *tick,
            Breakable::ShipPart,
            position.0 + *rotation * part.centre,
            velocity.0,
            part.size.element_product(),
        );
    }
}

/// Leaves a [`Breakup`] of something `area` (m²) big. Only for what breaks without being
/// [`Destroyed`] as an entity of its own, like a canister on its mount.
pub(crate) fn spawn_breakup(
    commands: &mut Commands,
    tick: SimTick,
    of: Breakable,
    at: Vec2,
    velocity: Vec2,
    area: f32,
) {
    let until_tick = tick.0 + BREAKUP_TICKS;
    commands.spawn((
        Name::new("Breakup"),
        Breakup {
            of,
            velocity,
            radius: (area / PI).sqrt(),
            until_tick,
        },
        Exposure { until_tick },
        Position(at),
        Transform::from_translation(at.extend(0.0)),
    ));
}

fn expire_breakups(
    mut commands: Commands,
    tick: Res<SimTick>,
    breakups: Query<(Entity, &Breakup)>,
) {
    for (entity, breakup) in &breakups {
        if tick.0 >= breakup.until_tick {
            commands.entity(entity).despawn();
        }
    }
}
