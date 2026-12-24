//! What ships take into a match and what they bring out (`docs/PLAN.md` §11.2). The sim
//! never sees a player's stash: [`MatchSettings::loadouts`] says what each ship takes in,
//! and [`MatchResults`](crate::match_loop::MatchResults) returns what it took in ([`TakenIn`])
//! and what it brought out ([`Haul`]).
//!
//! There are no stock items, only the [free loadout](Loadout::default): the free ship, which
//! comes with a cannon fitted. A player's own modules and weapon take the place of single parts
//! of it ([`LoadoutFitting`], [`Loadout::own_weapon`]) and are gear out of the stash. The free
//! ship's parts and its one cannon are never stashed, dropped, banked or lost; every other
//! cannon is gear like the rest.
//!
//! A ship's loadout is at risk for one run. Extracting brings it out (with whatever else
//! the ship carries) into the haul; being destroyed or stranded loses it. A ship that
//! comes back in a respawn match flies the free loadout: only extracted hauls go home.

use std::iter::repeat_n;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::crystal::Crystals;
use crate::fitting::{Fitting, Module};
use crate::health::Destroyed;
use crate::hold::{Hold, Thing};
use crate::item::ItemKind;
pub use crate::loadout_fitting::{LastSegment, LoadoutFitting, OwnPart, OwnParts, OwnSegment};
use crate::match_loop::MatchSettings;
use crate::material::Materials;
use crate::part_damage::{ConditionPercent, DamagedPart, FittedConditions, PartConditions};
use crate::ship::Ship;
use crate::valuable::Valuable;
use crate::weapon::{WeaponKind, Weapons};
use crate::{SimSet, is_authoritative};

/// What a ship takes into its run: its fitting, its fitted weapon and what its hold
/// carries in. On a ship, the loadout of its current run, which it loses unless it
/// extracts. The default is the free loadout: the free ship with an empty hold.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Loadout {
    /// What the ship is built from. A ship flies the [`Fitting`] component, which comes
    /// from here.
    #[serde(default)]
    pub fitting: LoadoutFitting,
    /// The fitted weapon if it is out of the stash; without one the ship has the free ship's
    /// cannon ([`Self::weapon`]).
    #[serde(default)]
    pub own_weapon: Option<WeaponKind>,
    /// What the hold carries in, within its capacity by weight.
    #[serde(default)]
    pub carried: Gear,
}

impl Loadout {
    /// The weapon the free ship comes with.
    pub const FREE_WEAPON: WeaponKind = WeaponKind::Cannon;

    /// The fitted weapon.
    pub fn weapon(&self) -> WeaponKind {
        self.own_weapon.unwrap_or(Self::FREE_WEAPON)
    }

    /// Whether the ship has the cannon the free ship comes with.
    pub fn has_free_cannon(&self) -> bool {
        self.own_weapon.is_none()
    }

    /// What of it comes out of the stash, and is lost with it: everything but the free
    /// ship's parts and its cannon.
    pub fn gear(&self) -> Gear {
        let mut gear = Gear {
            weapons: self.own_weapon.into_iter().collect(),
            ..self.fitting.gear()
        };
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
    /// its hold and what its `conditions` leave of its own modules. It is left with the free
    /// weapon.
    pub(crate) fn strip(
        &self,
        hold: &mut Hold,
        weapons: &mut Weapons,
        conditions: &PartConditions,
    ) -> Gear {
        let mut gear = Gear {
            weapons: vec![weapons.fitted()],
            ..default()
        };
        gear.append(hold.take_all());
        gear.append(self.fitting.gear_left(conditions));
        self.leave_out_free_cannon(&mut gear);
        weapons.fit(Self::FREE_WEAPON);
        gear
    }
}

/// Any number of things: items, weapons, modules and valuables one entry each, crystals and
/// materials, which come in numbers, as a count of each kind.
#[derive(Reflect, Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Gear {
    pub items: Vec<ItemKind>,
    pub weapons: Vec<WeaponKind>,
    /// Whole ones.
    #[serde(default)]
    pub modules: Vec<Module>,
    #[serde(default)]
    pub damaged_parts: Vec<DamagedPart>,
    #[serde(default)]
    pub valuables: Vec<Valuable>,
    #[serde(default)]
    pub materials: Materials,
    #[serde(default)]
    pub crystals: Crystals,
}

