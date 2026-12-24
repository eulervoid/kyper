//! Materials (`docs/PLAN.md` §12.4): what the station's fabricators are built from and make things
//! of (`kyper_profile::source`), each tied to a place.
//!
//! - **Scrap** and **electronics** lie in the hatches of derelicts, beside what else is in
//!   there ([`crate::salvage`]).
//! - A **drone core** is left where a seeker, sentry, grappler, scavenger nest or Guard scout is
//!   destroyed ([`drop_drone_cores`]).

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::grappler::Grappler;
use crate::guards::GuardScout;
use crate::health::Destroyed;
use crate::pickup::{Pickup, PickupConfig, spawn_pickup};
use crate::scavenger::Nest;
use crate::seeker::Seeker;
use crate::sentry::{Sentry, SentryConfig};
use crate::{SimSet, is_authoritative};

#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum MaterialKind {
    /// Plating and struts, mostly from old wrecks.
    Scrap,
    /// Mostly from satellites.
    Electronics,
    /// The brain of a machine that flew or aimed by itself.
    DroneCore,
}

impl MaterialKind {
    /// From the most valuable down.
    pub const BY_WORTH: [MaterialKind; 3] = [
        MaterialKind::DroneCore,
        MaterialKind::Electronics,
        MaterialKind::Scrap,
    ];

    /// Credits one sells for at the base station: the one source of its value, which
    /// `kyper_profile::price` follows.
    pub fn credits(self) -> u32 {
        match self {
            MaterialKind::Scrap => 5,
            MaterialKind::Electronics => 15,
            MaterialKind::DroneCore => 50,
        }
    }
}

/// Materials by kind: what a hold, a hatch or a haul holds.
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Materials {
    scrap: u32,
    electronics: u32,
    drone_cores: u32,
}

impl Materials {
    pub const NONE: Materials = Materials {
        scrap: 0,
        electronics: 0,
        drone_cores: 0,
    };

    /// `units` of `kind`.
    pub fn of(kind: MaterialKind, units: u32) -> Self {
        let mut materials = Self::NONE;
        *materials.units_mut(kind) = units;
        materials
    }

    /// Units of `kind`.
    pub fn units_of(&self, kind: MaterialKind) -> u32 {
        match kind {
            MaterialKind::Scrap => self.scrap,
            MaterialKind::Electronics => self.electronics,
            MaterialKind::DroneCore => self.drone_cores,
        }
    }

    fn units_mut(&mut self, kind: MaterialKind) -> &mut u32 {
        match kind {
            MaterialKind::Scrap => &mut self.scrap,
            MaterialKind::Electronics => &mut self.electronics,
            MaterialKind::DroneCore => &mut self.drone_cores,
        }
    }

    pub fn is_empty(&self) -> bool {
        *self == Self::NONE
    }

    /// Credits they sell for.
    pub fn credits(&self) -> u32 {
        self.kinds()
            .map(|(kind, units)| units * kind.credits())
            .sum()
    }

    /// The kinds there are, the most valuable first, with their units.
    pub fn kinds(&self) -> impl Iterator<Item = (MaterialKind, u32)> + use<> {
        let materials = *self;
        MaterialKind::BY_WORTH
            .into_iter()
            .map(move |kind| (kind, materials.units_of(kind)))
            .filter(|(_, units)| *units > 0)
    }

    pub fn add(&mut self, other: Materials) {
        for (kind, units) in other.kinds() {
            *self.units_mut(kind) += units;
        }
    }

    /// Takes out up to `units` of `kind`; returns how many it did.
    pub fn take_of(&mut self, kind: MaterialKind, units: u32) -> u32 {
        let held = self.units_mut(kind);
        let taken = units.min(*held);
        *held -= taken;
        taken
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<MaterialKind>()
        .register_type::<Materials>()
        .add_systems(
            FixedUpdate,
            // Before `Destruction` despawns what was destroyed.
            drop_drone_cores
                .in_set(SimSet::Damage)
                .after(crate::health::apply_damage)
                .run_if(is_authoritative),
        );
}

/// What flies or aims by itself leaves its core where it is destroyed. A seeker that goes off at
/// a ship or a rock wasn't destroyed: nothing is left of it.
#[allow(clippy::type_complexity)]
fn drop_drone_cores(
    mut commands: Commands,
    config: Res<PickupConfig>,
    sentry_config: Res<SentryConfig>,
    mut destroyed: MessageReader<Destroyed>,
    machines: Query<
        (&Position, &Rotation, Option<&LinearVelocity>, Has<Sentry>),
        Or<(
            With<Seeker>,
            With<Sentry>,
            With<Grappler>,
            With<Nest>,
            With<GuardScout>,
        )>,
    >,
) {
    for event in destroyed.read() {
        let Ok((position, rotation, velocity, is_sentry)) = machines.get(event.entity) else {
            continue;
        };
        let velocity = velocity.map_or(Vec2::ZERO, |velocity| velocity.0);
        // A sentry stays as a wreck, so its core comes off the side away from the rock.
        let (offset, push) = match is_sentry {
            true => {
                let outward = *rotation * Vec2::Y;
                let clearance = sentry_config.body.half_size.y + config.radius * 1.5;
                (outward * clearance, outward * config.drop_speed * 0.3)
            }
            false => (Vec2::ZERO, Vec2::ZERO),
        };
        spawn_pickup(
            &mut commands,
            &config,
            Pickup::Material(MaterialKind::DroneCore),
            position.0 + offset,
            velocity + push,
        );
    }
}
