//! What ships take into a match and what they bring out (`docs/PLAN.md` §11.2). The sim
//! never sees a player's stash: [`MatchSettings::loadouts`] says what each ship takes in,
//! and [`MatchResults`](crate::match_loop::MatchResults) returns each ship's [`Haul`].
//!
//! There are no stock items, only the [free loadout](Loadout::default): the free ship, which
//! comes with a cannon fitted. That one cannon belongs to the ship: it is never stashed,
//! dropped, banked or lost ([`Loadout::has_free_cannon`]). Every other weapon, cannons
//! included, is gear out of the stash. The free ship can fit one of those instead.
//!
//! A ship's loadout is at risk for one run. Extracting brings it out (with whatever else
//! the ship carries) into the haul; being destroyed or stranded loses it. A ship that
//! comes back in a respawn match flies the free loadout: only extracted hauls go home.
//! A ship flies the free fitting or one built from the player's own modules
//! ([`LoadoutFitting`]); own modules are gear like the rest (§11.2).

use crate::crystal::Crystals;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::fitting::{Fitting, Module};
use crate::health::{Destroyed, Health};
use crate::hold::{Hold, Thing};
use crate::item::ItemKind;
use crate::match_loop::MatchSettings;
use crate::part_damage::PartConditions;
use crate::ship::Ship;
use crate::ship_stats::ShipStats;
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
    pub fitting: LoadoutFitting,
    /// The fitted weapon: gear out of the stash, unless it is the free ship's cannon
    /// ([`Self::has_free_cannon`]).
    pub weapon: WeaponKind,
    /// Items, spare weapons and spare modules in the hold, within its capacity by weight.
    #[serde(default)]
    pub carried: Gear,
}

/// Which fitting a loadout flies.
#[derive(Reflect, Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LoadoutFitting {
    /// The free fitting ([`Fitting::default`]), which every player can fly and nobody
    /// loses.
    #[default]
    Free,
    /// Built from the player's own modules, which are at risk like the rest of the
    /// loadout.
    Owned(Fitting),
}

impl LoadoutFitting {
    /// What the ship is built from.
    pub fn fitting(&self) -> Fitting {
        match self {
            LoadoutFitting::Free => Fitting::default(),
            LoadoutFitting::Owned(fitting) => fitting.clone(),
        }
    }

    /// The modules it takes out of the stash: none for the free fitting.
    pub fn modules(&self) -> Vec<Module> {
        match self {
            LoadoutFitting::Free => Vec::new(),
            LoadoutFitting::Owned(fitting) => fitting.spine().modules(),
        }
    }
}

/// The free loadout: the free fitting with its [`Loadout::FREE_WEAPON`] and an empty hold.
impl Default for Loadout {
    fn default() -> Self {
        Self {
            fitting: LoadoutFitting::Free,
            weapon: Self::FREE_WEAPON,
            carried: Gear::default(),
        }
    }
}

impl Loadout {
    /// The weapon the free ship comes with.
    pub const FREE_WEAPON: WeaponKind = WeaponKind::Cannon;

    /// Whether the fitted weapon is the one the free ship comes with. A ship of own modules
    /// has no free weapon: its cannon is gear like any other.
    pub fn has_free_cannon(&self) -> bool {
        match self.fitting {
            LoadoutFitting::Free => self.weapon == Self::FREE_WEAPON,
            LoadoutFitting::Owned(_) => false,
        }
    }

    /// What of it comes out of the stash, and is lost with it: everything but the free ship
    /// and its cannon.
    pub fn gear(&self) -> Gear {
        let mut gear = Gear {
            weapons: vec![self.weapon],
            modules: self.fitting.modules(),
            ..default()
        };
        self.leave_out_free_cannon(&mut gear);
        gear.append(self.carried.clone());
        gear
    }

    /// Takes the free ship's cannon out of `gear`, the things aboard a ship on this run. The
    /// weapon may have been swapped into the hold; cannons are all alike, so any one of them
    /// counts as the free one and the others are the player's.
    pub(crate) fn leave_out_free_cannon(&self, gear: &mut Gear) {
        if self.has_free_cannon() {
            gear.remove(Thing::Weapon(Self::FREE_WEAPON));
        }
    }

    /// Strips a ship on this run of all that is worth something but its crystals: its fitted
    /// weapon, the gear in its hold and its own modules. It is left with the free weapon.
    pub(crate) fn strip(&self, hold: &mut Hold, weapons: &mut Weapons) -> Gear {
        let mut gear = Gear {
            weapons: vec![weapons.fitted()],
            ..default()
        };
        gear.append(hold.take_gear());
        gear.modules.extend(self.fitting.modules());
        self.leave_out_free_cannon(&mut gear);
        weapons.fit(Self::FREE_WEAPON);
        gear
    }
}

