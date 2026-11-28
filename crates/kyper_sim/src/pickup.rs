//! Loose things floating in space that ships collect by flying close (or reeling them in
//! with the tractor beam): crystals go to the [`Cargo`], items to the [`Inventory`]. A
//! destroyed ship drops everything it carries as pickups.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::crystal::{Cargo, CrystalConfig, Spill, spawn_crystal_pickups};
use crate::health::Destroyed;
use crate::item::{Inventory, ItemConfig, ItemKind};
use crate::match_loop::MatchState;
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive};
use crate::{SimSet, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct PickupConfig {
    /// Distance (m) from a ship's centre at which pickups are collected.
    pub collect_radius: f32,
    pub radius: f32,
    pub density: f32,
    /// Speed (m/s) at which items fly off a destroyed ship or out of a salvaged hatch.
    pub drop_speed: f32,
}

impl Default for PickupConfig {
    fn default() -> Self {
        Self {
            collect_radius: 1.8,
            radius: 0.3,
            density: 1.0,
            drop_speed: 3.0,
        }
    }
}

/// A loose pickup floating in space.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub enum Pickup {
    Crystals { units: u32 },
    Item(ItemKind),
}

impl Pickup {
    /// Whether a ship with this cargo and inventory can take (some of) it.
    pub fn fits(&self, cargo: &Cargo, inventory: &Inventory, config: &ItemConfig) -> bool {
        match *self {
            Pickup::Crystals { units } => units > 0 && cargo.free() > 0,
            Pickup::Item(kind) => inventory.has_room(kind, config),
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<PickupConfig>()
        .register_type::<Pickup>()
        .init_resource::<PickupConfig>()
        .add_systems(
            FixedUpdate,
            (
                drop_loot_of_destroyed_ships
                    .in_set(SimSet::Destruction)
                    .after(crate::transport::shoot_down_transports),
                collect_pickups.in_set(SimSet::Gameplay).after(crate::canister::extract),
            )
                .run_if(is_authoritative),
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

/// An item flying off from `origin`, which moves at `velocity`. It heads roughly along
/// `direction`, or anywhere if that is `Vec2::ZERO`.
pub(crate) fn spawn_item_pickup(
    commands: &mut Commands,
    rng: &mut SimRng,
    config: &PickupConfig,
    kind: ItemKind,
    origin: Vec2,
    velocity: Vec2,
    direction: Vec2,
) {
    let heading = if direction == Vec2::ZERO {
        Vec2::from_angle(rng.random_range(0.0..TAU))
    } else {
        Vec2::from_angle(rng.random_range(-0.6..0.6)).rotate(direction.normalize())
    };
    let position = origin + heading * rng.random_range(0.0..0.4);
    let speed = config.drop_speed * rng.random_range(0.5..1.0);
    commands.spawn((
        Name::new("Item"),
        Pickup::Item(kind),
        pickup_physics(config),
        Position(position),
        Rotation::IDENTITY,
        Transform::from_translation(position.extend(0.0)),
        LinearVelocity(velocity + heading * speed),
    ));
}

/// A destroyed ship spills its cargo and items.
pub(crate) fn drop_loot_of_destroyed_ships(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<PickupConfig>,
    crystal_config: Res<CrystalConfig>,
    mut destroyed: MessageReader<Destroyed>,
    mut ships: Query<(&mut Cargo, &mut Inventory, &Position, &LinearVelocity), With<Ship>>,
) {
    for event in destroyed.read() {
        let Ok((mut cargo, mut inventory, position, velocity)) = ships.get_mut(event.entity) else {
            continue;
        };
        spawn_crystal_pickups(&mut commands, &mut rng, &config, &crystal_config, Spill {
            units: cargo.units,
            origin: position.0,
            velocity: velocity.0,
            direction: Vec2::ZERO,
        });
        cargo.units = 0;
        for kind in inventory.take_all() {
            spawn_item_pickup(&mut commands, &mut rng, &config, kind, position.0, velocity.0, Vec2::ZERO);
        }
    }
}

/// Ships pick up what comes close, as far as their cargo and inventory hold. Whatever
/// doesn't fit stays where it is.
pub(crate) fn collect_pickups(
    mut commands: Commands,
    config: Res<PickupConfig>,
    item_config: Res<ItemConfig>,
    mut ships: Query<(&mut Cargo, &mut Inventory, &Position), (With<Ship>, Without<ShipInactive>)>,
    mut pickups: Query<(Entity, &mut Pickup, &Position)>,
) {
    for (entity, mut pickup, position) in &mut pickups {
        for (mut cargo, mut inventory, ship_position) in &mut ships {
            if !pickup.fits(&cargo, &inventory, &item_config)
                || position.distance(ship_position.0) > config.collect_radius
            {
                continue;
            }
            let used_up = match *pickup {
                Pickup::Crystals { ref mut units } => {
                    let taken = (*units).min(cargo.free());
                    cargo.units += taken;
                    *units -= taken;
                    *units == 0
                }
                Pickup::Item(kind) => inventory.add(kind, &item_config),
            };
            if used_up {
                commands.entity(entity).despawn();
                break;
            }
        }
    }
}
