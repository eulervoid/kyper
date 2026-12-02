//! Consumables ships carry in their [`Hold`] and use on a button: shield charges and
//! repair kits. Using one takes a moment ([`ItemUse`]), during which the ship is exposed.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::health::{Health, Shield};
use crate::hold::Hold;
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
}

impl Default for ItemConfig {
    fn default() -> Self {
        Self {
            shield_charge_amount: 50.0,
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
            &mut Health,
            &mut Exposure,
            Has<ShipInactive>,
        ),
        With<Ship>,
    >,
) {
    for (input, previous, mut item_use, mut hold, mut shield, mut health, mut exposure, inactive) in
        &mut ships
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
                if hold.count(kind) == 0 || !kind.helps(&shield, &health) {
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
