//! The sentries a pilot knows of. It remembers one it has seen for a while, as a player
//! would: a rock with a gun on it is no safer once it is out of sight. Sentries of other ships
//! count only while they are hostile to it.

use avian2d::prelude::*;
use bevy::prelude::*;

use crate::SimTick;
use crate::TICK_HZ;
use crate::light::Sight;
use crate::machine::Machine;
use crate::sentry::{HostileTo, Sentry, SentryConfig, endangers};

/// A sentry as a pilot last saw it.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct KnownSentry {
    pub entity: Entity,
    seen_tick: u64,
    seen_at: Vec2,
    velocity: Vec2,
    /// Angle (rad) of the middle of its field of fire, from `+Y`.
    facing: f32,
    /// How fast its rock turns it (rad/s).
    spin: f32,
}

pub(super) type SentryQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Machine,
        &'static HostileTo,
        &'static Position,
        &'static Rotation,
        &'static LinearVelocity,
        &'static AngularVelocity,
    ),
    With<Sentry>,
>;

impl KnownSentry {
    /// The sentry `entity` as the pilot sees it now.
    pub(super) fn seen(
        entity: Entity,
        tick: SimTick,
        position: &Position,
        rotation: &Rotation,
        velocity: &LinearVelocity,
        spin: &AngularVelocity,
    ) -> Self {
        Self {
            entity,
            seen_tick: tick.0,
            seen_at: position.0,
            velocity: velocity.0,
            facing: rotation.as_radians(),
            spin: spin.0,
        }
    }

    /// Where it is by now, as far as its last sighting tells.
    pub fn position(&self, tick: SimTick) -> Vec2 {
        self.seen_at + self.velocity * self.secs_since(tick)
    }

    fn secs_since(&self, tick: SimTick) -> f32 {
        tick.0.saturating_sub(self.seen_tick) as f32 / TICK_HZ as f32
    }

    /// Whether `point` is, or gets within `secs`, in its range and field of fire.
    pub fn reaches(&self, config: &SentryConfig, tick: SimTick, point: Vec2, secs: f32) -> bool {
        // Room for a ship's hull and what it drifts.
        const MARGIN: f32 = 3.0;
        let offset = point - self.position(tick);
        if offset.length() > config.range + MARGIN {
            return false;
        }
        let facing = Rot2::radians(self.facing + self.spin * self.secs_since(tick)) * Vec2::Y;
        facing.angle_to(offset).abs() <= config.field_of_fire + 0.1 + self.spin.abs() * secs
    }
}

/// Brings `known` up to date with what the pilot named `pilot` sees: new ones, where they are
/// now, and which have gone dead. One that is no longer hostile to it, it forgets at once: it
/// knows what it did and when.
pub(super) fn remember_sentries(
    known: &mut Vec<KnownSentry>,
    pilot: &Name,
    sight: &Sight,
    sentries: &SentryQuery,
    tick: SimTick,
    memory_ticks: u32,
) {
    known.retain(|sentry| {
        let made_peace = sentries
            .get(sentry.entity)
            .is_ok_and(|(machine, hostile_to, ..)| !endangers(machine, hostile_to, pilot));
        !sight.visible.contains(&sentry.entity)
            && !made_peace
            && tick.0 < sentry.seen_tick + memory_ticks as u64
    });
    known.extend(sight.visible.iter().filter_map(|&entity| {
        let (machine, hostile_to, position, rotation, velocity, spin) =
            sentries.get(entity).ok()?;
        endangers(machine, hostile_to, pilot)
            .then(|| KnownSentry::seen(entity, tick, position, rotation, velocity, spin))
    }));
}
