//! Canisters: portable crystal buffers.
//!
//! Some float loose in the arena from the start, empty, and mining rigs push out full
//! ones ([`crate::rig`]). Ships throw crystals out of the back in them, and a destroyed
//! ship's crystals come out in them ([`crate::inventory`]). Anyone can tow one with the
//! tractor beam. While the beam holds a canister, the ship moves crystals of a kind from
//! its hold into it and back ([`InventoryAction::FillCanister`],
//! [`InventoryAction::EmptyCanister`]). A transport collects canisters that come close
//! ([`crate::transport`]), whoever filled them; shooting one open spills its contents.

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use std::f32::consts::TAU;

use rand::RngExt;

use crate::arena::ArenaConfig;
use crate::asteroid::{AsteroidFieldConfig, AsteroidShape};
use crate::beam::TractorBeam;
use crate::crystal::{CrystalConfig, CrystalKind, Crystals, Spill, spawn_crystal_pickups};
use crate::health::{Destroyed, Health};
use crate::hold::{Hold, HoldConfig};
use crate::input::{InventoryAction, ShipInput};
use crate::match_loop::MatchState;
use crate::megastructure::MegastructureFootprint;
use crate::mine::{Harm, Mine, hazard_spots};
use crate::pickup::PickupConfig;
use crate::rng::SimRng;
use crate::salvage::Derelict;
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipInactive};
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct CanisterConfig {
    /// Empty canisters floating loose at the start of a match, per ship.
    pub loose_per_ship: usize,
    pub capacity: u32,
    /// One unit moves between a ship's hold and the canister on its beam every this many
    /// ticks, as fast as over a transport's tether.
    pub fill_ticks: u32,
    pub half_size: Vec2,
    pub density: f32,
    pub max_health: f32,
}

impl Default for CanisterConfig {
    fn default() -> Self {
        Self {
            loose_per_ship: 2,
            capacity: 80,
            fill_ticks: 4,
            half_size: Vec2::new(0.45, 0.7),
            density: 2.0,
            max_health: 40.0,
        }
    }
}

#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(crate::light::Observable, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Canister {
    pub crystals: Crystals,
}

impl Canister {
    /// Whether another whole unit fits.
    pub fn has_room(&self, config: &CanisterConfig) -> bool {
        self.crystals.units() < config.capacity
    }

    pub fn is_full(&self, config: &CanisterConfig) -> bool {
        !self.has_room(config)
    }
}

/// Which way crystals move between a ship's hold and the canister its beam holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanisterTransfer {
    /// From the hold into the canister.
    Fill,
    /// From the canister into the hold.
    Empty,
}

/// The canister a ship moves crystals to or from (see [`transfer_canisters`]), which way and
/// of which kind, while the action is held and the beam holds that canister. Holding the
/// beam alone moves nothing, so towing a canister off never empties the hold by accident.
pub fn canister_transfer(
    input: &ShipInput,
    beam: &TractorBeam,
) -> Option<(Entity, CanisterTransfer, CrystalKind)> {
    let (canister, transfer, kind) = match input.inventory? {
        InventoryAction::FillCanister { canister, kind } => {
            (canister, CanisterTransfer::Fill, kind)
        }
        InventoryAction::EmptyCanister { canister, kind } => {
            (canister, CanisterTransfer::Empty, kind)
        }
        InventoryAction::Take(_)
        | InventoryAction::TakeFromHatch { .. }
        | InventoryAction::Drop(_)
        | InventoryAction::DropCrystals { .. }
        | InventoryAction::Equip(_) => return None,
    };
    (beam.target() == Some(canister)).then_some((canister, transfer, kind))
}

/// `crystals` packed into canisters: full ones, the most valuable first, and the rest in
/// one more.
pub(crate) fn canister_loads(mut crystals: Crystals, config: &CanisterConfig) -> Vec<Crystals> {
    let mut loads = Vec::new();
    while !crystals.is_empty() {
        loads.push(crystals.take(config.capacity.max(1)));
    }
    loads
}

/// A canister holding `crystals`, thrown from `position` at `velocity`. Authoritative.
pub(crate) fn spawn_thrown_canister(
    commands: &mut Commands,
    config: &CanisterConfig,
    crystals: Crystals,
    position: Vec2,
    rotation: Rot2,
    velocity: Vec2,
) {
    commands.spawn((
        canister_bundle(config, Canister { crystals }, position, rotation),
        LinearVelocity(velocity),
    ));
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<CanisterConfig>()
        .register_type::<Canister>()
        .init_resource::<CanisterConfig>()
        .add_systems(
            FixedUpdate,
            (
                burst_destroyed_canisters
                    .in_set(SimSet::Destruction)
                    .after(crate::asteroid::split_asteroids)
                    .run_if(is_authoritative),
                // Before everything else that fills or empties holds. Predicted.
                transfer_canisters
                    .in_set(SimSet::Gameplay)
                    .before(crate::pickup::collect_pickups),
            ),
        );
}

