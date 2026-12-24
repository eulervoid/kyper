//! Loose things floating in space. Ships collect crystals into their [`Hold`] by flying
//! close (or reeling them in with the tractor beam; they also draw them in from a few metres
//! away), as far as its capacity by weight takes them. Everything else they take
//! deliberately ([`crate::inventory`]).

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::beam::TractorBeam;
use crate::crystal::{CrystalKind, Crystals};
use crate::fitting::Module;
use crate::hold::{Hold, HoldConfig, Thing};
use crate::item::ItemKind;
use crate::match_loop::MatchState;
use crate::material::MaterialKind;
use crate::part_damage::DamagedPart;
use crate::ship::{Ship, ShipInactive};
use crate::valuable::Valuable;
use crate::weapon::WeaponKind;
use crate::{SimSet, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct PickupConfig {
    /// Distance (m) from a ship's centre at which pickups are collected.
    pub collect_radius: f32,
    /// Distance (m) from a ship's centre within which crystal pickups are drawn towards
    /// it while its hold has room.
    pub pull_radius: f32,
    /// Speed (m/s) relative to the ship at which a crystal is drawn in at the edge of the
    /// pull radius, and at the ship; in between it speeds up as it closes in.
    pub pull_speed_edge: f32,
    pub pull_speed_close: f32,
    /// Largest acceleration (m/s²) of the pull.
    pub pull_acceleration: f32,
    pub radius: f32,
    pub density: f32,
    /// Speed (m/s) at which items, weapons, modules and canisters fly off a destroyed ship.
    pub drop_speed: f32,
}

impl Default for PickupConfig {
    fn default() -> Self {
        Self {
            collect_radius: 1.8,
            pull_radius: 7.0,
            pull_speed_edge: 2.0,
            pull_speed_close: 12.0,
            pull_acceleration: 40.0,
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
    /// Crystals of one kind.
    Crystals {
        kind: CrystalKind,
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
            Thing::Crystal(kind) => Pickup::Crystals { kind, units: 1 },
        }
    }
}

impl Pickup {
    /// The thing a ship takes deliberately (`crate::inventory`): none for crystals, which it
    /// collects on contact.
    pub fn thing(&self) -> Option<Thing> {
        match *self {
            Pickup::Crystals { .. } => None,
            Pickup::Item(kind) => Some(Thing::Item(kind)),
            Pickup::Weapon(kind) => Some(Thing::Weapon(kind)),
            Pickup::Module(module) => Some(Thing::Module(module)),
            Pickup::DamagedPart(part) => Some(Thing::DamagedPart(part)),
            Pickup::Valuable(kind) => Some(Thing::Valuable(kind)),
            Pickup::Material(kind) => Some(Thing::Material(kind)),
        }
    }

    /// Whether a ship with this hold can take (some of) it.
    pub fn fits(&self, hold: &Hold, config: &HoldConfig) -> bool {
        match *self {
            Pickup::Crystals { units, .. } => units > 0 && hold.room_for_crystals(config) > 0,
            Pickup::Item(kind) => hold.fits(Thing::Item(kind), config),
            Pickup::Weapon(kind) => hold.fits(Thing::Weapon(kind), config),
            Pickup::Module(module) => hold.fits(Thing::Module(module), config),
            Pickup::DamagedPart(part) => hold.fits(Thing::DamagedPart(part), config),
            Pickup::Valuable(kind) => hold.fits(Thing::Valuable(kind), config),
            Pickup::Material(kind) => hold.fits(Thing::Material(kind), config),
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<PickupConfig>()
        .register_type::<Pickup>()
        .register_type::<PickupState>()
        .init_resource::<PickupConfig>()
        .add_systems(
            FixedUpdate,
            collect_pickups
                .in_set(SimSet::Gameplay)
                .after(crate::canister::transfer_canisters)
                .run_if(is_authoritative),
        )
        // On every instance, like any other force: pickups and cargo are predicted.
        // After canisters filled or emptied holds, so the pull sees the room that is left.
        .add_systems(
            FixedUpdate,
            pull_crystals
                .in_set(SimSet::Gameplay)
                .after(crate::canister::transfer_canisters)
                .before(collect_pickups),
        );
}

/// Physics of a pickup. Network clients add this to replicated pickups.
pub fn pickup_physics(config: &PickupConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::circle(config.radius),
        ColliderDensity(config.density),
        // A touch of drag so spilled pickups don't scatter across the whole arena.
        LinearDamping(0.3),
        AngularDamping(0.3),
    )
}

/// A pickup at `position`, moving at `velocity`.
pub(crate) fn spawn_pickup(
    commands: &mut Commands,
    config: &PickupConfig,
    pickup: Pickup,
    position: Vec2,
    velocity: Vec2,
) {
    let name = match pickup {
        Pickup::Crystals { .. } => "Crystal",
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
    ));
}

/// Crystal pickups near a ship whose hold has room are drawn towards it, faster the
/// closer they get, until [`collect_pickups`] takes them. Each goes to the nearest such
/// ship. One a tractor beam holds stays with the beam.
pub(crate) fn pull_crystals(
    config: Res<PickupConfig>,
    hold_config: Res<HoldConfig>,
    ships: Query<(&Hold, &Position, &LinearVelocity), (With<Ship>, Without<ShipInactive>)>,
    beams: Query<&TractorBeam>,
    mut pickups: Query<(Entity, &Pickup, Forces), Without<Ship>>,
) {
    let held: Vec<Entity> = beams
        .iter()
        .filter_map(|beam| match *beam {
            TractorBeam::Attached { target, .. } => Some(target),
            TractorBeam::Idle | TractorBeam::Searching { .. } | TractorBeam::Broken => None,
        })
        .collect();
    for (entity, pickup, mut forces) in &mut pickups {
        match pickup {
            Pickup::Crystals { units, .. } if *units > 0 => {}
            Pickup::Crystals { .. }
            | Pickup::Item(_)
            | Pickup::Weapon(_)
            | Pickup::Module(_)
            | Pickup::DamagedPart(_)
            | Pickup::Valuable(_)
            | Pickup::Material(_) => {
                continue;
            }
        }
        if held.contains(&entity) {
            continue;
        }
        let here = forces.position();
        let nearest = ships
            .iter()
            .filter(|(hold, ..)| hold.room_for_crystals(&hold_config) > 0)
            .map(|(_, position, velocity)| (position.0.distance(here), position.0, velocity.0))
            .filter(|(distance, ..)| *distance < config.pull_radius)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((distance, ship_position, ship_velocity)) = nearest else {
            continue;
        };
        let closeness = (1.0 - distance / config.pull_radius).clamp(0.0, 1.0);
        let speed = config
            .pull_speed_edge
            .lerp(config.pull_speed_close, closeness);
        let wanted = ship_velocity + (ship_position - here).normalize_or_zero() * speed;
        let change = wanted - forces.linear_velocity();
        // Close the gap within about a tenth of a second, as hard as the pull allows.
        let acceleration = (change * 10.0).clamp_length_max(config.pull_acceleration);
        forces.apply_linear_acceleration(acceleration);
    }
}

/// Ships collect the crystals that come close, as far as their hold takes them. Whatever
/// doesn't fit stays where it is. Items, weapons and modules are taken deliberately
/// ([`crate::inventory`]).
pub(crate) fn collect_pickups(
    mut commands: Commands,
    config: Res<PickupConfig>,
    hold_config: Res<HoldConfig>,
    mut ships: Query<(&mut Hold, &Position), (With<Ship>, Without<ShipInactive>)>,
    mut pickups: Query<(Entity, &mut Pickup, &Position)>,
) {
    for (entity, mut pickup, position) in &mut pickups {
        let Pickup::Crystals { kind, units } = &mut *pickup else {
            continue;
        };
        for (mut hold, ship_position) in &mut ships {
            if position.distance(ship_position.0) > config.collect_radius {
                continue;
            }
            *units -= hold
                .add_crystals(Crystals::of(*kind, *units), &hold_config)
                .units();
            if *units == 0 {
                commands.entity(entity).despawn();
                break;
            }
        }
    }
}
