//! Canisters: portable substance buffers.
//!
//! Some float loose in the arena from the start, empty, and mining rigs push out full
//! ones ([`crate::rig`]). Ships throw substances out of the back in them, and a destroyed
//! ship's substances come out in them ([`crate::inventory`]). Anyone can tow one with the
//! tractor beam, or carry it on a mount on its hull ([`crate::canister_mount`]). While the
//! beam holds a canister, or it is on a mount, the ship moves substances of a kind from its
//! hold into it and back ([`InventoryAction::FillCanister`],
//! [`InventoryAction::EmptyCanister`]). A transport collects canisters that come close
//! ([`crate::transport`]), whoever filled them, and the drones of depots and synthesizers moor
//! those of their owner's machines there ([`crate::mooring`]); shooting one open spills its contents.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use std::f32::consts::TAU;

use rand::RngExt;

use crate::arena::{ArenaConfig, ArenaPart};
use crate::asteroid::{AsteroidFieldConfig, AsteroidShape};
use crate::beam::TractorBeam;
use crate::breakup::Breakable;
use crate::canister_mount::CanisterMounts;
use crate::extraction_zone::ExtractionZone;
use crate::health::{Destroyed, Health};
use crate::hold::{Hold, HoldConfig};
use crate::input::{CarriedCanister, InventoryAction, ShipInput};
use crate::match_loop::MatchState;
use crate::megastructure::MegastructureFootprint;
use crate::mine::{Harm, Mine, hazard_spots};
use crate::pickup::PickupConfig;
use crate::rng::SimRng;
use crate::salvage::Derelict;
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipInactive};
use crate::substance::{
    Spill, SubstanceConfig, SubstanceKind, Substances, spawn_substance_pickups,
};
use crate::synthesizer::{Synthesizer, SynthesizerConfig};
use crate::weld::Weld;
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct CanisterConfig {
    /// Empty canisters floating loose at the start of a match, per ship.
    pub loose_per_ship: usize,
    pub capacity: u32,
    /// One unit moves between a ship's hold and the canister on its beam every this many
    /// ticks.
    pub fill_ticks: u32,
    pub half_size: Vec2,
    pub density: f32,
    pub max_health: f32,
    /// Mass (kg) an empty canister on a mount adds to the ship; its substances weigh like a
    /// hold's load (`HoldConfig`). Far lighter than a loose one's body, which is sized to
    /// be towed and shoved.
    pub mounted_kilograms: f32,
    /// Speed (m/s), on top of the ship's, at which a hit knocks a canister off its mount.
    pub knock_speed: f32,
}

impl Default for CanisterConfig {
    fn default() -> Self {
        Self {
            loose_per_ship: 2,
            capacity: 80,
            fill_ticks: 4,
            half_size: Vec2::new(0.45, 0.7),
            density: 500.0,
            max_health: 40.0,
            mounted_kilograms: 37.5,
            knock_speed: 2.0,
        }
    }
}

#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(crate::light::Observable, Breakable = Breakable::Canister, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
#[component(map_entities)]
pub struct Canister {
    pub substances: Substances,
    pub custody: Custody,
}

/// Whose a canister is, and whether a machine has it moored ([`crate::mooring`]). Owners are the `Name`s of
/// ships, as a [`Machine`](crate::machine::Machine)'s.
#[derive(Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub enum Custody {
    /// Nobody's: it was never a machine's, or a ship other than the owner's has taken it.
    #[default]
    Unowned,
    /// A machine of `owner`'s pushed it out, and it is adrift.
    PushedOut { owner: Name },
    /// The depot or synthesizer `machine` draws it into its berth, and lets it go if it isn't there by `until_tick`.
    DrawnIn {
        owner: Name,
        machine: Entity,
        berth: u8,
        until_tick: u64,
    },
    /// In its berth at `machine`. `weld.base`, the rock that stands on or the machine itself,
    /// carries it along (`mooring::carry_moored_canisters`), without a joint.
    Moored {
        owner: Name,
        machine: Entity,
        berth: u8,
        weld: Weld,
    },
}

impl Custody {
    /// The ship whose machine pushed it out, while no other ship has taken it.
    pub fn owner(&self) -> Option<&Name> {
        match self {
            Custody::Unowned => None,
            Custody::PushedOut { owner }
            | Custody::DrawnIn { owner, .. }
            | Custody::Moored { owner, .. } => Some(owner),
        }
    }

