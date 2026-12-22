//! The sentries a pilot knows of. It remembers one it has seen for a while, as a player
//! would: a rock with a gun on it is no safer once it is out of sight.

use avian2d::prelude::*;
use bevy::prelude::*;

use crate::SimTick;
use crate::TICK_HZ;
use crate::light::Sight;
use crate::sentry::{Sentry, SentryConfig};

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
        &'static Sentry,
        &'static Position,
        &'static Rotation,
        &'static LinearVelocity,
        &'static AngularVelocity,
    ),
>;

impl KnownSentry {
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

/// Brings `known` up to date with what the pilot sees: new ones, where they are now, and
/// which have gone dead.
pub(super) fn remember_sentries(
    known: &mut Vec<KnownSentry>,
    sight: &Sight,
    sentries: &SentryQuery,
    tick: SimTick,
    memory_ticks: u32,
) {
    known.retain(|sentry| {
        !sight.visible.contains(&sentry.entity) && tick.0 < sentry.seen_tick + memory_ticks as u64
    });
    known.extend(sight.visible.iter().filter_map(|&entity| {
        let (sentry, position, rotation, velocity, spin) = sentries.get(entity).ok()?;
        match sentry {
            Sentry::Active { .. } => Some(KnownSentry {
                entity,
                seen_tick: tick.0,
                seen_at: position.0,
                velocity: velocity.0,
                facing: rotation.as_radians(),
                spin: spin.0,
            }),
            Sentry::Dead => None,
        }
    }));
}
