use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::SimSet;

#[derive(Component, Reflect, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Health {
    pub current: f32,
    pub max: f32,
}

impl Health {
    pub fn new(max: f32) -> Self {
        Self { current: max, max }
    }

    pub fn fraction(&self) -> f32 {
        (self.current / self.max).clamp(0.0, 1.0)
    }
}

/// A ship's shield over its fragile hull ([`Health`]). Takes every hit while it has
/// charge; the hit that empties it deals no hull damage. Never recharges on its own.
#[derive(Component, Reflect, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Shield {
    pub charge: f32,
    pub max: f32,
}

impl Shield {
    pub fn new(max: f32) -> Self {
        Self { charge: max, max }
    }

    pub fn fraction(&self) -> f32 {
        (self.charge / self.max).clamp(0.0, 1.0)
    }

    pub fn is_broken(&self) -> bool {
        self.charge <= 0.0
    }
}

/// Scales the damage an entity takes (armour). Without it, damage applies in full.
#[derive(Component, Reflect, Clone, Copy, Debug, PartialEq)]
#[reflect(Component)]
pub struct DamageFactor(pub f32);

impl Default for DamageFactor {
    fn default() -> Self {
        Self(1.0)
    }
}

/// Request to damage an entity. `point`/`direction` are world space and describe the hit,
/// so destruction can react to where and how something was hit.
#[derive(Message, Clone, Copy, Debug)]
pub struct Damage {
    pub target: Entity,
    pub amount: f32,
    pub point: Vec2,
    pub direction: Vec2,
    pub source: Option<Entity>,
}

/// Sent once when an entity's health reaches zero.
#[derive(Message, Clone, Copy, Debug)]
pub struct Destroyed {
    pub entity: Entity,
    pub point: Vec2,
    pub direction: Vec2,
    pub source: Option<Entity>,
}

/// Sent when a hit empties a shield.
#[derive(Message, Clone, Copy, Debug)]
pub struct ShieldBroken {
    pub entity: Entity,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Health>()
        .register_type::<Shield>()
        .register_type::<DamageFactor>()
        .add_message::<Damage>()
        .add_message::<ShieldBroken>()
        .add_message::<Destroyed>()
        .add_systems(FixedUpdate, apply_damage.in_set(SimSet::Damage));
}

/// The single place damage lands: on the shield while it has charge, otherwise on the hull.
fn apply_damage(
    mut damage: MessageReader<Damage>,
    mut health: Query<(&mut Health, Option<&mut Shield>, Option<&DamageFactor>)>,
    mut shield_broken: MessageWriter<ShieldBroken>,
    mut destroyed: MessageWriter<Destroyed>,
) {
    for hit in damage.read() {
        let Ok((mut hp, shield, factor)) = health.get_mut(hit.target) else {
            continue;
        };
        if hp.current <= 0.0 {
            continue; // already destroyed this tick
        }
        let amount = hit.amount * factor.map_or(1.0, |factor| factor.0);
        if let Some(mut shield) = shield.filter(|shield| !shield.is_broken()) {
            shield.charge -= amount;
            if shield.is_broken() {
                // The breaking hit doesn't carry over to the hull.
                shield.charge = 0.0;
                shield_broken.write(ShieldBroken { entity: hit.target });
            }
            continue;
        }
        hp.current -= amount;
        if hp.current <= 0.0 {
            destroyed.write(Destroyed {
                entity: hit.target,
                point: hit.point,
                direction: hit.direction,
                source: hit.source,
            });
        }
    }
}
