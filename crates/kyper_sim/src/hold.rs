//! What a ship carries (`docs/PLAN.md` §6.3): crystals, items, spare weapons and found
//! modules in one [`Hold`], whose capacity is a weight that comes from the ship's modules. Everything in
//! it weighs something ([`HoldConfig`]), and its load adds to the ship's mass, so a full
//! hold is slow to get going and to turn.
//!
//! The fitted weapon is part of the ship, not the hold. Swapping it for a carried one
//! ([`Hold::swap_weapon`]) puts it into the hold at the back of the spares; every weapon
//! weighs the same, so a swap never overfills the hold. Modules in the hold are gear, not fitted:
//! the ship is built from its [`Fitting`](crate::fitting::Fitting) alone.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::crystal::{CrystalKind, Crystals};
use crate::fitting::{Bow, Core, Engine, Jets, Module};
use crate::item::ItemKind;
use crate::loadout::Gear;
use crate::weapon::WeaponKind;

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<HoldConfig>()
        .register_type::<Hold>()
        .init_resource::<HoldConfig>();
}

/// What things weigh in a hold (g). A ship's capacity is in the same unit
/// (`ShipStats::hold_capacity_grams`).
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct HoldConfig {
    /// How much mass (kg) a gram of load adds to the ship: the weights are what fills a
    /// hold, this is what the ship feels of them. A full medium hold (4.8 kg) adds 1.92 kg,
    /// so the ship is about 80% heavier: a big load is felt, but the ship stays flyable.
    pub load_kilograms_per_gram: f32,
    pub crystal_grams: u32,
    pub shield_charge_grams: u32,
    pub repair_kit_grams: u32,
    pub basic_probe_grams: u32,
    pub drone_probe_grams: u32,
    pub rocket_grams: u32,
    pub mine_grams: u32,
    pub emp_rocket_grams: u32,
    pub emp_mine_grams: u32,
    pub flare_grams: u32,
    pub smoke_grams: u32,
    pub decoy_grams: u32,
    /// A mining rig: heavy, about twenty crystals' worth.
    pub mining_rig_grams: u32,
    /// Any weapon, about ten crystals' worth. All weigh the same, so swapping the fitted
    /// weapon for a carried one never changes the load.
    pub weapon_grams: u32,
    /// Modules carried as gear, roughly as heavy as the modules are (`ModuleConfig`): a
    /// frame about ten crystals' worth, an engine's machinery and the core more than
    /// their size alone.
    pub basic_bow_grams: u32,
    pub ram_bow_grams: u32,
    pub basic_core_grams: u32,
    pub large_core_grams: u32,
    pub fusion_core_grams: u32,
    pub frame_grams: u32,
    pub cargo_pod_grams: u32,
    pub stern_grams: u32,
    pub small_engine_grams: u32,
    pub large_engine_grams: u32,
    pub double_engine_grams: u32,
    pub vectored_engine_grams: u32,
    pub basic_jets_grams: u32,
    pub strong_jets_grams: u32,
    pub vectored_jets_grams: u32,
}

impl Default for HoldConfig {
    fn default() -> Self {
        Self {
            load_kilograms_per_gram: 0.0004,
            crystal_grams: 32,
            shield_charge_grams: 128,
            repair_kit_grams: 128,
            basic_probe_grams: 64,
            drone_probe_grams: 160,
            rocket_grams: 256,
            mine_grams: 192,
            emp_rocket_grams: 256,
            emp_mine_grams: 192,
            flare_grams: 64,
            smoke_grams: 128,
            decoy_grams: 160,
            mining_rig_grams: 640,
            weapon_grams: 320,
            basic_bow_grams: 256,
            ram_bow_grams: 640,
            basic_core_grams: 512,
            large_core_grams: 1024,
            fusion_core_grams: 1536,
            frame_grams: 320,
            cargo_pod_grams: 320,
            stern_grams: 256,
            small_engine_grams: 192,
            large_engine_grams: 384,
            double_engine_grams: 640,
            vectored_engine_grams: 512,
            basic_jets_grams: 64,
            strong_jets_grams: 128,
            vectored_jets_grams: 192,
        }
    }
}

