//! Choosing what to carry during the raid (`docs/PLAN.md` §6.9). Everything goes through
//! [`ShipInput::inventory`] ([`InventoryAction`]), so it is predicted like any other input:
//!
//! - **Taking:** items, weapons and modules don't go into the hold on contact. A pickup
//!   within reach ([`within_reach`]: `take_radius`, or the beam holds it) goes in on a press,
//!   if it fits. Loose crystals are still drawn in and collected on contact
//!   ([`crate::pickup`]).
//! - **Salvage:** an open hatch keeps what it holds ([`HatchContents`]); while the beam holds
//!   the derelict, a ship takes from it what it wants, and the rest stays for anyone.
//! - **Throwing out the back:** an item, weapon or module goes out as a pickup, crystals by
//!   kind in canisters, a canister on a mount as it is, with the ship's velocity and a push
//!   backwards.
//! - Equipping a spare weapon is [`crate::weapon::equip_weapons`]; moving crystals between
//!   the hold and a canister the beam holds or on a mount is
//!   [`crate::canister::transfer_canisters`].
//!
//! Every instance changes the hold; only the authoritative one spawns and despawns the
//! things that come and go (clients see those as the server replicates them).

use avian2d::prelude::*;
use bevy::{ecs::entity::EntityHashSet, prelude::*};

use crate::beam::TractorBeam;
use crate::canister::{CanisterConfig, canister_loads, spawn_thrown_canister};
use crate::canister_mount::{CanisterMounts, spawn_released_canister};
use crate::crystal::Crystals;
use crate::hold::{Hold, HoldConfig, Thing};
use crate::input::{CrystalPortion, InventoryAction, PreviousShipInput, ShipInput};
use crate::loadout::Loadout;
use crate::pickup::{Pickup, PickupConfig, spawn_pickup};
use crate::salvage::{Derelict, HatchContents, Loot, SpotState};
use crate::ship::{Ship, ShipInactive};
use crate::ship_stats::ShipStats;
use crate::weapon::Weapons;
use crate::{SimRole, SimSet};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct InventoryConfig {
    /// Distance (m) from a ship's centre within which it can take a pickup. One its beam
    /// holds is within reach however long the rope.
    pub take_radius: f32,
    /// Speed (m/s) backwards, on top of the ship's velocity, at which a thing thrown out of
    /// the back leaves it.
    pub throw_speed: f32,
    /// Crystal units a [`CrystalPortion::Batch`] throws out.
    pub crystal_batch_units: u32,
    /// How long (ticks) a weapon takes to equip, during which the gun can't fire.
    pub equip_ticks: u32,
}

