//! Loose things floating in space that ships collect by flying close (or reeling them in
//! with the tractor beam; crystals they also draw in from a few metres away): crystals go to the [`Cargo`], items to the [`Inventory`], and a
//! weapon into the ship's [`Weapons`] in place of its standard cannon. A destroyed ship
//! drops everything it carries and every weapon it found as pickups.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::beam::TractorBeam;
use crate::crystal::{Cargo, CrystalConfig, Spill, spawn_crystal_pickups};
use crate::health::Destroyed;
use crate::item::{Inventory, ItemConfig, ItemKind};
use crate::match_loop::MatchState;
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive};
use crate::weapon::{WeaponKind, Weapons};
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
    /// Speed (m/s) at which items and weapons fly off a destroyed ship or out of a
    /// salvaged hatch whose contents don't fit the hold.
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
    Weapon(WeaponKind),
}

/// What a ship holds that pickups go into.
pub struct Hold<'a> {
    pub cargo: &'a Cargo,
    pub inventory: &'a Inventory,
    pub weapons: &'a Weapons,
}

impl Pickup {
    /// Whether a ship with this hold can take (some of) it.
    pub fn fits(&self, hold: Hold, config: &ItemConfig) -> bool {
        match *self {
            Pickup::Crystals { units } => units > 0 && hold.cargo.free() > 0,
            Pickup::Item(kind) => hold.inventory.has_room(kind, config),
            Pickup::Weapon(kind) => hold.weapons.can_equip(kind),
        }
    }

    /// Puts as much of it into the hold as fits; returns whether all of it went in.
    pub(crate) fn stow(
        &mut self,
        cargo: &mut Cargo,
        inventory: &mut Inventory,
        weapons: &mut Weapons,
        config: &ItemConfig,
    ) -> bool {
        match *self {
            Pickup::Crystals { ref mut units } => {
                let taken = (*units).min(cargo.free());
                cargo.units += taken;
                *units -= taken;
                *units == 0
            }
            Pickup::Item(kind) => inventory.add(kind, config),
            Pickup::Weapon(kind) => {
                let fits = weapons.can_equip(kind);
                if fits {
                    weapons.equip(kind);
                }
                fits
            }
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
                collect_pickups
                    .in_set(SimSet::Gameplay)
                    .after(crate::canister::extract),
            )
                .run_if(is_authoritative),
        )
        // On every instance, like any other force: pickups and cargo are predicted.
        // After crystals knocked off this tick exist, so they feel the pull like any other, and
        // after canisters filled or emptied holds, so the pull sees the room that is left.
        .add_systems(
            FixedUpdate,
            pull_crystals
                .in_set(SimSet::Gameplay)
                .after(crate::crystal::knock_off_crystals)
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

/// An item or weapon flying off from `origin`, which moves at `velocity`. It heads roughly
/// along `direction`, or anywhere if that is `Vec2::ZERO`.
pub(crate) fn spawn_thing_pickup(
    commands: &mut Commands,
    rng: &mut SimRng,
    config: &PickupConfig,
    thing: Thing,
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
    let (name, pickup) = match thing {
        Thing::Item(kind) => ("Item", Pickup::Item(kind)),
        Thing::Weapon(kind) => ("Weapon", Pickup::Weapon(kind)),
    };
    commands.spawn((
        Name::new(name),
        pickup,
        pickup_physics(config),
        Position(position),
        Rotation::IDENTITY,
        Transform::from_translation(position.extend(0.0)),
        LinearVelocity(velocity + heading * speed),
    ));
}

/// A single pickup that isn't crystals: an item or a weapon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Thing {
    Item(ItemKind),
    Weapon(WeaponKind),
}

/// A destroyed ship spills its cargo, items and the weapons it found.
pub(crate) fn drop_loot_of_destroyed_ships(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<PickupConfig>,
    crystal_config: Res<CrystalConfig>,
    mut destroyed: MessageReader<Destroyed>,
    mut ships: Query<
        (
            &mut Cargo,
            &mut Inventory,
            &mut Weapons,
            &Position,
            &LinearVelocity,
        ),
        With<Ship>,
    >,
) {
    for event in destroyed.read() {
        let Ok((mut cargo, mut inventory, mut weapons, position, velocity)) =
            ships.get_mut(event.entity)
        else {
            continue;
        };
        spawn_crystal_pickups(
            &mut commands,
            &mut rng,
            &config,
            &crystal_config,
            Spill {
                units: cargo.units,
                origin: position.0,
                velocity: velocity.0,
                direction: Vec2::ZERO,
            },
        );
        cargo.units = 0;
        let items = inventory.take_all().into_iter().map(Thing::Item);
        let found = weapons.take_found().into_iter().map(Thing::Weapon);
        for thing in items.chain(found) {
            spawn_thing_pickup(
                &mut commands,
                &mut rng,
                &config,
                thing,
                position.0,
                velocity.0,
                Vec2::ZERO,
            );
        }
    }
}

/// Crystal pickups near a ship whose hold has room are drawn towards it, faster the
/// closer they get, until [`collect_pickups`] takes them. Each goes to the nearest such
/// ship. One a tractor beam holds stays with the beam.
pub(crate) fn pull_crystals(
    config: Res<PickupConfig>,
    ships: Query<(&Cargo, &Position, &LinearVelocity), (With<Ship>, Without<ShipInactive>)>,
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
            Pickup::Crystals { units } if *units > 0 => {}
            Pickup::Crystals { .. } | Pickup::Item(_) | Pickup::Weapon(_) => continue,
        }
        if held.contains(&entity) {
            continue;
        }
        let here = forces.position();
        let nearest = ships
            .iter()
            .filter(|(cargo, ..)| cargo.free() > 0)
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

/// Ships pick up what comes close, as far as their hold takes it. Whatever doesn't fit
/// stays where it is.
pub(crate) fn collect_pickups(
    mut commands: Commands,
    config: Res<PickupConfig>,
    item_config: Res<ItemConfig>,
    mut ships: Query<
        (&mut Cargo, &mut Inventory, &mut Weapons, &Position),
        (With<Ship>, Without<ShipInactive>),
    >,
    mut pickups: Query<(Entity, &mut Pickup, &Position)>,
) {
    for (entity, mut pickup, position) in &mut pickups {
        for (mut cargo, mut inventory, mut weapons, ship_position) in &mut ships {
            let hold = Hold {
                cargo: &cargo,
                inventory: &inventory,
                weapons: &weapons,
            };
            if !pickup.fits(hold, &item_config)
                || position.distance(ship_position.0) > config.collect_radius
            {
                continue;
            }
            if pickup.stow(&mut cargo, &mut inventory, &mut weapons, &item_config) {
                commands.entity(entity).despawn();
                break;
            }
        }
    }
}
