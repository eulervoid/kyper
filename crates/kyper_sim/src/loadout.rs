//! What ships take into a match and what they bring out (`docs/PLAN.md` §11.2). The sim
//! never sees a player's stash: [`MatchSettings::loadouts`] says what each ship takes in,
//! and [`MatchResults`](crate::match_loop::MatchResults) returns what it took in ([`TakenIn`])
//! and what it brought out ([`Haul`]).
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

use std::iter::repeat_n;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::crystal::Crystals;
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
    /// What the hold carries in, within its capacity by weight.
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
            gear.take(Thing::Weapon(Self::FREE_WEAPON), 1);
        }
    }

    /// Strips a ship on this run of all that is worth something: its fitted weapon, what is in
    /// its hold and its own modules. It is left with the free weapon.
    pub(crate) fn strip(&self, hold: &mut Hold, weapons: &mut Weapons) -> Gear {
        let mut gear = Gear {
            weapons: vec![weapons.fitted()],
            ..default()
        };
        gear.append(hold.take_all());
        gear.modules.extend(self.fitting.modules());
        self.leave_out_free_cannon(&mut gear);
        weapons.fit(Self::FREE_WEAPON);
        gear
    }
}

/// Any number of things: items, weapons and modules one entry each, crystals, which come in
/// the hundreds, as a count of each kind.
#[derive(Reflect, Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gear {
    pub items: Vec<ItemKind>,
    pub weapons: Vec<WeaponKind>,
    #[serde(default)]
    pub modules: Vec<Module>,
    #[serde(default)]
    pub crystals: Crystals,
}

impl Gear {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
            && self.weapons.is_empty()
            && self.modules.is_empty()
            && self.crystals.is_empty()
    }

    pub fn append(&mut self, other: Gear) {
        self.items.extend(other.items);
        self.weapons.extend(other.weapons);
        self.modules.extend(other.modules);
        self.crystals.add(other.crystals);
    }

    pub fn push(&mut self, thing: Thing) {
        self.add(thing, 1);
    }

    /// Adds `count` of `thing`.
    pub fn add(&mut self, thing: Thing, count: u32) {
        let entries = count as usize;
        match thing {
            Thing::Item(kind) => self.items.extend(repeat_n(kind, entries)),
            Thing::Weapon(kind) => self.weapons.extend(repeat_n(kind, entries)),
            Thing::Module(module) => self.modules.extend(repeat_n(module, entries)),
            Thing::Crystal(kind) => self.crystals.add(Crystals::of(kind, count)),
        }
    }

    /// Its entries, each with how many things it stands for: the crystals by kind, the most
    /// valuable first, then every item, weapon and module, which stand for one each.
    pub fn entries(&self) -> impl Iterator<Item = (Thing, u32)> + '_ {
        let crystals = self.crystals.kinds();
        let crystals = crystals.map(|(kind, units)| (Thing::Crystal(kind), units));
        let items = self.items.iter().map(|&kind| Thing::Item(kind));
        let weapons = self.weapons.iter().map(|&kind| Thing::Weapon(kind));
        let modules = self.modules.iter().map(|&module| Thing::Module(module));
        crystals.chain(items.chain(weapons).chain(modules).map(|thing| (thing, 1)))
    }

    /// How many of `thing` it has.
    pub fn count_of(&self, thing: Thing) -> u32 {
        match thing {
            Thing::Item(kind) => self.count(kind),
            Thing::Weapon(kind) => self.weapon_count(kind),
            Thing::Module(module) => self.module_count(module),
            Thing::Crystal(kind) => self.crystals.units_of(kind),
        }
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

    /// Takes out up to `count` of `thing`; returns how many it did.
    pub fn take(&mut self, thing: Thing, count: u32) -> u32 {
        match thing {
            Thing::Item(kind) => take_first(&mut self.items, &kind, count),
            Thing::Weapon(kind) => take_first(&mut self.weapons, &kind, count),
            Thing::Module(module) => take_first(&mut self.modules, &module, count),
            Thing::Crystal(kind) => self.crystals.take_of(kind, count).units(),
        }
    }
}

