//! Loose things floating in space that ships collect into their [`Hold`] by flying close
//! (or reeling them in with the tractor beam; crystals they also draw in from a few metres
//! away), as far as its capacity by weight takes them. A destroyed ship drops everything
//! it carries and its fitted weapon as pickups.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::beam::TractorBeam;
use crate::crystal::{CrystalConfig, CrystalKind, Crystals, Spill, spawn_crystal_pickups};
use crate::fitting::Module;
use crate::health::Destroyed;
use crate::hold::{Hold, HoldConfig, Thing};
use crate::item::ItemKind;
use crate::loadout::Loadout;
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
    /// Crystals of one kind.
    Crystals {
        kind: CrystalKind,
        units: u32,
    },
    Item(ItemKind),
    Weapon(WeaponKind),
    Module(Module),
}

impl Pickup {
    /// Whether a ship with this hold can take (some of) it.
    pub fn fits(&self, hold: &Hold, config: &HoldConfig) -> bool {
        match *self {
            Pickup::Crystals { units, .. } => units > 0 && hold.room_for_crystals(config) > 0,
            Pickup::Item(kind) => hold.fits(Thing::Item(kind), config),
            Pickup::Weapon(kind) => hold.fits(Thing::Weapon(kind), config),
            Pickup::Module(module) => hold.fits(Thing::Module(module), config),
        }
    }

    /// Puts as much of it into the hold as fits; returns whether all of it went in.
    pub(crate) fn stow(&mut self, hold: &mut Hold, config: &HoldConfig) -> bool {
        match *self {
            Pickup::Crystals {
                kind,
                ref mut units,
            } => {
                *units -= hold
                    .add_crystals(Crystals::of(kind, *units), config)
                    .units();
                *units == 0
            }
            Pickup::Item(kind) => hold.add(Thing::Item(kind), config),
            Pickup::Weapon(kind) => hold.add(Thing::Weapon(kind), config),
            Pickup::Module(module) => hold.add(Thing::Module(module), config),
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
                    .after(crate::transport::shoot_down_transports)
                    // Its own modules drop while the loadout still lists them.
                    .before(crate::loadout::lose_loadouts_of_destroyed_ships),
                collect_pickups
                    .in_set(SimSet::Gameplay)
                    .after(crate::canister::transfer_canisters),
            )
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

/// An item, weapon or module flying off from `origin`, which moves at `velocity`. It heads roughly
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
        Thing::Module(module) => ("Module", Pickup::Module(module)),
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

/// A destroyed ship spills its hold, its fitted weapon and its own modules, but none of the
/// free loadout's parts: no modules for the free fitting and no [`Loadout::FREE_WEAPON`], fitted
/// or spare, which anyone has for nothing.
pub(crate) fn drop_loot_of_destroyed_ships(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<PickupConfig>,
    crystal_config: Res<CrystalConfig>,
    mut destroyed: MessageReader<Destroyed>,
    mut ships: Query<
        (
            &mut Hold,
            &mut Weapons,
            &Loadout,
            &Position,
            &LinearVelocity,
        ),
        With<Ship>,
    >,
) {
    for event in destroyed.read() {
        let Ok((mut hold, mut weapons, loadout, position, velocity)) = ships.get_mut(event.entity)
        else {
            continue;
        };
        let (crystals, mut gear) = hold.take_all();
        spawn_crystal_pickups(
            &mut commands,
            &mut rng,
            &config,
            &crystal_config,
            Spill {
                crystals,
                origin: position.0,
                velocity: velocity.0,
                direction: Vec2::ZERO,
            },
        );
        // It comes back (in a respawn match) with the free loadout's weapon.
        gear.push(Thing::Weapon(weapons.fitted()));
        weapons.fit(Loadout::FREE_WEAPON);
        gear.weapons
            .retain(|&weapon| weapon != Loadout::FREE_WEAPON);
        gear.modules.extend(loadout.fitting.modules());
        for thing in gear.things() {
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
            Pickup::Crystals { .. } | Pickup::Item(_) | Pickup::Weapon(_) | Pickup::Module(_) => {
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

/// Ships pick up what comes close, as far as their hold takes it. Whatever doesn't fit
/// stays where it is.
pub(crate) fn collect_pickups(
    mut commands: Commands,
    config: Res<PickupConfig>,
    hold_config: Res<HoldConfig>,
    mut ships: Query<(&mut Hold, &Position), (With<Ship>, Without<ShipInactive>)>,
    mut pickups: Query<(Entity, &mut Pickup, &Position)>,
) {
    for (entity, mut pickup, position) in &mut pickups {
        for (mut hold, ship_position) in &mut ships {
            if !pickup.fits(&hold, &hold_config)
                || position.distance(ship_position.0) > config.collect_radius
            {
                continue;
            }
            if pickup.stow(&mut hold, &hold_config) {
                commands.entity(entity).despawn();
                break;
            }
        }
    }
}
