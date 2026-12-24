//! Choosing what to carry during the raid (`docs/PLAN.md` §6.9). Everything goes through
//! [`ShipInput::inventory`] ([`InventoryAction`]), so it is predicted like any other input:
//!
//! - **Taking:** items, weapons and modules don't go into the hold on contact. A pickup
//!   within reach ([`within_reach`]: `take_radius`, or the beam holds it) goes in on a press,
//!   if it fits; one the beam holds beyond `take_radius` is pulled in first and goes in when
//!   it reaches the hull ([`BeamPull::TakeIn`]). Loose crystals are still drawn in and collected on contact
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

use crate::beam::{BeamPull, TractorBeam, slow_down_beside};
use crate::canister::{CanisterConfig, canister_loads, spawn_thrown_canister};
use crate::canister_mount::{CanisterMounts, spawn_released_canister};
use crate::crystal::Crystals;
use crate::hold::{Hold, HoldConfig, Thing};
use crate::input::{InventoryAction, PreviousShipInput, ShipInput};
use crate::loadout::Loadout;
use crate::pickup::{Pickup, PickupConfig, PickupState, spawn_pickup};
use crate::salvage::{Derelict, HatchContents, HatchPart, Loot, SpotState};
use crate::ship::{Ship, ShipInactive};
use crate::ship_stats::ShipStats;
use crate::weapon::Weapons;
use crate::{SimRole, SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct InventoryConfig {
    /// Distance (m) from a ship's centre within which it can take a pickup. One its beam
    /// holds is within reach however long the rope.
    pub take_radius: f32,
    /// Acceleration (m/s²) at which a beamed pickup beyond `take_radius` is pulled in, and
    /// its top speed (m/s) relative to the ship: half a second from 20 m, 0.75 s from 40 m.
    pub take_in_acceleration: f32,
    pub take_in_speed: f32,
    /// Distance (m) from the hull at which a pickup being taken in goes into the hold.
    pub take_in_gap: f32,
    /// How long (ticks) the beam tries to take a pickup in before it breaks.
    pub take_in_ticks: u32,
    /// Speed (m/s) backwards, on top of the ship's velocity, at which a thing thrown out of
    /// the back leaves it.
    pub throw_speed: f32,
    /// Crystal units players and AI pilots throw out at a time.
    pub crystal_batch_units: u32,
    /// How long (ticks) a weapon takes to equip, during which the gun can't fire.
    pub equip_ticks: u32,
}

impl Default for InventoryConfig {
    fn default() -> Self {
        Self {
            take_radius: 4.0,
            take_in_acceleration: 160.0,
            take_in_speed: 80.0,
            take_in_gap: 0.25,
            take_in_ticks: 96,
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
            (
                take_pickups,
                despawn_stowed_pickups.run_if(is_authoritative),
                take_from_hatches,
                throw_out_things,
            )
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
/// pickup, position) now: an item, weapon or module, within reach, and it fits. One its beam
/// is already taking in needs no other press.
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
        && beam.taking_in() != Some(entity)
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
/// within `take_radius` and fits. One further off that the beam holds is taken in: it flies
/// to the ship and goes into the hold when it reaches the hull, or stays beside it if there
/// is no room by then. Loose crystals aren't taken this way: they are collected on contact.
///
/// A pickup goes to the first ship that gets it: while one ship's beam takes it in, no
/// other's can, but one within `take_radius` of it still snatches it.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn take_pickups(
    tick: Res<SimTick>,
    time: Res<Time>,
    config: Res<InventoryConfig>,
    hold_config: Res<HoldConfig>,
    pickup_config: Res<PickupConfig>,
    mut ships: Query<
        (
            Entity,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &Rotation,
            &Collider,
            &mut TractorBeam,
            &mut Hold,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    mut pickups: Query<(&Pickup, &Position, &mut PickupState)>,
    mut velocities: Query<&mut LinearVelocity>,
) {
    let dt = time.delta_secs();
    let mut taken_in: EntityHashSet = ships
        .iter()
        .filter_map(|(.., beam, _)| beam.taking_in())
        .collect();
    for (ship, input, previous, position, rotation, collider, mut beam, mut hold) in &mut ships {
        if let Some(InventoryAction::Take(pickup)) = input.pressed_inventory(previous)
            && let Ok((contents, pickup_position, mut state)) = pickups.get_mut(pickup)
            && *state == PickupState::Loose
            && let Some(thing) = contents.thing()
        {
            if position.distance(pickup_position.0) <= config.take_radius {
                if hold.add(thing, &hold_config) {
                    *state = PickupState::Stowed;
                    if beam.target() == Some(pickup) {
                        *beam = TractorBeam::Broken;
                    }
                }
            } else if hold.fits(thing, &hold_config)
                && !taken_in.contains(&pickup)
                && let TractorBeam::Attached { target, pull, .. } = &mut *beam
                && *target == pickup
            {
                *pull = BeamPull::TakeIn {
                    until_tick: tick.0 + config.take_in_ticks as u64,
                };
                taken_in.insert(pickup);
            }
        }

        let Some(pickup) = beam.taking_in() else {
            continue;
        };
        let Ok((contents, pickup_position, mut state)) = pickups.get_mut(pickup) else {
            continue; // gone: the beam breaks on its next update
        };
        if *state == PickupState::Stowed {
            continue; // the same: another ship snatched it
        }
        let gap = collider.distance_to_point(position.0, *rotation, pickup_position.0, true)
            - pickup_config.radius;
        if gap <= config.take_in_gap {
            if contents
                .thing()
                .is_some_and(|thing| hold.add(thing, &hold_config))
            {
                *state = PickupState::Stowed;
            }
            // Beside the ship it neither shoves it nor flies past, also where it stays: on a
            // client until the server despawns it, or for lack of room.
            slow_down_beside(&mut velocities, pickup, ship, 0.0);
            *beam = TractorBeam::Broken;
        } else if let Ok([mut velocity, ship_velocity]) = velocities.get_many_mut([pickup, ship]) {
            let inwards = (position.0 - pickup_position.0).normalize_or_zero();
            let closing = (velocity.0 - ship_velocity.0).dot(inwards).max(0.0)
                + config.take_in_acceleration * dt;
            // The last step ends at the hull.
            let speed = closing.min(config.take_in_speed).min(gap / dt);
            velocity.0 = ship_velocity.0 + inwards * speed;
        }
    }
}

/// Things taken into a hold are gone from the world.
fn despawn_stowed_pickups(
    mut commands: Commands,
    pickups: Query<(Entity, &PickupState), Changed<PickupState>>,
) {
    for (pickup, state) in &pickups {
        if *state == PickupState::Stowed {
            commands.entity(pickup).despawn();
        }
    }
}

/// A press of [`InventoryAction::TakeFromHatch`] takes what the open hatch keeps, while the
/// beam holds its derelict: a thing if it fits, crystals and materials as many as fit. Only the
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
        let Some(InventoryAction::TakeFromHatch {
            derelict,
            spot,
            part,
        }) = input.pressed_inventory(previous)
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
        let mut left = contents.of(spot);
        match part {
            HatchPart::Loot => {
                let Some(loot) = take_loot(&mut hold, left.loot, &hold_config) else {
                    continue;
                };
                left.loot = loot;
            }
            HatchPart::Material(kind) => {
                let units = left.materials.units_of(kind);
                let taken = hold.add_up_to(Thing::Material(kind), units, &hold_config);
                if taken == 0 {
                    continue;
                }
                left.materials.take_of(kind, taken);
            }
        }
        if role.is_authoritative() {
            contents.0[spot] = Some(left);
        }
    }
}

/// Puts `loot` into `hold` as far as it fits; returns what is left of it, or `None` if it took
/// nothing.
fn take_loot(hold: &mut Hold, loot: Loot, config: &HoldConfig) -> Option<Loot> {
    match loot {
        Loot::Nothing => None,
        Loot::Item(_)
        | Loot::Weapon(_)
        | Loot::Module(_)
        | Loot::DamagedPart(_)
        | Loot::Valuable(_) => hold.add(loot.thing()?, config).then_some(Loot::Nothing),
        Loot::Crystals { kind, units } => {
            let took = hold.add_crystals(Crystals::of(kind, units), config);
            match (took.units(), units - took.units()) {
                (0, _) => None,
                (_, 0) => Some(Loot::Nothing),
                (_, units) => Some(Loot::Crystals { kind, units }),
            }
        }
    }
}

/// A press of [`InventoryAction::Drop`] throws things out of the back, crystals in canisters
/// and anything else as pickups, and [`InventoryAction::DropCanister`] releases a canister off
/// its mount, with the ship's velocity and `throw_speed` backwards. The free ship's cannon, if it is the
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
            Some(InventoryAction::Drop {
                thing: Thing::Crystal(kind),
                count,
            }) => {
                let crystals = hold.take_crystals_of(kind, count);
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
            Some(InventoryAction::Drop { thing, count }) => {
                let mut thrown = hold.take(thing, count);
                if !role.is_authoritative() {
                    continue;
                }
                let is_free_cannon = loadout.has_free_cannon()
                    && thing == Thing::Weapon(Loadout::FREE_WEAPON)
                    && weapons.fitted() != Loadout::FREE_WEAPON
                    && !hold.weapons().contains(&Loadout::FREE_WEAPON);
                if is_free_cannon {
                    thrown = thrown.saturating_sub(1);
                }
                // One behind the other too.
                let reach = stats.hull_reach() + pickup_config.radius;
                for index in 0..thrown {
                    let distance = reach + index as f32 * pickup_config.radius * 2.5;
                    spawn_pickup(
                        &mut commands,
                        &pickup_config,
                        Pickup::from(thing),
                        position.0 + backwards * distance,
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
