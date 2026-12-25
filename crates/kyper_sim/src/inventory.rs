//! Choosing what to carry during the raid (`docs/PLAN.md` §6.9). Everything goes through
//! [`ShipInput::inventory`] ([`InventoryAction`]), so it is predicted like any other input:
//!
//! - **Taking:** nothing goes into the hold on contact. The pickup the ship's beam holds goes in
//!   on a press, if it fits ([`can_take`]): at once within `stow_radius`; one further off is
//!   pulled in first and goes in when it reaches the hull ([`BeamPull::TakeIn`]). Of a chunk of
//!   substances as many units go in as fit, and the rest stays loose.
//! - **Salvage:** an open hatch keeps what it holds ([`HatchContents`]); while the beam holds
//!   the derelict, a ship takes from it what it wants, and the rest stays for anyone.
//! - **Throwing out the back:** an item, weapon or module goes out as a pickup, substances by
//!   kind in canisters, a canister on a mount as it is, with the ship's velocity and a push
//!   backwards.
//! - Equipping a spare weapon is [`crate::weapon::equip_weapons`]; moving substances between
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
use crate::hold::{Hold, HoldConfig, Thing};
use crate::input::{InventoryAction, PreviousShipInput, ShipInput};
use crate::loadout::Loadout;
use crate::pickup::{Pickup, PickupConfig, PickupState, spawn_pickup};
use crate::salvage::{Derelict, HatchContents, HatchPart, Loot, SpotState};
use crate::ship::{Ship, ShipInactive};
use crate::ship_collector::ThrownOut;
use crate::ship_stats::ShipStats;
use crate::substance::Substances;
use crate::weapon::Weapons;
use crate::{SimRole, SimSet, SimTick, is_authoritative};

/// Things thrown out keep this angle (rad) from the ship's beam.
const THROW_CLEARANCE: f32 = std::f32::consts::FRAC_PI_4;

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct InventoryConfig {
    /// Distance (m) from a ship's centre within which the pickup its beam holds goes into the
    /// hold at once. One further off is pulled in first.
    pub stow_radius: f32,
    /// Acceleration (m/s²) at which a beamed pickup beyond `stow_radius` is pulled in, and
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
    /// Substance units players and AI pilots throw out at a time.
    pub substance_batch_units: u32,
    /// How long (ticks) a weapon takes to equip, during which the gun can't fire.
    pub equip_ticks: u32,
}

