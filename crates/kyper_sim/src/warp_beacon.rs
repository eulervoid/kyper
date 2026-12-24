//! Warp beacons (PLAN §3.4): an item that takes its ship out of the arena on the spot, without
//! an extraction zone, a lane or a transport.
//!
//! Using one ([`ItemUse::Using`]) exposes the ship while space gathers round it
//! ([`ItemConfig::warp_beacon_ticks`](crate::item::ItemConfig)), which everyone nearby sees and
//! hears ([`NoiseKind::GatheringSpace`](crate::noise::NoiseKind)). Hits don't stop it; the ship's
//! destruction does. Then the ship leaves with its hold and the canisters on its mounts, banked
//! as if a transport had taken it out. That is the authority's call, like boarding a transport:
//! until its word arrives, a client goes on gathering space.

use avian2d::prelude::*;
use bevy::prelude::*;

use crate::canister_mount::CanisterMounts;
use crate::hold::Hold;
use crate::item::{ItemKind, ItemUse};
use crate::loadout::{Haul, Loadout};
use crate::part_damage::PartConditions;
use crate::ship::{NextRuns, Ship, ShipInactive};
use crate::transport::{WARP_OUT_TICKS, WarpOut, WarpOutTraveller};
use crate::weapon::Weapons;
use crate::{SimSet, SimTick, is_authoritative};

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(
        FixedUpdate,
        leave_with_warp_beacons
            .in_set(SimSet::Gameplay)
            .after(crate::canister::transfer_canisters)
            // A transport that is taking the ship in, or on its way to it, sees it gone.
            .before(crate::transport::warp_in_transports)
            .run_if(is_authoritative),
    );
}

/// Takes out the ships round which space has gathered. Those destroyed this tick are out of play
/// already.
fn leave_with_warp_beacons(
    tick: Res<SimTick>,
    next_runs: NextRuns,
    mut ships: Query<
        (
            Entity,
            &ItemUse,
            (&Position, &Rotation),
            (&mut Hold, &mut CanisterMounts),
            (&mut Weapons, &mut Loadout, &PartConditions),
            &mut Haul,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    mut commands: Commands,
) {
    for (
        ship,
        item_use,
        (position, rotation),
        (mut hold, mut mounts),
        (mut weapons, mut loadout, parts),
        mut haul,
    ) in &mut ships
    {
        let gathered = match *item_use {
            ItemUse::Using {
                kind: ItemKind::WarpBeacon,
                done_tick,
            } => tick.0 >= done_tick,
            ItemUse::Using { .. } | ItemUse::Idle => false,
        };
        if !gathered || !hold.remove_item(ItemKind::WarpBeacon) {
            continue;
        }
        let mut load = hold.crystals();
        for (_, canister) in mounts.release_all() {
            load.add(canister.crystals);
        }
        haul.extract(load, &mut hold, &mut weapons, &mut loadout, parts);
        commands.entity(ship).insert(ShipInactive::Extracted {
            banked: load,
            respawn_tick: next_runs.respawn_tick(ship),
        });
        commands.spawn((
            Name::new("Warp out"),
            WarpOut {
                traveller: WarpOutTraveller::Ship,
                direction: Dir2::new(*rotation * Vec2::Y).unwrap_or(Dir2::Y),
                until_tick: tick.0 + WARP_OUT_TICKS,
            },
            *position,
            Transform::from_translation(position.extend(0.0)),
        ));
    }
}
