//! What ships take into a match and what they bring out (`docs/PLAN.md` §11.2). The sim
//! never sees a player's stash: [`MatchSettings::loadouts`] says what each ship takes in,
//! and [`MatchResults`](crate::match_loop::MatchResults) returns each ship's [`Haul`].
//!
//! A ship's loadout is at risk for one run. Extracting brings it out (with whatever else
//! the ship carries) into the haul; being destroyed or stranded loses it. A ship that
//! comes back in a respawn match flies the stock loadout: only extracted hauls go home.
//! Its fitting stays: every module is stock for now, and stock modules are free (§11.2).

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::fitting::Fitting;
use crate::health::Destroyed;
use crate::item::{Inventory, ItemKind};
use crate::match_loop::MatchSettings;
use crate::ship::Ship;
use crate::weapon::{WeaponKind, Weapons};
use crate::{SimSet, is_authoritative};

/// What a ship takes into its run: its fitting, its weapon and the items it carries. On a
/// ship, the loadout of its current run, which it loses unless it extracts; the stock
/// loadout (a stock fitting, the [`STOCK_WEAPON`], no items) costs nothing to lose.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Loadout {
    /// What the ship is built from. A ship flies the [`Fitting`] component, which comes
    /// from here.
    #[serde(default)]
    pub fitting: Fitting,
    /// For the one weapon slot.
    pub weapon: WeaponKind,
    /// Within the `ItemConfig` capacities.
    pub inventory: Inventory,
}

/// The weapon of the free stock loadout: every ship starts with it, a slot falls back to it
/// when its found weapon is taken out, and it is never stashed or dropped.
pub const STOCK_WEAPON: WeaponKind = WeaponKind::MiningLaser;

/// The stock loadout, free: the medium stock fitting, the [`STOCK_WEAPON`], no items.
impl Default for Loadout {
    fn default() -> Self {
        Self {
            fitting: Fitting::default(),
            weapon: STOCK_WEAPON,
            inventory: Inventory::default(),
        }
    }
}

impl Loadout {
    /// The stock loadout with `fitting`.
    pub fn stock(fitting: Fitting) -> Self {
        Self {
            fitting,
            ..default()
        }
    }

    /// What of it would be lost: everything but the stock weapon (and the fitting, whose
    /// modules are all stock).
    pub fn gear(&self) -> Gear {
        Gear {
            items: self.inventory.items().collect(),
            weapons: [self.weapon]
                .into_iter()
                .filter(|&weapon| weapon != STOCK_WEAPON)
                .collect(),
        }
    }
}

/// Items and weapons, one entry each, without the stock weapon.
#[derive(Reflect, Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gear {
    pub items: Vec<ItemKind>,
    pub weapons: Vec<WeaponKind>,
}

impl Gear {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.weapons.is_empty()
    }

    pub fn append(&mut self, other: Gear) {
        self.items.extend(other.items);
        self.weapons.extend(other.weapons);
    }
}

/// What a ship brought out of the match, and what it lost of what it took in.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Haul {
    /// Crystals banked: carried out on the ship's transports, or hauled off in canisters.
    pub crystals: u32,
    /// Items and found weapons aboard when the ship left on a transport.
    pub extracted: Gear,
    /// The loadout of each run that ended destroyed or stranded.
    pub lost: Gear,
}

impl Haul {
    /// The ship leaves on a transport: its items and found weapons go into the haul, and
    /// its loadout is safe. It comes back (in a respawn match) with the stock loadout.
    pub(crate) fn extract(
        &mut self,
        inventory: &mut Inventory,
        weapons: &mut Weapons,
        loadout: &mut Loadout,
    ) {
        self.extracted.items.extend(inventory.take_all());
        self.extracted.weapons.extend(weapons.take_found());
        *loadout = Loadout::stock(loadout.fitting.clone());
    }

    /// The ship's run ended without extracting: its loadout is lost.
    pub(crate) fn lose(&mut self, loadout: &mut Loadout) {
        let stock = Loadout::stock(loadout.fitting.clone());
        self.lost.append(std::mem::replace(loadout, stock).gear());
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Loadout>()
        .register_type::<Haul>()
        .add_systems(
            FixedUpdate,
            (
                // Before the AI picks its goals with what the ship carries.
                outfit_ships
                    .in_set(SimSet::Input)
                    .before(crate::ai::choose_goals),
                lose_loadouts_of_destroyed_ships
                    .in_set(SimSet::Destruction)
                    .after(crate::transport::shoot_down_transports),
            )
                .run_if(is_authoritative),
        );
}

/// New ships take in their loadout from [`MatchSettings::loadouts`], by name, and are
/// built from its fitting; ships not listed (AI) fly the stock loadout, or the fitting
/// they were spawned with.
fn outfit_ships(
    settings: Res<MatchSettings>,
    mut ships: Query<
        (
            Entity,
            &Name,
            &Fitting,
            &mut Loadout,
            &mut Inventory,
            &mut Weapons,
        ),
        Added<Ship>,
    >,
    mut commands: Commands,
) {
    for (ship, name, fitting, mut loadout, mut inventory, mut weapons) in &mut ships {
        let Some(taken_in) = settings.loadouts.get(name.as_str()) else {
            loadout.fitting = fitting.clone();
            continue;
        };
        *inventory = taken_in.inventory.clone();
        weapons.equip(taken_in.weapon);
        if *fitting != taken_in.fitting {
            commands.entity(ship).insert(taken_in.fitting.clone());
        }
        *loadout = taken_in.clone();
    }
}

fn lose_loadouts_of_destroyed_ships(
    mut destroyed: MessageReader<Destroyed>,
    mut ships: Query<(&mut Loadout, &mut Haul), With<Ship>>,
) {
    for event in destroyed.read() {
        if let Ok((mut loadout, mut haul)) = ships.get_mut(event.entity) {
            haul.lose(&mut loadout);
        }
    }
}
