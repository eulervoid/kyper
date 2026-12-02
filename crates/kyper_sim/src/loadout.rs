//! What ships take into a match and what they bring out (`docs/PLAN.md` §11.2). The sim
//! never sees a player's stash: [`MatchSettings::loadouts`] says what each ship takes in,
//! and [`MatchResults`](crate::match_loop::MatchResults) returns each ship's [`Haul`].
//!
//! There are no stock items, only the [free loadout](Loadout::free): a basic fitting and a
//! weapon anyone can take in for nothing. Its parts mix with gear from the stash, and are
//! loot like any other once in the match.
//!
//! A ship's loadout is at risk for one run. Extracting brings it out (with whatever else
//! the ship carries) into the haul; being destroyed or stranded loses it. A ship that
//! comes back in a respawn match flies the free loadout: only extracted hauls go home.
//! Its fitting stays: modules aren't loot yet, so every fitting is free (§11.2).

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::fitting::Fitting;
use crate::health::Destroyed;
use crate::hold::{Hold, Thing};
use crate::item::ItemKind;
use crate::match_loop::MatchSettings;
use crate::ship::Ship;
use crate::weapon::{WeaponKind, Weapons};
use crate::{SimSet, is_authoritative};

/// What a ship takes into its run: its fitting, its fitted weapon and what its hold
/// carries in. On a ship, the loadout of its current run, which it loses unless it
/// extracts.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Loadout {
    /// What the ship is built from. A ship flies the [`Fitting`] component, which comes
    /// from here.
    #[serde(default)]
    pub fitting: Fitting,
    /// The fitted weapon.
    pub weapon: WeaponKind,
    /// Items and spare weapons in the hold, within its capacity by weight.
    #[serde(default)]
    pub carried: Gear,
}

/// The free loadout.
impl Default for Loadout {
    fn default() -> Self {
        Self::free(Fitting::default())
    }
}

impl Loadout {
    /// The free loadout's weapon: anyone takes one in for nothing.
    pub const FREE_WEAPON: WeaponKind = WeaponKind::MiningLaser;

    /// The free loadout with `fitting` (every fitting is free while modules aren't loot):
    /// the [`Loadout::FREE_WEAPON`] and an empty hold.
    pub fn free(fitting: Fitting) -> Self {
        Self {
            fitting,
            weapon: Self::FREE_WEAPON,
            carried: Gear::default(),
        }
    }

    /// Everything it takes in but the fitting: the fitted weapon and the hold's gear.
    pub fn gear(&self) -> Gear {
        let mut gear = self.carried.clone();
        gear.weapons.insert(0, self.weapon);
        gear
    }

    /// What of it comes out of the stash: all of its gear but the free loadout's parts.
    pub fn paid_gear(&self) -> Gear {
        let mut gear = self.carried.clone();
        if self.weapon != Self::FREE_WEAPON {
            gear.weapons.insert(0, self.weapon);
        }
        gear
    }
}

/// Items and weapons, one entry each.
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

    pub fn push(&mut self, thing: Thing) {
        match thing {
            Thing::Item(kind) => self.items.push(kind),
            Thing::Weapon(kind) => self.weapons.push(kind),
        }
    }

    /// Every item, then every weapon.
    pub fn things(&self) -> impl Iterator<Item = Thing> + '_ {
        let items = self.items.iter().map(|&kind| Thing::Item(kind));
        items.chain(self.weapons.iter().map(|&kind| Thing::Weapon(kind)))
    }

    pub fn count(&self, kind: ItemKind) -> u32 {
        self.items.iter().filter(|&&item| item == kind).count() as u32
    }

    pub fn weapon_count(&self, kind: WeaponKind) -> u32 {
        self.weapons
            .iter()
            .filter(|&&weapon| weapon == kind)
            .count() as u32
    }

    /// Takes out one `thing`, if there is one; returns whether it did.
    pub fn remove(&mut self, thing: Thing) -> bool {
        fn remove_one<T: PartialEq>(list: &mut Vec<T>, wanted: &T) -> bool {
            let index = list.iter().position(|entry| entry == wanted);
            index.map(|index| list.remove(index)).is_some()
        }
        match thing {
            Thing::Item(kind) => remove_one(&mut self.items, &kind),
            Thing::Weapon(kind) => remove_one(&mut self.weapons, &kind),
        }
    }
}

/// What a ship brought out of the match, and what it lost of what it took in.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Haul {
    /// Crystals banked: carried out on the ship's transports, or hauled off in canisters.
    pub crystals: u32,
    /// The fitted weapon and the gear in the hold when the ship left on a transport.
    pub extracted: Gear,
    /// What each run that ended destroyed or stranded took out of the stash.
    pub lost: Gear,
}

impl Haul {
    /// The ship leaves on a transport: its fitted weapon and the gear in its hold go into
    /// the haul, and its loadout is safe. It comes back (in a respawn match) with the free
    /// loadout.
    pub(crate) fn extract(
        &mut self,
        hold: &mut Hold,
        weapons: &mut Weapons,
        loadout: &mut Loadout,
    ) {
        self.extracted.weapons.push(weapons.fitted());
        self.extracted.append(hold.take_gear());
        weapons.fit(Loadout::FREE_WEAPON);
        *loadout = Loadout::free(loadout.fitting.clone());
    }

    /// The ship's run ended without extracting: its loadout is lost.
    pub(crate) fn lose(&mut self, loadout: &mut Loadout) {
        let free = Loadout::free(loadout.fitting.clone());
        self.lost
            .append(std::mem::replace(loadout, free).paid_gear());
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
/// built from its fitting; ships not listed (AI) fly the free loadout, with the fitting
/// they were spawned with.
fn outfit_ships(
    settings: Res<MatchSettings>,
    mut ships: Query<
        (
            Entity,
            &Name,
            &Fitting,
            &mut Loadout,
            &mut Hold,
            &mut Weapons,
        ),
        Added<Ship>,
    >,
    mut commands: Commands,
) {
    for (ship, name, fitting, mut loadout, mut hold, mut weapons) in &mut ships {
        let Some(taken_in) = settings.loadouts.get(name.as_str()) else {
            loadout.fitting = fitting.clone();
            continue;
        };
        // Fitted to the hold of its fitting before the match (`Stash::fit`).
        hold.put_gear(&taken_in.carried);
        weapons.fit(taken_in.weapon);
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