/// Removes the first `count` entries like `wanted` from `list`; returns how many there were.
pub(crate) fn take_first<T: PartialEq>(list: &mut Vec<T>, wanted: &T, count: u32) -> u32 {
    let mut taken = 0;
    list.retain(|entry| {
        let takes = taken < count && entry == wanted;
        taken += u32::from(takes);
        !takes
    });
    taken
}

/// What a ship took into the match out of its owner's stash: the gear of its first run's
/// [`Loadout`] (an AI ship's starting gear). It stays as it is whatever happens to the ship,
/// and a respawned ship's free loadout adds nothing to it. Only the authority has it; players
/// learn it from the match's results.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Eq)]
#[reflect(Component)]
pub struct TakenIn(pub Gear);

/// What a ship brought out of the match, over all its runs.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Haul {
    /// The crystals its transports carried out, with the ship or without it (hauled off in
    /// canisters or over the tether), and, when the ship left on one, its fitted weapon,
    /// everything else in its hold and its own modules, without the free ship's cannon.
    pub extracted: Gear,
    /// The condition the breakable parts of those own modules were in. Each is in `extracted`,
    /// too, as whole: what the damage costs is up to the stash.
    #[serde(default)]
    pub extracted_parts: Vec<ExtractedPart>,
}

/// An engine, a pair of jets or a cargo pod of an own ship that left on a transport.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ExtractedPart {
    pub module: Module,
    /// Gone if the part broke.
    pub condition: Health,
}

impl Haul {
    /// The ship leaves on a transport whose containers hold `load`: that, its fitted weapon,
    /// the gear in its hold and its own modules go into the haul, and its loadout is safe. It
    /// comes back (in a respawn match) with the free loadout. Crystals still in its hold found
    /// no intact container, so they stay behind.
    pub(crate) fn extract(
        &mut self,
        load: Crystals,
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
        self.extracted.append(Gear {
            crystals: load,
            ..loadout.strip(hold, weapons)
        });
        *loadout = Loadout::default();
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Loadout>()
        .register_type::<TakenIn>()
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
/// the weapon fitted to it. Either way, the loadout's gear is what they took in.
fn outfit_ships(
    settings: Res<MatchSettings>,
    mut ships: Query<
        (
            Entity,
            &Name,
            &Fitting,
            &mut Loadout,
            &mut TakenIn,
            &mut Hold,
            &mut Weapons,
        ),
        Added<Ship>,
    >,
    mut commands: Commands,
) {
    for (ship, name, fitting, mut loadout, mut taken_in, mut hold, mut weapons) in &mut ships {
        let Some(listed) = settings.loadouts.get(name.as_str()) else {
            if *fitting != Fitting::default() {
                loadout.fitting = LoadoutFitting::Owned(fitting.clone());
                loadout.weapon = weapons.fitted();
            }
            taken_in.0 = loadout.gear();
            continue;
        };
        // Fitted to the hold of its fitting before the match (`Stash::fit`).
        hold.put_gear(&listed.carried);
        weapons.fit(listed.weapon);
        let listed_fitting = listed.fitting.fitting();
        if *fitting != listed_fitting {
            commands.entity(ship).insert(listed_fitting);
        }
        *loadout = listed.clone();
        taken_in.0 = listed.gear();
    }
}

/// A destroyed ship's loadout is gone: it comes back (in a respawn match) with the free one.
pub(crate) fn lose_loadouts_of_destroyed_ships(
    mut destroyed: MessageReader<Destroyed>,
    mut loadouts: Query<&mut Loadout, With<Ship>>,
) {
    for event in destroyed.read() {
        if let Ok(mut loadout) = loadouts.get_mut(event.entity) {
            *loadout = Loadout::default();
        }
    }
}