    /// The machine that has it, and its berth there.
    pub fn berth(&self) -> Option<(Entity, u8)> {
        match *self {
            Custody::Unowned | Custody::PushedOut { .. } => None,
            Custody::DrawnIn { machine, berth, .. } | Custody::Moored { machine, berth, .. } => {
                Some((machine, berth))
            }
        }
    }

    /// The same without the machine that has it.
    pub(crate) fn cast_off(&self) -> Custody {
        self.owner()
            .map_or(Custody::Unowned, |owner| Custody::PushedOut {
                owner: owner.clone(),
            })
    }
}

impl MapEntities for Canister {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match &mut self.custody {
            Custody::Unowned | Custody::PushedOut { .. } => {}
            Custody::DrawnIn { machine, .. } => *machine = mapper.get_mapped(*machine),
            Custody::Moored { machine, weld, .. } => {
                *machine = mapper.get_mapped(*machine);
                weld.map_entities(mapper);
            }
        }
    }
}

impl Canister {
    /// What carries it along while it is moored, and where on that it is.
    pub fn weld(&self) -> Option<&Weld> {
        match &self.custody {
            Custody::Moored { weld, .. } => Some(weld),
            Custody::Unowned | Custody::PushedOut { .. } | Custody::DrawnIn { .. } => None,
        }
    }

    /// One that is nobody's.
    pub fn unowned(substances: Substances) -> Self {
        Self {
            substances,
            custody: Custody::Unowned,
        }
    }

    /// Whether another whole unit fits.
    pub fn has_room(&self, config: &CanisterConfig) -> bool {
        self.substances.units() < config.capacity
    }

    pub fn is_full(&self, config: &CanisterConfig) -> bool {
        !self.has_room(config)
    }
}

/// Which way substances move between a ship's hold and the canister its beam holds, or the store of
/// the synthesizer it does ([`crate::synthesizer`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanisterTransfer {
    /// From the hold into the canister.
    Fill,
    /// From the canister into the hold.
    Empty,
}

/// The canister an input asks to move substances to or from, which way and of which kind,
/// whether or not the ship carries it (see [`canister_transfer`]).
pub fn canister_action(
    input: &ShipInput,
) -> Option<(CarriedCanister, CanisterTransfer, SubstanceKind)> {
    match input.inventory? {
        InventoryAction::FillCanister { canister, kind } => {
            Some((canister, CanisterTransfer::Fill, kind))
        }
        InventoryAction::EmptyCanister { canister, kind } => {
            Some((canister, CanisterTransfer::Empty, kind))
        }
        InventoryAction::Take(_)
        | InventoryAction::TakeFromHatch { .. }
        | InventoryAction::Drop { .. }
        | InventoryAction::DropCanister { .. }
        | InventoryAction::Equip(_) => None,
    }
}

/// The canister a ship moves substances to or from (see [`transfer_canisters`]), which way and
/// of which kind, while the action is held and the ship carries the canister: its beam
/// holds it, or it is on a mount. A synthesizer on the beam counts as one, for what is in its
/// store. Holding the beam alone moves nothing, so towing a
/// canister off never empties the hold by accident.
pub fn canister_transfer(
    input: &ShipInput,
    beam: &TractorBeam,
    mounts: &CanisterMounts,
) -> Option<(CarriedCanister, CanisterTransfer, SubstanceKind)> {
    canister_action(input).filter(|(canister, ..)| match *canister {
        CarriedCanister::Towed(entity) => beam.target() == Some(entity),
        CarriedCanister::Mounted(mount) => mounts.get(mount).is_some(),
    })
}

/// `substances` packed into canisters: full ones, the most valuable first, and the rest in
/// one more.
pub(crate) fn canister_loads(
    mut substances: Substances,
    config: &CanisterConfig,
) -> Vec<Substances> {
    let mut loads = Vec::new();
    while !substances.is_empty() {
        loads.push(substances.take(config.capacity.max(1)));
    }
    loads
}

