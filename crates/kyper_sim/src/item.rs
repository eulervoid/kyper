//! Consumables ships carry in their [`Hold`] and use on a button: shield charges and
//! repair kits, which take a moment to use ([`ItemUse`]), during which the ship is
//! exposed, and the rest, which are launched or dropped at once ([`crate::probe`],
//! [`crate::rocket`], [`crate::flare`], [`crate::decoy`], [`crate::smoke`],
//! [`crate::mine`]).

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::health::{Health, Shield};
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::light::{Exposure, LightConfig};
use crate::part_damage::{PartConditions, mend_parts};
use crate::ship::{Ship, ShipInactive};
use crate::{SimSet, SimTick};

#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum ItemKind {
    /// Restores part of the shield, also a broken one.
    ShieldCharge,
    /// Mends the ship's main parts and its damaged engines, jets and cargo pods by a limited
    /// amount, but nothing that is broken.
    RepairKit,
    /// Shot out along the aim; drifts on and scans what it passes.
    BasicProbe,
    /// Flies out along the aim round the rocks in its way, then hovers and scans.
    DroneProbe,
    /// Fired along the aim; speeds up and explodes where it hits.
    Rocket,
    /// Dropped behind the ship: a proximity mine, live once the ship is clear.
    Mine,
    /// Fired like a rocket; where it goes off, ships drift with dead controls for a while.
    EmpRocket,
    /// Dropped like a mine; goes off like an EMP rocket.
    EmpMine,
    /// Shot out along the aim; burns bright for a while and lights up what is near it, for
    /// everyone.
    Flare,
    /// Dropped where the ship is: bursts into a cloud of smoke that hides what is in it and
    /// behind it for a while.
    Smoke,
    /// Flies on along the aim, as loud as a ship: listeners hear its engine and probes
    /// ping it.
    Decoy,
    /// Set on the rock with crystals the turret points at: drills on its own and pushes out full
    /// canisters ([`crate::rig`]).
    MiningRig,
}

impl ItemKind {
    pub const ALL: [ItemKind; 12] = [
        ItemKind::ShieldCharge,
        ItemKind::RepairKit,
        ItemKind::BasicProbe,
        ItemKind::DroneProbe,
        ItemKind::Rocket,
        ItemKind::EmpRocket,
        ItemKind::Mine,
        ItemKind::EmpMine,
        ItemKind::Flare,
        ItemKind::Smoke,
        ItemKind::Decoy,
        ItemKind::MiningRig,
    ];

    /// Whether using this item (not a launched one: those don't take a use) would change
    /// anything.
    pub fn helps(self, shield: &Shield, main: &Health, parts: &PartConditions) -> bool {
        match self {
            ItemKind::ShieldCharge => shield.charge < shield.max,
            ItemKind::RepairKit => main.damage() > 0.0 || parts.mendable().next().is_some(),
            ItemKind::BasicProbe
            | ItemKind::DroneProbe
            | ItemKind::Rocket
            | ItemKind::EmpRocket
            | ItemKind::EmpMine
            | ItemKind::Mine
            | ItemKind::Flare
            | ItemKind::Smoke
            | ItemKind::Decoy
            | ItemKind::MiningRig => false,
        }
    }
}

/// The item a ship's use button newly presses this tick: launched and dropped items go
/// once per press.
pub(crate) fn pressed_item(input: &ShipInput, previous: &PreviousShipInput) -> Option<ItemKind> {
    input
        .use_item
        .filter(|kind| previous.0.use_item != Some(*kind))
}

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ItemConfig {
    /// Shield a shield charge restores.
    pub shield_charge_amount: f32,
    /// Damage a repair kit takes off the ship, shared among what is damaged.
    pub repair_kit_amount: f32,
    /// How long (ticks) using an item takes.
    pub use_ticks: u32,
}

impl Default for ItemConfig {
    fn default() -> Self {
        Self {
            shield_charge_amount: 50.0,
            repair_kit_amount: 40.0,
            use_ticks: 64,
        }
    }
}

/// Whether a ship is busy using an item. The item is used up when the use completes.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub enum ItemUse {
    #[default]
    Idle,
    /// The item takes effect at `done_tick`; damage doesn't interrupt it.
    Using { kind: ItemKind, done_tick: u64 },
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ItemConfig>()
        .register_type::<ItemUse>()
        .init_resource::<ItemConfig>()
        .add_systems(
            FixedUpdate,
            use_items
                .in_set(SimSet::Control)
                .after(crate::weapon::fire_weapons),
        );
}

/// Pressing a use button starts using an item, if the ship has one and it would help.
/// Leaving play cancels the use, keeping the item.
pub(crate) fn use_items(
    tick: Res<SimTick>,
    config: Res<ItemConfig>,
    light: Res<LightConfig>,
    mut ships: Query<
        (
            &ShipInput,
            &PreviousShipInput,
            &mut ItemUse,
            &mut Hold,
            &mut Shield,
            (&mut Health, &mut PartConditions),
            &mut Exposure,
            Has<ShipInactive>,
        ),
        With<Ship>,
    >,
) {
    for (
        input,
        previous,
        mut item_use,
        mut hold,
        mut shield,
        (mut health, mut parts),
        mut exposure,
        inactive,
    ) in &mut ships
    {
        if inactive {
            item_use.set_if_neq(ItemUse::Idle);
            continue;
        }
        match *item_use {
            ItemUse::Idle => {
                let Some(kind) = input
                    .use_item
                    .filter(|kind| previous.0.use_item != Some(*kind))
                else {
                    continue;
                };
                if hold.count(kind) == 0 || !kind.helps(&shield, &health, &parts) {
                    continue;
                }
                *item_use = ItemUse::Using {
                    kind,
                    done_tick: tick.0 + config.use_ticks as u64,
                };
            }
            ItemUse::Using { kind, done_tick } => {
                if tick.0 >= done_tick {
                    *item_use = ItemUse::Idle;
                    if hold.remove_item(kind) {
                        match kind {
                            ItemKind::ShieldCharge => {
                                shield.charge =
                                    (shield.charge + config.shield_charge_amount).min(shield.max);
                            }
                            ItemKind::RepairKit => {
                                mend_parts(config.repair_kit_amount, &mut health, &mut parts);
                            }
                            // Never used: `helps` keeps them out.
                            ItemKind::BasicProbe
                            | ItemKind::DroneProbe
                            | ItemKind::Rocket
                            | ItemKind::EmpRocket
                            | ItemKind::EmpMine
                            | ItemKind::Mine
                            | ItemKind::Flare
                            | ItemKind::Smoke
                            | ItemKind::Decoy
                            | ItemKind::MiningRig => {}
                        }
                    }
                    continue;
                }
            }
        }
        // Using an item is loud, like calling the evac.
        exposure.until_tick = exposure
            .until_tick
            .max(tick.0 + light.exposure_ticks as u64);
    }
}
