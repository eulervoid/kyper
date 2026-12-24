use avian2d::prelude::{Position, Rotation};
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::SimSet;
use crate::canister::CanisterConfig;
use crate::canister_mount::{CanisterKnockedLoose, CanisterMounts};
use crate::part_damage::{PartConditions, ShipHit, damage_parts};
use crate::ship_stats::{ModuleConfig, ShipStats};

/// How much damage something takes before it is destroyed. A ship's is what its main parts
/// take in all ([`ShipStats::main_strength`]); its engines, jets and cargo pods also have a
/// condition each ([`PartConditions`]).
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

    /// Whether nothing is left of it: destroyed, broken.
    pub fn is_gone(&self) -> bool {
        self.current <= 0.0
    }

    /// How much is missing.
    pub fn damage(&self) -> f32 {
        (self.max - self.current).max(0.0)
    }
}

/// A shield over what is fragile, a ship's parts or a transport's hull. Takes every hit while
/// it has charge; the hit that empties it goes no further. Never recharges on its own.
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

/// Parts of a body that take hits in place of its hull once its shield is down, each with
/// its own health: a transport's cargo containers. A part whose health is gone no longer
/// covers the hull.
#[derive(Component, Reflect, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct HitZones(pub Vec<HitZone>);

#[derive(Reflect, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HitZone {
    /// Where it is, in the body's frame.
    pub area: Rect,
    pub health: Health,
}

/// Hits this far (m) outside a zone still land in it: a shot's hit point lies on the
/// collider's outline, which the zones share.
const HIT_ZONE_MARGIN: f32 = 0.05;

impl HitZones {
    /// The intact zone that `local` (in the body's frame) lands in.
    fn struck(&self, local: Vec2) -> Option<usize> {
        self.0.iter().position(|zone| {
            zone.health.current > 0.0 && zone.area.inflate(HIT_ZONE_MARGIN).contains(local)
        })
    }
}

/// Request to damage an entity. `point`/`direction` are world space and describe the hit,
/// so destruction can react to where and how something was hit.
#[derive(Message, Clone, Copy, Debug)]
pub struct Damage {
    pub target: Entity,
    /// To a shield with charge left; past it, [`Damage::past_shield`].
    pub amount: f32,
    pub kind: DamageKind,
    pub point: Vec2,
    pub direction: Vec2,
    pub area: HitArea,
    pub source: Option<Entity>,
}

impl Damage {
    /// What it does to whatever isn't a shield: parts, hulls, rocks, canisters.
    pub fn past_shield(&self) -> f32 {
        match self.kind {
            DamageKind::Force | DamageKind::Collision { .. } => self.amount,
            DamageKind::Ion { hull_damage } => hull_damage,
        }
    }
}

/// What a hit is made of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DamageKind {
    /// Shots and blasts: as hard on a shield as past it.
    Force,
    /// Like `Force`, from running into something.
    Collision { closed_in: ClosedIn },
    /// An ion cannon's shot: made for shields, past them it does only `hull_damage`, slows the
    /// ship's engines ([`EnginesStruck`]) and never blows it up
    /// ([`ShipEndConfig::end`](crate::ship_end::ShipEndConfig::end)).
    Ion { hull_damage: f32 },
}

/// Which side of a collision did more of the closing in, and so brought it about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClosedIn {
    Source,
    Target,
}

/// How much of a ship a hit lands on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HitArea {
    /// The part at its point: a shot, a rock.
    Point,
    /// Every part in reach shares the hit: a blast round `centre` (world space).
    Blast { centre: Vec2, radius: f32 },
}

/// Sent once when an entity's health reaches zero, with the hit that did it.
#[derive(Message, Clone, Copy, Debug)]
pub struct Destroyed {
    pub entity: Entity,
    /// All the damage of the hit, more than was left to destroy.
    pub damage: f32,
    pub kind: DamageKind,
    pub area: HitArea,
    pub point: Vec2,
    pub direction: Vec2,
    pub source: Option<Entity>,
}

/// Sent once when a hit zone's health reaches zero.
#[derive(Message, Clone, Copy, Debug)]
pub struct HitZoneDestroyed {
    pub entity: Entity,
    /// Its index in the body's [`HitZones`].
    pub zone: usize,
    pub point: Vec2,
    pub direction: Vec2,
    pub source: Option<Entity>,
}

/// Sent once when a hit breaks a part of a ship.
#[derive(Message, Clone, Copy, Debug)]
pub struct PartBroken {
    pub ship: Entity,
    /// Its index in [`ShipStats::breakable_parts`].
    pub part: usize,
}