/// A canister holding `substances`, thrown from `position` at `velocity`. Authoritative.
pub(crate) fn spawn_thrown_canister(
    commands: &mut Commands,
    config: &CanisterConfig,
    substances: Substances,
    position: Vec2,
    rotation: Rot2,
    velocity: Vec2,
) {
    commands.spawn((
        canister_bundle(config, Canister::unowned(substances), position, rotation),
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
                // Predicted.
                transfer_canisters.in_set(SimSet::Gameplay),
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

/// Empty canisters at random spots in the arena, the open ring too, `loose_per_ship` for every ship there is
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
    zones: Query<&ExtractionZone>,
    taken: Query<&Position, Or<(With<Mine>, With<Seeker>, With<Derelict>)>>,
    ships: Query<(), With<Ship>>,
) {
    let taken: Vec<Vec2> = taken.iter().map(|position| position.0).collect();
    let count = config.loose_per_ship * ships.iter().count();
    let spots = hazard_spots(
        &mut rng,
        &arena,
        ArenaPart::Whole,
        &field,
        &asteroids,
        &footprint,
        &zones,
        Harm::Harmless,
        &taken,
        count,
        config.half_size.length(),
        10.0,
    );
    for spot in spots {
        let rotation = Rot2::radians(rng.random_range(0.0..TAU));
        let canister = Canister::unowned(Substances::NONE);
        commands.spawn(canister_bundle(&config, canister, spot, rotation));
    }
}

/// Substances of a kind move between the hold of a ship and the canister on its beam or a
/// mount (see [`canister_transfer`]), one every `fill_ticks`: filling, until the hold has
/// none of the kind left or the canister is full; emptying, until the canister has none of
/// the kind left or the hold is full. A filled canister makes the ship lighter (`weigh_holds`) and keeps the substances safe if it dies,
/// unless someone takes the canister; emptying takes back a buffer, or loots a rival's
/// canister without shooting it open. A synthesizer's store takes ingredients only, as many of
/// each kind as it has room for.
pub(crate) fn transfer_canisters(
    tick: Res<SimTick>,
    config: Res<CanisterConfig>,
    hold_config: Res<HoldConfig>,
    mut ships: Query<
        (
            &ShipInput,
            &TractorBeam,
            Option<&mut Hold>,
            &mut CanisterMounts,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    synthesizer_config: Res<SynthesizerConfig>,
    mut canisters: Query<&mut Canister>,
    mut synthesizers: Query<&mut Synthesizer>,
) {
    if !tick.0.is_multiple_of(config.fill_ticks.max(1) as u64) {
        return;
    }
    for (input, beam, mut hold, mut mounts) in &mut ships {
        let Some((carried, transfer, kind)) = canister_transfer(input, beam, &mounts) else {
            continue;
        };
        let store = match carried {
            CarriedCanister::Towed(entity) => synthesizers.get_mut(entity).ok(),
            CarriedCanister::Mounted(_) => None,
        };
        let room_in_store = store
            .as_ref()
            .map(|store| store.room_for(kind, &synthesizer_config));
        // Marked changed only when a unit moves.
        let substances = match carried {
            CarriedCanister::Towed(entity) => canisters
                .get_mut(entity)
                .ok()
                .map(|canister| canister.map_unchanged(|canister| &mut canister.substances))
                .or(store.map(|store| store.map_unchanged(|store| &mut store.store))),
            CarriedCanister::Mounted(mount) => mounts
                .reborrow()
                .filter_map_unchanged(|mounts| mounts.get_mut(mount))
                .map(|canister| canister.map_unchanged(|canister| &mut canister.substances)),
        };
        let Some(mut substances) = substances else {
            continue;
        };
        let has_room = room_in_store.map_or(substances.units() < config.capacity, |room| room > 0);
        match transfer {
            CanisterTransfer::Fill if has_room => {
                let unit = hold.as_mut().map_or(Substances::of(kind, 1), |hold| {
                    hold.take_substances_of(kind, 1)
                });
                if !unit.is_empty() {
                    substances.add(unit);
                }
            }
            CanisterTransfer::Empty
                if substances.units_of(kind) > 0
                    && hold
                        .as_ref()
                        .is_none_or(|hold| hold.room_for_substances(&hold_config) > 0) =>
            {
                let unit = substances.take_of(kind, 1);
                if let Some(hold) = &mut hold {
                    hold.add_substances(unit, &hold_config);
                }
            }
            CanisterTransfer::Fill | CanisterTransfer::Empty => {}
        }
    }
}

pub(crate) fn burst_destroyed_canisters(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    substance_config: Res<SubstanceConfig>,
    mut destroyed: MessageReader<Destroyed>,
    canisters: Query<(&Canister, &Position, &LinearVelocity)>,
) {
    for event in destroyed.read() {
        let Ok((canister, position, velocity)) = canisters.get(event.entity) else {
            continue;
        };
        spawn_substance_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &substance_config,
            Spill {
                substances: canister.substances,
                origin: position.0,
                velocity: velocity.0,
                direction: Vec2::ZERO,
            },
        );
        commands.entity(event.entity).despawn();
    }
}