impl Gear {
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
            && self.weapons.is_empty()
            && self.modules.is_empty()
            && self.damaged_parts.is_empty()
            && self.valuables.is_empty()
            && self.materials.is_empty()
            && self.crystals.is_empty()
    }

    pub fn append(&mut self, other: Gear) {
        self.items.extend(other.items);
        self.weapons.extend(other.weapons);
        self.modules.extend(other.modules);
        self.damaged_parts.extend(other.damaged_parts);
        self.valuables.extend(other.valuables);
        self.materials.add(other.materials);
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
            Thing::DamagedPart(part) => self.damaged_parts.extend(repeat_n(part, entries)),
            Thing::Valuable(kind) => self.valuables.extend(repeat_n(kind, entries)),
            Thing::Material(kind) => self.materials.add(Materials::of(kind, count)),
            Thing::Crystal(kind) => self.crystals.add(Crystals::of(kind, count)),
        }
    }

    /// Its entries, each with how many things it stands for: the crystals by kind, the most
    /// valuable first, then every item, weapon, module and valuable, which stand for one each,
    /// and the materials by kind.
    pub fn entries(&self) -> impl Iterator<Item = (Thing, u32)> + '_ {
        let crystals = self.crystals.kinds();
        let crystals = crystals.map(|(kind, units)| (Thing::Crystal(kind), units));
        let items = self.items.iter().map(|&kind| Thing::Item(kind));
        let weapons = self.weapons.iter().map(|&kind| Thing::Weapon(kind));
        let modules = self.modules.iter().map(|&module| Thing::Module(module));
        let damaged = self.damaged_parts.iter();
        let damaged = damaged.map(|&part| Thing::DamagedPart(part));
        let valuables = self.valuables.iter().map(|&kind| Thing::Valuable(kind));
        let single = items
            .chain(weapons)
            .chain(modules)
            .chain(damaged)
            .chain(valuables);
        let materials = self.materials.kinds();
        let materials = materials.map(|(kind, units)| (Thing::Material(kind), units));
        crystals
            .chain(single.map(|thing| (thing, 1)))
            .chain(materials)
    }

    /// Every single thing in it, in the order of [`Self::entries`].
    pub fn things(&self) -> impl Iterator<Item = Thing> + '_ {
        self.entries()
            .flat_map(|(thing, count)| repeat_n(thing, count as usize))
    }

    /// How many of `thing` it has.
    pub fn count_of(&self, thing: Thing) -> u32 {
        match thing {
            Thing::Item(kind) => self.count(kind),
            Thing::Weapon(kind) => self.weapon_count(kind),
            Thing::Module(module) => self.module_count(module),
            Thing::DamagedPart(part) => self
                .damaged_parts
                .iter()
                .filter(|&&own| own == part)
                .count() as u32,
            Thing::Valuable(kind) => {
                self.valuables.iter().filter(|&&own| own == kind).count() as u32
            }
            Thing::Material(kind) => self.materials.units_of(kind),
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
            Thing::DamagedPart(part) => take_first(&mut self.damaged_parts, &part, count),
            Thing::Valuable(kind) => take_first(&mut self.valuables, &kind, count),
            Thing::Material(kind) => self.materials.take_of(kind, count),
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
    /// canisters or over the tether), and, when the ship left on one or with a warp beacon, its fitted weapon,
    /// everything else in its hold and its own modules, without the free ship's cannon. Damaged
    /// parts come out damaged, and broken ones not at all.
    pub extracted: Gear,
    /// What became of each own part that can break of the ship that left the arena, in the
    /// order of [`Spine::breakable_modules`](crate::fitting::Spine::breakable_modules), so its
    /// loadout can follow; empty if there was none.
    #[serde(default)]
    pub extracted_parts: Vec<ExtractedPart>,
}

/// An own engine, pair of jets or cargo pod of a ship that left the arena.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ExtractedPart {
    pub module: Module,
    /// `None` if it broke.
    pub condition: Option<ConditionPercent>,
}

impl Haul {
    /// The ship leaves the arena with `load`, what its transport's containers hold or, with a warp
    /// beacon, all its crystals: that, its fitted weapon,
    /// the gear in its hold and its own modules go into the haul, and its loadout is safe. It
    /// comes back (in a respawn match) with the free loadout. Crystals still in its hold found
    /// no intact container, so they stay behind.
    pub(crate) fn extract(
        &mut self,
        load: Crystals,
        hold: &mut Hold,
        weapons: &mut Weapons,
        loadout: &mut Loadout,
        conditions: &PartConditions,
    ) {
        // A later run of a respawn match has none, and leaves the first one's.
        let parts = loadout.fitting.extracted_parts(conditions);
        if !parts.is_empty() {
            self.extracted_parts = parts;
        }
        self.extracted.append(Gear {
            crystals: load,
            ..loadout.strip(hold, weapons, conditions)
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
pub(crate) fn outfit_ships(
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
                loadout.fitting = LoadoutFitting::whole(fitting);
                loadout.own_weapon = Some(weapons.fitted());
            }
            taken_in.0 = loadout.gear();
            continue;
        };
        // Fitted to the hold of its fitting before the match (`Stash::fit`).
        hold.put_gear(&listed.carried);
        weapons.fit(listed.weapon());
        // Built anew even from the same fitting, for the condition its parts are in
        // (`ship::build_ship`).
        let listed_fitting = listed.fitting.fitting();
        if *fitting != listed_fitting || listed.fitting.conditions() != FittedConditions::default()
        {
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