/// Sent when a hit empties a shield.
#[derive(Message, Clone, Copy, Debug)]
pub struct ShieldBroken {
    pub entity: Entity,
}

/// Sent when an ion shot reaches the hull of a ship, past its shield.
#[derive(Message, Clone, Copy, Debug)]
pub(crate) struct EnginesStruck {
    pub ship: Entity,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Health>()
        .register_type::<Shield>()
        .register_type::<HitZones>()
        .add_message::<Damage>()
        .add_message::<HitZoneDestroyed>()
        .add_message::<PartBroken>()
        .add_message::<ShieldBroken>()
        .add_message::<EnginesStruck>()
        .add_message::<Destroyed>()
        .add_systems(FixedUpdate, apply_damage.in_set(SimSet::Damage));
}

/// The single place damage lands: on a canister on a mount it strikes, which hangs outside
/// the shield; on the shield while it has charge, otherwise on a ship's parts
/// ([`damage_parts`]), or on the hit zone it strikes, if any, otherwise on the hull.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn apply_damage(
    modules: Res<ModuleConfig>,
    canister_config: Res<CanisterConfig>,
    mut damage: MessageReader<Damage>,
    mut health: Query<(
        &mut Health,
        Option<&mut Shield>,
        Option<(&mut HitZones, &Position, &Rotation)>,
        Option<(
            &mut CanisterMounts,
            &mut PartConditions,
            &ShipStats,
            &Position,
            &Rotation,
        )>,
    )>,
    mut shield_broken: MessageWriter<ShieldBroken>,
    mut engines_struck: MessageWriter<EnginesStruck>,
    mut zone_destroyed: MessageWriter<HitZoneDestroyed>,
    mut part_broken: MessageWriter<PartBroken>,
    mut knocked_loose: MessageWriter<CanisterKnockedLoose>,
    mut destroyed: MessageWriter<Destroyed>,
) {
    for hit in damage.read() {
        let Ok((mut hp, shield, zones, ship)) = health.get_mut(hit.target) else {
            continue;
        };
        if hp.current <= 0.0 {
            continue; // already destroyed this tick
        }
        let mut ship = ship;
        if let Some((mounts, _, stats, position, rotation)) = &mut ship {
            let local = rotation.inverse() * (hit.point - position.0);
            if let Some(mount) = mounts.struck(stats, &canister_config, local)
                && let Some(mut canister) = mounts.release(mount)
            {
                canister.health.current = (canister.health.current - hit.past_shield()).max(0.0);
                let centre =
                    stats.canister_mounts[mount].canister_centre(canister_config.half_size);
                knocked_loose.write(CanisterKnockedLoose {
                    ship: hit.target,
                    mount,
                    canister,
                    position: position.0 + *rotation * centre,
                    direction: hit.direction,
                });
                continue;
            }
        }
        if let Some(mut shield) = shield.filter(|shield| !shield.is_broken()) {
            shield.charge -= hit.amount;
            if shield.is_broken() {
                // The breaking hit doesn't carry over to the hull.
                shield.charge = 0.0;
                shield_broken.write(ShieldBroken { entity: hit.target });
            }
            continue;
        }
        if let Some((mut zones, position, rotation)) = zones
            && let Some(index) = zones.struck(rotation.inverse() * (hit.point - position.0))
        {
            let zone = &mut zones.0[index];
            zone.health.current -= hit.past_shield();
            if zone.health.current <= 0.0 {
                zone.health.current = 0.0;
                zone_destroyed.write(HitZoneDestroyed {
                    entity: hit.target,
                    zone: index,
                    point: hit.point,
                    direction: hit.direction,
                    source: hit.source,
                });
            }
            continue;
        }
        if let Some((_, mut conditions, stats, position, rotation)) = ship {
            match hit.kind {
                DamageKind::Ion { .. } => {
                    engines_struck.write(EnginesStruck { ship: hit.target });
                }
                DamageKind::Force | DamageKind::Collision { .. } => {}
            }
            let hit = ShipHit::new(hit, position, rotation);
            for part in damage_parts(&hit, stats, &modules, &mut conditions, &mut hp) {
                part_broken.write(PartBroken {
                    ship: hit.ship,
                    part,
                });
            }
        } else {
            hp.current -= hit.past_shield();
        }
        if hp.current <= 0.0 {
            destroyed.write(Destroyed {
                entity: hit.target,
                damage: hit.past_shield(),
                kind: hit.kind,
                area: hit.area,
                point: hit.point,
                direction: hit.direction,
                source: hit.source,
            });
        }
    }
}