/// Physics of a canister. Network clients add this to replicated canisters.
pub fn canister_physics(config: &CanisterConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::rectangle(config.half_size.x * 2.0, config.half_size.y * 2.0),
        ColliderDensity(config.density),
    )
}

/// A canister at `position`, turned by `rotation`.
pub fn canister_bundle(
    config: &CanisterConfig,
    canister: Canister,
    position: Vec2,
    rotation: Rot2,
) -> impl Bundle + use<> {
    (
        Name::new("Canister"),
        canister,
        canister_physics(config),
        Health::new(config.max_health),
        Position(position),
        Rotation::from(rotation),
        Transform::from_translation(position.extend(0.0))
            .with_rotation(Quat::from_rotation_z(rotation.as_radians())),
    )
}

/// Empty canisters at random spots in the field, `loose_per_ship` for every ship there is
/// by now, clear of the hazards and derelicts. Authoritative; runs when a match starts,
/// after the ships.
pub(crate) fn scatter_canisters(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<CanisterConfig>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    asteroids: Query<(&Position, &AsteroidShape)>,
    footprint: Res<MegastructureFootprint>,
    taken: Query<&Position, Or<(With<Mine>, With<Seeker>, With<Derelict>)>>,
    ships: Query<(), With<Ship>>,
) {
    let taken: Vec<Vec2> = taken.iter().map(|position| position.0).collect();
    let count = config.loose_per_ship * ships.iter().count();
    let spots = hazard_spots(
        &mut rng,
        &arena,
        &field,
        &asteroids,
        &footprint,
        Harm::Harmless,
        &taken,
        count,
        config.half_size.length(),
        10.0,
    );
    for spot in spots {
        let rotation = Rot2::radians(rng.random_range(0.0..TAU));
        let canister = Canister {
            crystals: Crystals::NONE,
        };
        commands.spawn(canister_bundle(&config, canister, spot, rotation));
    }
}

/// Crystals of a kind move between the hold of a ship and the canister on its beam (see
/// [`canister_transfer`]), one every `fill_ticks`: filling, until the hold has none of the
/// kind left or the canister is full; emptying, until the canister has none of the kind
/// left or the hold is full. A filled
/// canister makes the ship lighter (`weigh_holds`) and keeps the crystals safe if it dies,
/// unless someone takes the canister; emptying takes back a buffer, or loots a rival's
/// canister without shooting it open.
pub(crate) fn transfer_canisters(
    tick: Res<SimTick>,
    config: Res<CanisterConfig>,
    hold_config: Res<HoldConfig>,
    mut ships: Query<(&ShipInput, &TractorBeam, &mut Hold), (With<Ship>, Without<ShipInactive>)>,
    mut canisters: Query<&mut Canister>,
) {
    if !tick.0.is_multiple_of(config.fill_ticks.max(1) as u64) {
        return;
    }
    for (input, beam, mut hold) in &mut ships {
        let Some((target, transfer, kind)) = canister_transfer(input, beam) else {
            continue;
        };
        let Ok(mut canister) = canisters.get_mut(target) else {
            continue;
        };
        match transfer {
            CanisterTransfer::Fill if canister.has_room(&config) => {
                let unit = hold.take_crystals_of(kind, 1);
                if !unit.is_empty() {
                    canister.crystals.add(unit);
                }
            }
            CanisterTransfer::Empty
                if hold.room_for_crystals(&hold_config) > 0
                    && canister.crystals.units_of(kind) > 0 =>
            {
                let unit = canister.crystals.take_of(kind, 1);
                hold.add_crystals(unit, &hold_config);
            }
            CanisterTransfer::Fill | CanisterTransfer::Empty => {}
        }
    }
}

pub(crate) fn burst_destroyed_canisters(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    crystal_config: Res<CrystalConfig>,
    mut destroyed: MessageReader<Destroyed>,
    canisters: Query<(&Canister, &Position, &LinearVelocity)>,
) {
    for event in destroyed.read() {
        let Ok((canister, position, velocity)) = canisters.get(event.entity) else {
            continue;
        };
        spawn_crystal_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &crystal_config,
            Spill {
                crystals: canister.crystals,
                origin: position.0,
                velocity: velocity.0,
                direction: Vec2::ZERO,
            },
        );
        commands.entity(event.entity).despawn();
    }
}