impl HoldConfig {
    pub fn grams(&self, thing: Thing) -> u32 {
        match thing {
            Thing::Item(ItemKind::ShieldCharge) => self.shield_charge_grams,
            Thing::Item(ItemKind::RepairKit) => self.repair_kit_grams,
            Thing::Item(ItemKind::BasicProbe) => self.basic_probe_grams,
            Thing::Item(ItemKind::DroneProbe) => self.drone_probe_grams,
            Thing::Item(ItemKind::Rocket) => self.rocket_grams,
            Thing::Item(ItemKind::Mine) => self.mine_grams,
            Thing::Item(ItemKind::EmpRocket) => self.emp_rocket_grams,
            Thing::Item(ItemKind::EmpMine) => self.emp_mine_grams,
            Thing::Item(ItemKind::Flare) => self.flare_grams,
            Thing::Item(ItemKind::Smoke) => self.smoke_grams,
            Thing::Item(ItemKind::Decoy) => self.decoy_grams,
            Thing::Item(ItemKind::MiningRig) => self.mining_rig_grams,
            Thing::Weapon(_) => self.weapon_grams,
            Thing::Module(module) => self.module_grams(module),
        }
    }

    pub fn module_grams(&self, module: Module) -> u32 {
        match module {
            Module::Bow(Bow::Basic) => self.basic_bow_grams,
            Module::Bow(Bow::Ram) => self.ram_bow_grams,
            Module::Core(Core::Basic) => self.basic_core_grams,
            Module::Core(Core::Large) => self.large_core_grams,
            Module::Core(Core::Fusion) => self.fusion_core_grams,
            Module::Frame => self.frame_grams,
            Module::CargoPod => self.cargo_pod_grams,
            Module::Stern => self.stern_grams,
            Module::Engine(Engine::Small) => self.small_engine_grams,
            Module::Engine(Engine::Large) => self.large_engine_grams,
            Module::Engine(Engine::Double) => self.double_engine_grams,
            Module::Engine(Engine::Vectored) => self.vectored_engine_grams,
            Module::Jets(Jets::Basic) => self.basic_jets_grams,
            Module::Jets(Jets::Strong) => self.strong_jets_grams,
            Module::Jets(Jets::Vectored) => self.vectored_jets_grams,
        }
    }

    /// What all of `gear` weighs.
    pub fn gear_grams(&self, gear: &Gear) -> u32 {
        gear.things().map(|thing| self.grams(thing)).sum()
    }
}

/// One thing a hold carries, other than crystals: an item, a weapon or a module.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Thing {
    Item(ItemKind),
    Weapon(WeaponKind),
    Module(Module),
}

/// Everything a ship carries, within a capacity by weight.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Hold {
    /// From the ship's modules.
    capacity_grams: u32,
    crystals: Crystals,
    shield_charges: u32,
    repair_kits: u32,
    #[serde(default)]
    basic_probes: u32,
    #[serde(default)]
    drone_probes: u32,
    #[serde(default)]
    rockets: u32,
    #[serde(default)]
    mines: u32,
    #[serde(default)]
    emp_rockets: u32,
    #[serde(default)]
    emp_mines: u32,
    #[serde(default)]
    flares: u32,
    #[serde(default)]
    smokes: u32,
    #[serde(default)]
    decoys: u32,
    #[serde(default)]
    mining_rigs: u32,
    /// Spare weapons, in the order the swap button brings them up.
    weapons: Vec<WeaponKind>,
    /// Found modules, carried out to the stash.
    #[serde(default)]
    modules: Vec<Module>,
}

impl Hold {
    pub fn with_capacity(capacity_grams: u32) -> Self {
        Self {
            capacity_grams,
            ..default()
        }
    }

    /// The ship's modules changed: what is already in it stays, even if it no longer fits.
    pub fn set_capacity(&mut self, capacity_grams: u32) {
        self.capacity_grams = capacity_grams;
    }

    pub fn capacity_grams(&self) -> u32 {
        self.capacity_grams
    }

    pub fn crystals(&self) -> Crystals {
        self.crystals
    }

