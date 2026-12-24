//! Loose things floating in space. A ship takes the one its tractor beam holds into its
//! [`Hold`] ([`crate::inventory`]). Substances lie about in chunks of several units, everything
//! else one by one.

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::collision::CollisionLayer;
use crate::fitting::Module;
use crate::hold::{Hold, HoldConfig, Thing};
use crate::item::ItemKind;
use crate::match_loop::MatchState;
use crate::material::MaterialKind;
use crate::part_damage::DamagedPart;
use crate::substance::SubstanceKind;
use crate::valuable::Valuable;
use crate::weapon::WeaponKind;

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct PickupConfig {
    pub radius: f32,
    pub density: f32,
    /// Speed (m/s) at which items, weapons, modules and canisters fly off a destroyed ship.
    pub drop_speed: f32,
}

impl Default for PickupConfig {
    fn default() -> Self {
        Self {
            radius: 0.3,
            density: 250.0,
            drop_speed: 3.0,
        }
    }
}

/// A loose pickup floating in space.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running), PickupState)]
pub enum Pickup {
    /// A chunk of substances of one kind.
    Substances {
        kind: SubstanceKind,
        units: u32,
    },
    Item(ItemKind),
    Weapon(WeaponKind),
    /// A whole one.
    Module(Module),
    DamagedPart(DamagedPart),
    Valuable(Valuable),
    /// One of it.
    Material(MaterialKind),
}

/// Whether a pickup is still there for anyone. The authoritative instance despawns a stowed
/// one in the same tick; on a client it is as good as gone from the tick it predicts that,
/// until the server's despawn arrives. Not networked, but rolled back.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[reflect(Component)]
pub enum PickupState {
    #[default]
    Loose,
    /// A ship took it into its hold.
    Stowed,
}

/// One `thing`, loose.
impl From<Thing> for Pickup {
    fn from(thing: Thing) -> Self {
        match thing {
            Thing::Item(kind) => Pickup::Item(kind),
            Thing::Weapon(kind) => Pickup::Weapon(kind),
            Thing::Module(module) => Pickup::Module(module),
            Thing::DamagedPart(part) => Pickup::DamagedPart(part),
            Thing::Valuable(kind) => Pickup::Valuable(kind),
            Thing::Material(kind) => Pickup::Material(kind),
            Thing::Substance(kind) => Pickup::Substances { kind, units: 1 },
        }
    }
}

impl Pickup {
    /// What it is, or for substances, what each unit of it is.
    pub fn thing(&self) -> Thing {
        match *self {
            Pickup::Substances { kind, .. } => Thing::Substance(kind),
            Pickup::Item(kind) => Thing::Item(kind),
            Pickup::Weapon(kind) => Thing::Weapon(kind),
            Pickup::Module(module) => Thing::Module(module),
            Pickup::DamagedPart(part) => Thing::DamagedPart(part),
            Pickup::Valuable(kind) => Thing::Valuable(kind),
            Pickup::Material(kind) => Thing::Material(kind),
        }
    }

    /// How many of its [`thing`](Self::thing) it is: only substances come several together.
    pub fn units(&self) -> u32 {
        match *self {
            Pickup::Substances { units, .. } => units,
            Pickup::Item(_)
            | Pickup::Weapon(_)
            | Pickup::Module(_)
            | Pickup::DamagedPart(_)
            | Pickup::Valuable(_)
            | Pickup::Material(_) => 1,
        }
    }

    /// Whether a ship with this hold can take it, or some units of it.
    pub fn fits(&self, hold: &Hold, config: &HoldConfig) -> bool {
        hold.fits(self.thing(), config)
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<PickupConfig>()
        .register_type::<Pickup>()
        .register_type::<PickupState>()
        .init_resource::<PickupConfig>();
}

/// Physics of a pickup. Network clients add this to replicated pickups.
pub fn pickup_physics(config: &PickupConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::circle(config.radius),
        ColliderDensity(config.density),
        CollisionLayer::pickup(),
        // A touch of drag so spilled pickups don't scatter across the whole arena.
        LinearDamping(0.3),
        AngularDamping(0.3),
    )
}

/// A pickup at `position`, moving at `velocity`.
pub(crate) fn spawn_pickup<'a>(
    commands: &'a mut Commands,
    config: &PickupConfig,
    pickup: Pickup,
    position: Vec2,
    velocity: Vec2,
) -> EntityCommands<'a> {
    let name = match pickup {
        Pickup::Substances { .. } => "Substance",
        Pickup::Item(_) => "Item",
        Pickup::Weapon(_) => "Weapon",
        Pickup::Module(_) => "Module",
        Pickup::DamagedPart(_) => "Damaged part",
        Pickup::Valuable(_) => "Valuable",
        Pickup::Material(_) => "Material",
    };
    commands.spawn((
        Name::new(name),
        pickup,
        pickup_physics(config),
        Position(position),
        Rotation::IDENTITY,
        Transform::from_translation(position.extend(0.0)),
        LinearVelocity(velocity),
    ))
}