impl Default for InventoryConfig {
    fn default() -> Self {
        Self {
            stow_radius: 4.0,
            take_in_acceleration: 160.0,
            take_in_speed: 80.0,
            take_in_gap: 0.25,
            take_in_ticks: 96,
            throw_speed: 1.5,
            substance_batch_units: 10,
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

/// Whether a ship with this beam and hold can take `pickup` now: one that
/// its beam holds and that fits, at least in part, or may if the hold isn't known. One the beam is already taking in needs no other press.
pub fn can_take(
    hold_config: &HoldConfig,
    beam: &TractorBeam,
    hold: Option<&Hold>,
    entity: Entity,
    pickup: &Pickup,
) -> bool {
    beam.target() == Some(entity)
        && beam.taking_in() != Some(entity)
        && hold.is_none_or(|hold| pickup.fits(hold, hold_config))
}

/// Puts as many units of `pickup` into `hold` as fit, and marks it stowed if that is all of it;
/// returns whether any did. Only the authoritative instance takes them off what stays loose, as
/// the pickup itself isn't predicted; clients predict the hold. Into a hold a client doesn't know
/// the server alone puts it: how much fits is unknown, and the pickup stays until it is gone.
pub(crate) fn stow(
    pickup: &mut Mut<Pickup>,
    state: &mut PickupState,
    hold: Option<&mut Hold>,
    config: &HoldConfig,
    role: &SimRole,
) -> bool {
    let Some(hold) = hold else {
        return true;
    };
    let taken = hold.add_up_to(pickup.thing(), pickup.units(), config);
    if taken == pickup.units() {
        *state = PickupState::Stowed;
    } else if taken > 0
        && role.is_authoritative()
        && let Pickup::Substances { units, .. } = &mut **pickup
    {
        *units -= taken;
    }
    taken > 0
}

/// A press of [`InventoryAction::Take`] puts the pickup it names into the hold, if the ship
/// [`can_take`] it: at once within `stow_radius`. One further off is taken in: it flies to the
/// ship and goes into the hold when it reaches the hull, or stays beside it if there is no room
/// by then. What doesn't fit of a chunk of substances stays there too.
///
/// A pickup goes to the first ship that presses: while one ship's beam takes it in, no other's
/// can.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn take_pickups(
    role: Res<SimRole>,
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
            Option<&mut Hold>,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    mut pickups: Query<(&mut Pickup, &Position, &mut PickupState)>,
    mut velocities: Query<&mut LinearVelocity>,
) {
    let dt = time.delta_secs();
    let mut taken_in: EntityHashSet = ships
        .iter()
        .filter_map(|(.., beam, _)| beam.taking_in())
        .collect();
    for (ship, input, previous, position, rotation, collider, mut beam, mut hold) in &mut ships {
        if let Some(InventoryAction::Take(pickup)) = input.pressed_inventory(previous)
            && let Ok((mut contents, pickup_position, mut state)) = pickups.get_mut(pickup)
            && *state == PickupState::Loose
            && !taken_in.contains(&pickup)
            && can_take(&hold_config, &beam, hold.as_deref(), pickup, &contents)
        {
            if position.distance(pickup_position.0) <= config.stow_radius {
                if stow(
                    &mut contents,
                    &mut state,
                    hold.as_deref_mut(),
                    &hold_config,
                    &role,
                ) {
                    *beam = TractorBeam::Broken;
                }
            } else if let TractorBeam::Attached { pull, .. } = &mut *beam {
                *pull = BeamPull::TakeIn {
                    until_tick: tick.0 + config.take_in_ticks as u64,
                };
                taken_in.insert(pickup);
            }
        }

        let Some(pickup) = beam.taking_in() else {
            continue;
        };
        let Ok((mut contents, pickup_position, mut state)) = pickups.get_mut(pickup) else {
            continue; // gone: the beam breaks on its next update
        };
        if *state == PickupState::Stowed {
            continue; // the same: another ship snatched it
        }
        let gap = collider.distance_to_point(position.0, *rotation, pickup_position.0, true)
            - pickup_config.radius;
        if gap <= config.take_in_gap {
            stow(
                &mut contents,
                &mut state,
                hold.as_deref_mut(),
                &hold_config,
                &role,
            );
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
pub(crate) fn despawn_stowed_pickups(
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
/// beam holds its derelict: a thing if it fits, substances and materials as many as fit. Only the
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
        Loot::Substances { kind, units } => {
            let took = hold.add_substances(Substances::of(kind, units), config);
            match (took.units(), units - took.units()) {
                (0, _) => None,
                (_, 0) => Some(Loot::Nothing),
                (_, units) => Some(Loot::Substances { kind, units }),
            }
        }
    }
}

/// Which way (world space, a unit vector) things thrown out go from a ship turned by `rotation`
/// whose beam holds something `to_held` away: out of the back, or past what the beam holds if
/// that lies there, so they neither cut the beam nor block a pickup it takes in. Making room for
/// a pickup behind the ship would lose it otherwise.
fn throw_direction(rotation: Rotation, to_held: Option<Vec2>) -> Vec2 {
    let backwards = rotation * Vec2::NEG_Y;
    let Some(to_held) = to_held.and_then(Vec2::try_normalize) else {
        return backwards;
    };
    let angle = to_held.angle_to(backwards);
    if angle.abs() >= THROW_CLEARANCE {
        backwards
    } else {
        Vec2::from_angle(THROW_CLEARANCE.copysign(angle)).rotate(to_held)
    }
}

/// A press of [`InventoryAction::Drop`] throws things out of the back, substances in canisters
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
            Entity,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &Rotation,
            &LinearVelocity,
            &ShipStats,
            &Weapons,
            &Loadout,
            Option<&mut Hold>,
            &mut CanisterMounts,
            &TractorBeam,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    positions: Query<&Position>,
) {
    for (
        ship,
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
        beam,
    ) in &mut ships
    {
        let held = beam.target().and_then(|held| positions.get(held).ok());
        let outwards = throw_direction(*rotation, held.map(|held| held.0 - position.0));
        let throw_velocity = velocity.0 + outwards * config.throw_speed;
        match input.pressed_inventory(previous) {
            Some(InventoryAction::Drop {
                thing: Thing::Substance(kind),
                count,
            }) => {
                let Some(hold) = &mut hold else {
                    continue;
                };
                let substances = hold.take_substances_of(kind, count);
                if substances.is_empty() || !role.is_authoritative() {
                    continue;
                }
                // One behind the other, out of the way of the ship.
                let reach = stats.hull_reach() + canister_config.half_size.length();
                for (index, load) in canister_loads(substances, &canister_config)
                    .into_iter()
                    .enumerate()
                {
                    let distance = reach + index as f32 * canister_config.half_size.y * 2.5;
                    spawn_thrown_canister(
                        &mut commands,
                        &canister_config,
                        load,
                        position.0 + outwards * distance,
                        Rot2::from(*rotation),
                        throw_velocity,
                    );
                }
            }
            Some(InventoryAction::Drop { thing, count }) => {
                let Some(hold) = &mut hold else {
                    continue;
                };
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
                        position.0 + outwards * distance,
                        throw_velocity,
                    )
                    .insert(ThrownOut { by: ship });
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
                    position.0 + outwards * reach,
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