    pub fn count(&self, kind: ItemKind) -> u32 {
        match kind {
            ItemKind::ShieldCharge => self.shield_charges,
            ItemKind::RepairKit => self.repair_kits,
            ItemKind::BasicProbe => self.basic_probes,
            ItemKind::DroneProbe => self.drone_probes,
            ItemKind::Rocket => self.rockets,
            ItemKind::Mine => self.mines,
            ItemKind::EmpRocket => self.emp_rockets,
            ItemKind::EmpMine => self.emp_mines,
            ItemKind::Flare => self.flares,
            ItemKind::Smoke => self.smokes,
            ItemKind::Decoy => self.decoys,
            ItemKind::MiningRig => self.mining_rigs,
        }
    }

    fn count_mut(&mut self, kind: ItemKind) -> &mut u32 {
        match kind {
            ItemKind::ShieldCharge => &mut self.shield_charges,
            ItemKind::RepairKit => &mut self.repair_kits,
            ItemKind::BasicProbe => &mut self.basic_probes,
            ItemKind::DroneProbe => &mut self.drone_probes,
            ItemKind::Rocket => &mut self.rockets,
            ItemKind::Mine => &mut self.mines,
            ItemKind::EmpRocket => &mut self.emp_rockets,
            ItemKind::EmpMine => &mut self.emp_mines,
            ItemKind::Flare => &mut self.flares,
            ItemKind::Smoke => &mut self.smokes,
            ItemKind::Decoy => &mut self.decoys,
            ItemKind::MiningRig => &mut self.mining_rigs,
        }
    }

    /// The spare weapons, the next one the swap button brings up first.
    pub fn weapons(&self) -> &[WeaponKind] {
        &self.weapons
    }

    /// The modules it carries, in the order it took them in.
    pub fn modules(&self) -> &[Module] {
        &self.modules
    }

    /// Items, weapons and modules, one entry each, without the crystals.
    pub fn gear(&self) -> Gear {
        Gear {
            items: ItemKind::ALL
                .into_iter()
                .flat_map(|kind| std::iter::repeat_n(kind, self.count(kind) as usize))
                .collect(),
            weapons: self.weapons.clone(),
            modules: self.modules.clone(),
        }
    }

    /// What it all weighs (g).
    pub fn load_grams(&self, config: &HoldConfig) -> u32 {
        self.crystals.units() * config.crystal_grams + config.gear_grams(&self.gear())
    }

    /// How much more it takes (g).
    pub fn free_grams(&self, config: &HoldConfig) -> u32 {
        self.capacity_grams.saturating_sub(self.load_grams(config))
    }

    /// How full it is, `0..=1`.
    pub fn fill(&self, config: &HoldConfig) -> f32 {
        (self.load_grams(config) as f32 / self.capacity_grams.max(1) as f32).min(1.0)
    }

    /// The share of the hold that crystals fill (0..1).
    pub fn crystal_share(&self, config: &HoldConfig) -> f32 {
        let crystal_grams = self.crystals.units() * config.crystal_grams;
        (crystal_grams as f32 / self.capacity_grams.max(1) as f32).min(1.0)
    }

    /// How many more crystal units fit.
    pub fn room_for_crystals(&self, config: &HoldConfig) -> u32 {
        self.free_grams(config) / config.crystal_grams.max(1)
    }

    pub fn fits(&self, thing: Thing, config: &HoldConfig) -> bool {
        config.grams(thing) <= self.free_grams(config)
    }

    /// Takes in as many of `crystals` as fit, the most valuable first; returns what it
    /// took.
    pub fn add_crystals(&mut self, mut crystals: Crystals, config: &HoldConfig) -> Crystals {
        let taken = crystals.take(self.room_for_crystals(config));
        self.crystals.add(taken);
        taken
    }

    /// Sets the crystals it holds, whether or not they fit.
    pub fn set_crystals(&mut self, crystals: Crystals) {
        self.crystals = crystals;
    }

    /// Gives out up to `units` crystals, the most valuable first; returns them.
    pub fn take_crystals(&mut self, units: u32) -> Crystals {
        self.crystals.take(units)
    }

    /// Takes in `thing` if it fits; returns whether it did.
    pub fn add(&mut self, thing: Thing, config: &HoldConfig) -> bool {
        let fits = self.fits(thing, config);
        if fits {
            self.put(thing);
        }
        fits
    }