/// Items, weapons and modules, one entry each.
#[derive(Reflect, Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gear {
    pub items: Vec<ItemKind>,
    pub weapons: Vec<WeaponKind>,
    #[serde(default)]
    pub modules: Vec<Module>,
}

impl Gear {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && self.weapons.is_empty() && self.modules.is_empty()
    }

    pub fn append(&mut self, other: Gear) {
        self.items.extend(other.items);
        self.weapons.extend(other.weapons);
        self.modules.extend(other.modules);
    }

    pub fn push(&mut self, thing: Thing) {
        match thing {
            Thing::Item(kind) => self.items.push(kind),
            Thing::Weapon(kind) => self.weapons.push(kind),
            Thing::Module(module) => self.modules.push(module),
        }
    }

    /// Every item, then every weapon, then every module.
    pub fn things(&self) -> impl Iterator<Item = Thing> + '_ {
        let items = self.items.iter().map(|&kind| Thing::Item(kind));
        let weapons = self.weapons.iter().map(|&kind| Thing::Weapon(kind));
        let modules = self.modules.iter().map(|&module| Thing::Module(module));
        items.chain(weapons).chain(modules)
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

    pub fn module_count(&self, module: Module) -> u32 {
        self.modules.iter().filter(|&&own| own == module).count() as u32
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
            Thing::Module(module) => remove_one(&mut self.modules, &module),
        }
    }
}

/// What a ship brought out of the match, and what it lost of what it took in.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Haul {
    /// Crystals banked: carried out on the ship's transports, or hauled off in canisters.
    pub crystals: Crystals,
    /// The fitted weapon, the gear in the hold and the own modules when the ship left on a
    /// transport, without the free ship's cannon.
    pub extracted: Gear,
    /// The condition the breakable parts of those own modules were in. Each is in `extracted`,
    /// too, as whole: what the damage costs is up to the stash.
    #[serde(default)]
    pub extracted_parts: Vec<ExtractedPart>,
    /// What each run that ended destroyed or stranded took out of the stash.
    pub lost: Gear,
}

/// An engine, a pair of jets or a cargo pod of an own ship that left on a transport.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ExtractedPart {
    pub module: Module,
    /// Gone if the part broke.
    pub condition: Health,
}

impl Haul {
    /// The ship leaves on a transport: its fitted weapon, the gear in its hold and its own
    /// modules go into the haul, and its loadout is safe. It comes back (in a respawn
    /// match) with the free loadout.
    pub(crate) fn extract(
        &mut self,
        hold: &mut Hold,
        weapons: &mut Weapons,
        loadout: &mut Loadout,
        stats: &ShipStats,
        conditions: &PartConditions,
    ) {
        match loadout.fitting {
            LoadoutFitting::Free => {}
            LoadoutFitting::Owned(_) => {
                let parts = stats.breakable_parts.iter().zip(conditions.iter());
                self.extracted_parts
                    .extend(parts.map(|(part, &condition)| ExtractedPart {
                        module: part.module,
                        condition,
                    }));
            }
        }
        self.extracted.append(loadout.strip(hold, weapons));
        *loadout = Loadout::default();
    }

    /// The ship's run ended without extracting: what its loadout took out of the stash is
    /// lost.
    pub(crate) fn lose(&mut self, loadout: &mut Loadout) {
        self.lost.append(std::mem::take(loadout).gear());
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
                    .after(crate::transport::shoot_down_transports)
                    // A respawn rebuilds the ship from what its loadout became.
                    .before(crate::ship::respawn_ships),
            )
                .run_if(is_authoritative),
        );
}

/// New ships take in their loadout from [`MatchSettings::loadouts`], by name, and are
/// built from its fitting; ships not listed keep the loadout they were spawned with (AI
/// ships roll theirs, `ai::spawn_ai_ships`), and own a fitting other than the free one, with
/// the weapon fitted to it.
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
            if *fitting != Fitting::default() {
                loadout.fitting = LoadoutFitting::Owned(fitting.clone());
                loadout.weapon = weapons.fitted();
            }
            continue;
        };
        // Fitted to the hold of its fitting before the match (`Stash::fit`).
        hold.put_gear(&taken_in.carried);
        weapons.fit(taken_in.weapon);
        let taken_in_fitting = taken_in.fitting.fitting();
        if *fitting != taken_in_fitting {
            commands.entity(ship).insert(taken_in_fitting);
        }
        *loadout = taken_in.clone();
    }
}

pub(crate) fn lose_loadouts_of_destroyed_ships(
    mut destroyed: MessageReader<Destroyed>,
    mut ships: Query<(&mut Loadout, &mut Haul), With<Ship>>,
) {
    for event in destroyed.read() {
        if let Ok((mut loadout, mut haul)) = ships.get_mut(event.entity) {
            haul.lose(&mut loadout);
        }
    }
}