impl Default for InventoryConfig {
    fn default() -> Self {
        Self {
            take_radius: 4.0,
            throw_speed: 1.5,
            crystal_batch_units: 10,
            equip_ticks: 64,
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<InventoryConfig>()
        .init_resource::<InventoryConfig>()
        .add_systems(
            FixedUpdate,
            (take_pickups, take_from_hatches, throw_out_things)
                .chain()
                .in_set(SimSet::Gameplay)
                .before(crate::canister::transfer_canisters),
        );
}

/// Whether a ship at `ship_position` whose beam is `beam` can take the pickup `pickup` at
/// `pickup_position`: it is within `take_radius`, or the beam holds it.
pub fn within_reach(
    config: &InventoryConfig,
    ship_position: Vec2,
    beam: &TractorBeam,
    pickup: Entity,
    pickup_position: Vec2,
) -> bool {
    beam.target() == Some(pickup) || ship_position.distance(pickup_position) <= config.take_radius
}

/// Whether a ship at `ship_position` with this beam and hold can take `pickup` (entity,
/// pickup, position) now: an item, weapon or module, within reach, and it fits.
pub fn can_take(
    config: &InventoryConfig,
    hold_config: &HoldConfig,
    ship_position: Vec2,
    beam: &TractorBeam,
    hold: &Hold,
    (entity, pickup, position): (Entity, &Pickup, Vec2),
) -> bool {
    pickup
        .thing()
        .is_some_and(|thing| hold.fits(thing, hold_config))
        && within_reach(config, ship_position, beam, entity, position)
}

/// Of `pickups` (entity, pickup, position), the nearest one the ship [`can_take`] now.
pub fn nearest_takeable<'a>(
    config: &InventoryConfig,
    hold_config: &HoldConfig,
    ship_position: Vec2,
    beam: &TractorBeam,
    hold: &Hold,
    pickups: impl Iterator<Item = (Entity, &'a Pickup, Vec2)>,
) -> Option<Entity> {
    pickups
        .filter(|pickup| can_take(config, hold_config, ship_position, beam, hold, *pickup))
        .map(|(entity, _, position)| (entity, position.distance(ship_position)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .map(|(entity, _)| entity)
}

/// A press of [`InventoryAction::Take`] puts the pickup it names into the hold, if it is
/// within reach and fits. Loose crystals aren't taken this way: they are collected on
/// contact. Two ships pressing for the same pickup on one tick: the first gets it.
pub(crate) fn take_pickups(
    mut commands: Commands,
    role: Res<SimRole>,
    config: Res<InventoryConfig>,
    hold_config: Res<HoldConfig>,
    mut ships: Query<
        (
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &TractorBeam,
            &mut Hold,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    pickups: Query<(&Pickup, &Position)>,
) {
    let mut taken = EntityHashSet::default();
    for (input, previous, position, beam, mut hold) in &mut ships {
        let Some(InventoryAction::Take(pickup)) = input.pressed_inventory(previous) else {
            continue;
        };
        let Ok((contents, pickup_position)) = pickups.get(pickup) else {
            continue;
        };
        let Some(thing) = contents.thing() else {
            continue;
        };
        if taken.contains(&pickup)
            || !within_reach(&config, position.0, beam, pickup, pickup_position.0)
            || !hold.add(thing, &hold_config)
        {
            continue;
        }
        taken.insert(pickup);
        if role.is_authoritative() {
            commands.entity(pickup).despawn();
        }
    }
}

/// A press of [`InventoryAction::TakeFromHatch`] takes what the open hatch keeps, while the
/// beam holds its derelict: a thing if it fits, crystals as many as fit. Only the
/// authoritative instance empties the hatch; clients predict the hold.
pub(crate) fn take_from_hatches(
    role: Res<SimRole>,
    hold_config: Res<HoldConfig>,
    mut ships: Query<
        (&ShipInput, &PreviousShipInput, &TractorBeam, &mut Hold),
        (With<Ship>, Without<ShipInactive>),
    >,
    mut derelicts: Query<(&Derelict, &mut HatchContents)>,
) {
    for (input, previous, beam, mut hold) in &mut ships {
        let Some(InventoryAction::TakeFromHatch { derelict, spot }) =
            input.pressed_inventory(previous)
        else {
            continue;
        };
        if beam.target() != Some(derelict) {
            continue;
        }
        let Ok((body, mut contents)) = derelicts.get_mut(derelict) else {
            continue;
        };
        if body.spots.get(spot).map(|spot| spot.state) != Some(SpotState::Open) {
            continue;
        }
        let left = match contents.of(spot) {
            Loot::Nothing => continue,
            loot @ (Loot::Item(_) | Loot::Weapon(_) | Loot::Module(_)) => {
                let Some(thing) = loot.thing() else { continue };
                if !hold.add(thing, &hold_config) {
                    continue;
                }
                Loot::Nothing
            }
            Loot::Crystals { kind, units } => {
                let took = hold.add_crystals(Crystals::of(kind, units), &hold_config);
                if took.is_empty() {
                    continue;
                }
                match units - took.units() {
                    0 => Loot::Nothing,
                    units => Loot::Crystals { kind, units },
                }
            }
        };
        if role.is_authoritative() {
            contents.0[spot] = Some(left);
        }
    }
}

/// A press of [`InventoryAction::Drop`] throws the thing out of the back as a pickup, and
/// [`InventoryAction::DropCrystals`] throws crystals of a kind out in canisters (a batch, or
/// all of them), and [`InventoryAction::DropCanister`] releases a canister off its mount,
/// with the ship's velocity and `throw_speed` backwards. The free ship's cannon, if it is the
/// only one aboard, breaks up instead: nobody gets credits out of it.
pub(crate) fn throw_out_things(
    mut commands: Commands,
    role: Res<SimRole>,
    config: Res<InventoryConfig>,
    pickup_config: Res<PickupConfig>,
    canister_config: Res<CanisterConfig>,
    mut ships: Query<
        (
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &Rotation,
            &LinearVelocity,
            &ShipStats,
            &Weapons,
            &Loadout,
            &mut Hold,
            &mut CanisterMounts,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (
        input,
        previous,
        position,
        rotation,
        velocity,
        stats,
        weapons,
        loadout,
        mut hold,
        mut mounts,
    ) in &mut ships
    {
        let backwards = *rotation * Vec2::NEG_Y;
        let throw_velocity = velocity.0 + backwards * config.throw_speed;
        match input.pressed_inventory(previous) {
            Some(InventoryAction::Drop(thing)) => {
                if !hold.remove(thing) || !role.is_authoritative() {
                    continue;
                }
                let is_free_cannon = loadout.has_free_cannon()
                    && thing == Thing::Weapon(Loadout::FREE_WEAPON)
                    && weapons.fitted() != Loadout::FREE_WEAPON
                    && !hold.weapons().contains(&Loadout::FREE_WEAPON);
                if is_free_cannon {
                    continue;
                }
                let spot = position.0 + backwards * (stats.hull_reach() + pickup_config.radius);
                spawn_pickup(
                    &mut commands,
                    &pickup_config,
                    Pickup::from(thing),
                    spot,
                    throw_velocity,
                );
            }
            Some(InventoryAction::DropCrystals { kind, portion }) => {
                let units = match portion {
                    CrystalPortion::Batch => config.crystal_batch_units,
                    CrystalPortion::All => u32::MAX,
                };
                let crystals = hold.take_crystals_of(kind, units);
                if crystals.is_empty() || !role.is_authoritative() {
                    continue;
                }
                // One behind the other, out of the way of the ship.
                let reach = stats.hull_reach() + canister_config.half_size.length();
                for (index, load) in canister_loads(crystals, &canister_config)
                    .into_iter()
                    .enumerate()
                {
                    let distance = reach + index as f32 * canister_config.half_size.y * 2.5;
                    spawn_thrown_canister(
                        &mut commands,
                        &canister_config,
                        load,
                        position.0 + backwards * distance,
                        Rot2::from(*rotation),
                        throw_velocity,
                    );
                }
            }
            Some(InventoryAction::DropCanister { mount }) => {
                let Some(canister) = mounts.release(mount) else {
                    continue;
                };
                if !role.is_authoritative() {
                    continue;
                }
                let reach = stats.hull_reach() + canister_config.half_size.length();
                spawn_released_canister(
                    &mut commands,
                    &canister_config,
                    canister,
                    position.0 + backwards * reach,
                    Rot2::from(*rotation),
                    throw_velocity,
                );
            }
            Some(
                InventoryAction::Take(_)
                | InventoryAction::TakeFromHatch { .. }
                | InventoryAction::Equip(_)
                | InventoryAction::FillCanister { .. }
                | InventoryAction::EmptyCanister { .. },
            )
            | None => {}
        }
    }
}