    /// Takes in `thing` whether or not it fits.
    fn put(&mut self, thing: Thing) {
        match thing {
            Thing::Item(kind) => *self.count_mut(kind) += 1,
            Thing::Weapon(kind) => self.weapons.push(kind),
            Thing::Module(module) => self.modules.push(module),
        }
    }

    /// Takes in all of `gear`, whether or not it fits: a loadout fitted to the hold before
    /// the match, when the capacity may not be set yet.
    pub fn put_gear(&mut self, gear: &Gear) {
        for thing in gear.things() {
            self.put(thing);
        }
    }

    /// Takes in as much of `gear` as fits, in order; returns the rest.
    pub fn add_gear(&mut self, gear: &Gear, config: &HoldConfig) -> Gear {
        let mut rest = Gear::default();
        for thing in gear.things() {
            if !self.add(thing, config) {
                rest.push(thing);
            }
        }
        rest
    }

    /// Takes one item out if there is any; returns whether it did.
    pub fn remove_item(&mut self, kind: ItemKind) -> bool {
        let count = self.count_mut(kind);
        let had = *count > 0;
        if had {
            *count -= 1;
        }
        had
    }

    /// Takes one `thing` out if there is any; returns whether it did.
    pub fn remove(&mut self, thing: Thing) -> bool {
        match thing {
            Thing::Item(kind) => self.remove_item(kind),
            Thing::Weapon(kind) => remove_first(&mut self.weapons, kind),
            Thing::Module(module) => remove_first(&mut self.modules, module),
        }
    }

    /// Gives out up to `units` crystals of `kind`; returns them.
    pub fn take_crystals_of(&mut self, kind: CrystalKind, units: u32) -> Crystals {
        self.crystals.take_of(kind, units)
    }

    /// Swaps the `fitted` weapon for the spare `kind`, if it carries one; returns whether it
    /// did. `fitted` goes to the back of the spares, so fitting the first spare over and
    /// over cycles through them all.
    pub fn swap_weapon(&mut self, fitted: &mut WeaponKind, kind: WeaponKind) -> bool {
        if !remove_first(&mut self.weapons, kind) {
            return false;
        }
        self.weapons.push(std::mem::replace(fitted, kind));
        true
    }

    /// Gives out what no longer fits its capacity: the least valuable crystals first, then
    /// gear, the last it lists first.
    pub(crate) fn take_overflow(&mut self, config: &HoldConfig) -> (Crystals, Gear) {
        let mut crystals = Crystals::NONE;
        let excess = |hold: &Self| hold.load_grams(config).saturating_sub(hold.capacity_grams);
        for kind in CrystalKind::BY_WORTH.into_iter().rev() {
            let units = excess(self).div_ceil(config.crystal_grams.max(1));
            crystals.add(self.take_crystals_of(kind, units));
        }
        let mut gear = Gear::default();
        while excess(self) > 0 {
            let Some(thing) = self.gear().things().last() else {
                break;
            };
            self.remove(thing);
            gear.push(thing);
        }
        (crystals, gear)
    }

    /// Empties it, returning its crystals and everything else.
    pub fn take_all(&mut self) -> (Crystals, Gear) {
        let crystals = std::mem::take(&mut self.crystals);
        let gear = self.gear();
        *self = Self::with_capacity(self.capacity_grams);
        (crystals, gear)
    }

    /// Empties it of everything but its crystals, returning it.
    pub fn take_gear(&mut self) -> Gear {
        let gear = self.gear();
        *self = Self {
            crystals: self.crystals,
            ..Self::with_capacity(self.capacity_grams)
        };
        gear
    }
}

