//! Consumables ships carry in their [`Inventory`] and use on a button: shield charges and
//! repair kits. Using one takes a moment ([`ItemUse`]), during which the ship is exposed.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::health::{Health, Shield};
use crate::input::{PreviousShipInput, ShipInput};
use crate::light::{Exposure, LightConfig};
use crate::ship::{Ship, ShipInactive};
use crate::{SimSet, SimTick};

#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum ItemKind {
    /// Restores part of the shield, also a broken one.
    ShieldCharge,
    /// Restores the full hull.
    RepairKit,
}

impl ItemKind {
    pub const ALL: [ItemKind; 2] = [ItemKind::ShieldCharge, ItemKind::RepairKit];

    /// Whether using this item would change anything.
    pub fn helps(self, shield: &Shield, health: &Health) -> bool {
        match self {
            ItemKind::ShieldCharge => shield.charge < shield.max,
            ItemKind::RepairKit => health.current < health.max,
        }
    }
}

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ItemConfig {
    /// Shield a shield charge restores.
    pub shield_charge_amount: f32,
    /// How long (ticks) using an item takes.
    pub use_ticks: u32,
    /// How many of each kind a ship carries at most.
    pub shield_charge_capacity: u32,
    pub repair_kit_capacity: u32,
}

impl Default for ItemConfig {
    fn default() -> Self {
        Self {
            shield_charge_amount: 50.0,
            use_ticks: 64,
            shield_charge_capacity: 2,
            repair_kit_capacity: 2,
        }
    }
}

impl ItemConfig {
    pub fn capacity(&self, kind: ItemKind) -> u32 {
        match kind {
            ItemKind::ShieldCharge => self.shield_charge_capacity,
            ItemKind::RepairKit => self.repair_kit_capacity,
        }
    }
}

/// Items a ship carries, counted per kind. Capacities are in [`ItemConfig`].
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Inventory {
    shield_charges: u32,
    repair_kits: u32,
}

impl Inventory {
    pub fn count(&self, kind: ItemKind) -> u32 {
        match kind {
            ItemKind::ShieldCharge => self.shield_charges,
            ItemKind::RepairKit => self.repair_kits,
        }
    }

    fn count_mut(&mut self, kind: ItemKind) -> &mut u32 {
        match kind {
            ItemKind::ShieldCharge => &mut self.shield_charges,
            ItemKind::RepairKit => &mut self.repair_kits,
        }
    }

    pub fn has_room(&self, kind: ItemKind, config: &ItemConfig) -> bool {
        self.count(kind) < config.capacity(kind)
    }

    /// Adds one item if there is room; returns whether it did.
    pub fn add(&mut self, kind: ItemKind, config: &ItemConfig) -> bool {
        let room = self.has_room(kind, config);
        if room {
            *self.count_mut(kind) += 1;
        }
        room
    }

    /// Takes one item out if there is any; returns whether it did.
    pub fn remove(&mut self, kind: ItemKind) -> bool {
        let count = self.count_mut(kind);
        let had = *count > 0;
        if had {
            *count -= 1;
        }
        had
    }

    /// Every item it holds, one entry each.
    pub fn items(&self) -> impl Iterator<Item = ItemKind> + '_ {
        ItemKind::ALL
            .into_iter()
            .flat_map(|kind| std::iter::repeat_n(kind, self.count(kind) as usize))
    }

    /// Empties the inventory, returning every item it held.
    pub fn take_all(&mut self) -> Vec<ItemKind> {
        let items = self.items().collect();
        *self = Self::default();
        items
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
        .register_type::<Inventory>()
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
            &mut Inventory,
            &mut Shield,
            &mut Health,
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
        mut inventory,
        mut shield,
        mut health,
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
                if inventory.count(kind) == 0 || !kind.helps(&shield, &health) {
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
                    if inventory.remove(kind) {
                        match kind {
                            ItemKind::ShieldCharge => {
                                shield.charge =
                                    (shield.charge + config.shield_charge_amount).min(shield.max);
                            }
                            ItemKind::RepairKit => health.current = health.max,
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