/// Removes the first `value` from `list`; returns whether there was one.
fn remove_first<T: PartialEq>(list: &mut Vec<T>, value: T) -> bool {
    let Some(index) = list.iter().position(|entry| *entry == value) else {
        return false;
    };
    list.remove(index);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_shares_the_weight() {
        let config = HoldConfig::default();
        let capacity = 60 * config.crystal_grams;
        let mut hold = Hold::with_capacity(capacity);
        assert_eq!(hold.room_for_crystals(&config), 60);
        assert!(hold.add(Thing::Weapon(WeaponKind::Cannon), &config));
        assert_eq!(
            hold.room_for_crystals(&config),
            60 - config.weapon_grams / config.crystal_grams
        );
        assert_eq!(
            hold.add_crystals(Crystals::of(CrystalKind::Common, 100), &config),
            Crystals::of(CrystalKind::Common, 50),
            "as many as fit"
        );
        assert!(!hold.add(Thing::Item(ItemKind::RepairKit), &config), "full");
        assert_eq!(hold.take_crystals(10).units(), 10);
        assert!(hold.add(Thing::Item(ItemKind::RepairKit), &config));
        assert_eq!(
            hold.load_grams(&config),
            capacity - 10 * config.crystal_grams + config.repair_kit_grams
        );
    }

    #[test]
    fn swapping_cycles_the_spare_weapons() {
        let config = HoldConfig::default();
        let mut hold = Hold::with_capacity(10_000);
        let mut fitted = WeaponKind::MiningLaser;
        assert!(
            !hold.swap_weapon(&mut fitted, WeaponKind::Cannon),
            "no spare"
        );
        hold.add(Thing::Weapon(WeaponKind::Cannon), &config);
        hold.add(Thing::Weapon(WeaponKind::GrenadeLauncher), &config);
        let load = hold.load_grams(&config);
        assert!(hold.swap_weapon(&mut fitted, WeaponKind::Cannon));
        assert_eq!(fitted, WeaponKind::Cannon);
        assert_eq!(
            hold.weapons(),
            [WeaponKind::GrenadeLauncher, WeaponKind::MiningLaser]
        );
        assert_eq!(hold.load_grams(&config), load, "a swap weighs the same");
        assert!(hold.swap_weapon(&mut fitted, WeaponKind::GrenadeLauncher));
        assert_eq!(
            hold.weapons(),
            [WeaponKind::MiningLaser, WeaponKind::Cannon]
        );
        assert!(!hold.swap_weapon(&mut fitted, WeaponKind::ChargeCannon));
    }

    #[test]
    fn things_and_crystals_come_out_by_kind() {
        let config = HoldConfig::default();
        let mut hold = Hold::with_capacity(10_000);
        hold.add(Thing::Item(ItemKind::Flare), &config);
        hold.add(Thing::Module(Module::CargoPod), &config);
        hold.add_crystals(Crystals::of(CrystalKind::Common, 12), &config);
        hold.add_crystals(Crystals::of(CrystalKind::Exotic, 3), &config);
        assert!(hold.remove(Thing::Module(Module::CargoPod)));
        assert!(!hold.remove(Thing::Module(Module::CargoPod)), "only one");
        assert!(!hold.remove(Thing::Weapon(WeaponKind::Cannon)));
        assert!(hold.remove(Thing::Item(ItemKind::Flare)));
        assert_eq!(
            hold.take_crystals_of(CrystalKind::Common, 10),
            Crystals::of(CrystalKind::Common, 10)
        );
        assert_eq!(
            hold.take_crystals_of(CrystalKind::Common, 10),
            Crystals::of(CrystalKind::Common, 2),
            "what is left"
        );
        assert_eq!(hold.crystals(), Crystals::of(CrystalKind::Exotic, 3));
    }

    #[test]
    fn modules_weigh_by_kind_and_come_out_as_gear() {
        let config = HoldConfig::default();
        let engine = Module::Engine(Engine::Large);
        let mut hold = Hold::with_capacity(config.frame_grams + config.large_engine_grams);
        assert!(hold.add(Thing::Module(Module::Frame), &config));
        assert!(
            !hold.fits(Thing::Module(Module::Core(Core::Basic)), &config),
            "a core outweighs what is left"
        );
        assert!(hold.add(Thing::Module(engine), &config));
        assert_eq!(hold.free_grams(&config), 0);
        hold.set_crystals(Crystals::of(CrystalKind::Rare, 3));
        let gear = hold.take_gear();
        assert_eq!(gear.modules, [Module::Frame, engine]);
        assert!(hold.modules().is_empty());
        assert_eq!(hold.crystals().units(), 3, "the crystals stay");
    }
}
