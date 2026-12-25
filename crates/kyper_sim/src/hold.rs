//! What a ship carries (`docs/PLAN.md` §6.3): substances, items, spare weapons, found
//! modules, valuables and materials in one [`Hold`], whose capacity is a weight that comes from
//! the ship's modules. Everything in it weighs something ([`HoldConfig`]), and its load adds to the ship's mass, so a full
//! hold is slow to get going and to turn.
//!
//! The fitted weapon is part of the ship, not the hold. Swapping it for a carried one
//! ([`Hold::swap_weapon`]) puts it into the hold at the back of the spares; every weapon
//! weighs the same, so a swap never overfills the hold. Modules in the hold are gear, not fitted:
//! the ship is built from its [`Fitting`](crate::fitting::Fitting) alone.

use std::iter::repeat_n;

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::fitting::{Bow, Core, Engine, Jets, Module};
use crate::item::ItemKind;
use crate::loadout::{Gear, take_first};
use crate::material::{MaterialKind, Materials};
use crate::part_damage::{ConditionPercent, DamagedPart};
use crate::substance::{SubstanceKind, Substances};
use crate::valuable::Valuable;
use crate::weapon::WeaponKind;

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<HoldConfig>()
        .register_type::<Hold>()
        .register_type::<HoldFill>()
        .init_resource::<HoldConfig>();
}

/// What things weigh in a hold (g). A ship's capacity is in the same unit
/// (`ShipOutput::hold_capacity_grams`). The load adds to the ship's mass: a full medium hold
/// (480 kg) makes the ship about 80% heavier, so a big load is felt, but the ship stays
/// flyable.
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct HoldConfig {
    pub substance_grams: u32,
    pub shield_charge_grams: u32,
    pub repair_kit_grams: u32,
    pub basic_probe_grams: u32,
    pub drone_probe_grams: u32,
    pub prospector_grams: u32,
    pub collector_drone_grams: u32,
    pub rocket_grams: u32,
    pub mine_grams: u32,
    pub emp_rocket_grams: u32,
    pub emp_mine_grams: u32,
    pub flare_grams: u32,
    pub smoke_grams: u32,
    pub decoy_grams: u32,
    /// A mining rig: heavy, about twenty units' worth.
    pub mining_rig_grams: u32,
    /// Half as heavy again.
    pub compressing_rig_grams: u32,
    pub canister_depot_grams: u32,
    /// Two fifths of a medium ship's hold.
    pub synthesizer_grams: u32,
    pub sentry_kit_grams: u32,
    pub warp_beacon_grams: u32,
    /// Any weapon, about ten units' worth. All weigh the same, so swapping the fitted
    /// weapon for a carried one never changes the load.
    pub weapon_grams: u32,
    /// Modules carried as gear: about ten units' worth for a frame, more for an engine's
    /// machinery and the core. These say how much room a module takes up, and are well below
    /// what it weighs fitted to a ship (`ModuleSpec::mass`), so a hold takes a few of them.
    pub basic_bow_grams: u32,
    pub ram_bow_grams: u32,
    pub scanner_bow_grams: u32,
    pub salvage_bow_grams: u32,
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
    pub relic_grams: u32,
    pub data_core_grams: u32,
    pub scrap_grams: u32,
    pub electronics_grams: u32,
    pub drone_core_grams: u32,
}

impl Default for HoldConfig {
    fn default() -> Self {
        Self {
            substance_grams: 3_200,
            shield_charge_grams: 12_800,
            repair_kit_grams: 12_800,
            basic_probe_grams: 6_400,
            drone_probe_grams: 16_000,
            prospector_grams: 19_200,
            collector_drone_grams: 19_200,
            rocket_grams: 25_600,
            mine_grams: 19_200,
            emp_rocket_grams: 25_600,
            emp_mine_grams: 19_200,
            flare_grams: 6_400,
            smoke_grams: 12_800,
            decoy_grams: 16_000,
            mining_rig_grams: 64_000,
            compressing_rig_grams: 96_000,
            canister_depot_grams: 64_000,
            synthesizer_grams: 192_000,
            sentry_kit_grams: 48_000,
            warp_beacon_grams: 32_000,
            weapon_grams: 32_000,
            basic_bow_grams: 25_600,
            ram_bow_grams: 64_000,
            scanner_bow_grams: 38_400,
            salvage_bow_grams: 51_200,
            basic_core_grams: 51_200,
            large_core_grams: 102_400,
            fusion_core_grams: 153_600,
            frame_grams: 32_000,
            cargo_pod_grams: 32_000,
            stern_grams: 25_600,
            small_engine_grams: 19_200,
            large_engine_grams: 38_400,
            double_engine_grams: 64_000,
            vectored_engine_grams: 51_200,
            basic_jets_grams: 6_400,
            strong_jets_grams: 12_800,
            vectored_jets_grams: 19_200,
            relic_grams: 32_000,
            data_core_grams: 12_800,
            scrap_grams: 9_600,
            electronics_grams: 3_200,
            drone_core_grams: 12_800,
        }
    }
}

/// `grams` in the unit of the ship's mass.
pub fn kilograms(grams: u32) -> f32 {
    grams as f32 / 1000.0
}

impl HoldConfig {
    pub fn grams(&self, thing: Thing) -> u32 {
        match thing {
            Thing::Item(ItemKind::ShieldCharge) => self.shield_charge_grams,
            Thing::Item(ItemKind::RepairKit) => self.repair_kit_grams,
            Thing::Item(ItemKind::BasicProbe) => self.basic_probe_grams,
            Thing::Item(ItemKind::DroneProbe) => self.drone_probe_grams,
            Thing::Item(ItemKind::Prospector) => self.prospector_grams,
            Thing::Item(ItemKind::CollectorDrone) => self.collector_drone_grams,
            Thing::Item(ItemKind::Rocket) => self.rocket_grams,
            Thing::Item(ItemKind::Mine) => self.mine_grams,
            Thing::Item(ItemKind::EmpRocket) => self.emp_rocket_grams,
            Thing::Item(ItemKind::EmpMine) => self.emp_mine_grams,
            Thing::Item(ItemKind::Flare) => self.flare_grams,
            Thing::Item(ItemKind::Smoke) => self.smoke_grams,
            Thing::Item(ItemKind::Decoy) => self.decoy_grams,
            Thing::Item(ItemKind::MiningRig) => self.mining_rig_grams,
            Thing::Item(ItemKind::CompressingRig) => self.compressing_rig_grams,
            Thing::Item(ItemKind::CanisterDepot) => self.canister_depot_grams,
            Thing::Item(ItemKind::Synthesizer) => self.synthesizer_grams,
            Thing::Item(ItemKind::SentryKit) => self.sentry_kit_grams,
            Thing::Item(ItemKind::WarpBeacon) => self.warp_beacon_grams,
            Thing::Weapon(_) => self.weapon_grams,
            Thing::Module(module) | Thing::DamagedPart(DamagedPart { module, .. }) => {
                self.module_grams(module)
            }
            Thing::Valuable(Valuable::Relic) => self.relic_grams,
            Thing::Valuable(Valuable::DataCore(_)) => self.data_core_grams,
            Thing::Material(MaterialKind::Scrap) => self.scrap_grams,
            Thing::Material(MaterialKind::Electronics) => self.electronics_grams,
            Thing::Material(MaterialKind::DroneCore) => self.drone_core_grams,
            Thing::Substance(_) => self.substance_grams,
        }
    }

    pub fn module_grams(&self, module: Module) -> u32 {
        match module {
            Module::Bow(Bow::Basic) => self.basic_bow_grams,
            Module::Bow(Bow::Ram) => self.ram_bow_grams,
            Module::Bow(Bow::Scanner) => self.scanner_bow_grams,
            Module::Bow(Bow::Salvage) => self.salvage_bow_grams,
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
        gear.entries()
            .map(|(thing, count)| self.grams(thing) * count)
            .sum()
    }
}

/// One thing a hold carries and the stash keeps: an item, a weapon, a module, a valuable or a
/// unit of a material or of substance.
#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum Thing {
    Item(ItemKind),
    Weapon(WeaponKind),
    /// A whole one.
    Module(Module),
    DamagedPart(DamagedPart),
    Valuable(Valuable),
    Material(MaterialKind),
    #[serde(alias = "Crystal")]
    Substance(SubstanceKind),
}

impl Thing {
    /// `module` in this condition.
    pub fn of_module(module: Module, condition: ConditionPercent) -> Self {
        match condition.is_whole() {
            true => Thing::Module(module),
            false => Thing::DamagedPart(DamagedPart { module, condition }),
        }
    }

    /// The same thing undamaged.
    pub fn whole(self) -> Self {
        self.as_module()
            .map_or(self, |(module, _)| Thing::Module(module))
    }

    /// Which module it is, and in what condition.
    pub fn as_module(self) -> Option<(Module, ConditionPercent)> {
        match self {
            Thing::Module(module) => Some((module, ConditionPercent::WHOLE)),
            Thing::DamagedPart(DamagedPart { module, condition }) => Some((module, condition)),
            Thing::Item(_)
            | Thing::Weapon(_)
            | Thing::Valuable(_)
            | Thing::Material(_)
            | Thing::Substance(_) => None,
        }
    }
}

/// Everything a ship carries, within a capacity by weight.
///
/// A secret of its player's (a scanner bow is there to find it out, [`crate::scan`]): on a
/// network client only the player's own ship has one, and of the others the client knows the
/// [`HoldFill`]. What it predicts of those takes it that their pilots carry what they use and
/// have room for what they take; the server corrects it.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Hold {
    /// From the ship's modules.
    capacity_grams: u32,
    substances: Substances,
    shield_charges: u32,
    repair_kits: u32,
    #[serde(default)]
    basic_probes: u32,
    #[serde(default)]
    drone_probes: u32,
    #[serde(default)]
    prospectors: u32,
    #[serde(default)]
    collector_drones: u32,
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
    sentry_kits: u32,
    #[serde(default)]
    compressing_rigs: u32,
    canister_depots: u32,
    #[serde(default)]
    synthesizers: u32,
    #[serde(default)]
    warp_beacons: u32,
    /// Spare weapons, in the order the swap button brings them up.
    weapons: Vec<WeaponKind>,
    /// Found modules, carried out to the stash.
    #[serde(default)]
    modules: Vec<Module>,
    #[serde(default)]
    damaged_parts: Vec<DamagedPart>,
    #[serde(default)]
    valuables: Vec<Valuable>,
    #[serde(default)]
    materials: Materials,
}

/// How full a ship's hold is, as its cargo pods show to everyone. In whole percent, so that the
/// weight of a single thing says little about what it is.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[reflect(Component)]
pub struct HoldFill {
    percent: u8,
}

impl HoldFill {
    pub fn of(hold: &Hold, config: &HoldConfig) -> Self {
        Self {
            percent: (hold.fill(config) * 100.0).round() as u8,
        }
    }

    /// `0..=1`.
    pub fn share(self) -> f32 {
        f32::from(self.percent) / 100.0
    }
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

    pub fn substances(&self) -> Substances {
        self.substances
    }

    pub fn materials(&self) -> Materials {
        self.materials
    }

    pub fn count(&self, kind: ItemKind) -> u32 {
        match kind {
            ItemKind::ShieldCharge => self.shield_charges,
            ItemKind::RepairKit => self.repair_kits,
            ItemKind::BasicProbe => self.basic_probes,
            ItemKind::DroneProbe => self.drone_probes,
            ItemKind::Prospector => self.prospectors,
            ItemKind::CollectorDrone => self.collector_drones,
            ItemKind::Rocket => self.rockets,
            ItemKind::Mine => self.mines,
            ItemKind::EmpRocket => self.emp_rockets,
            ItemKind::EmpMine => self.emp_mines,
            ItemKind::Flare => self.flares,
            ItemKind::Smoke => self.smokes,
            ItemKind::Decoy => self.decoys,
            ItemKind::MiningRig => self.mining_rigs,
            ItemKind::CompressingRig => self.compressing_rigs,
            ItemKind::CanisterDepot => self.canister_depots,
            ItemKind::Synthesizer => self.synthesizers,
            ItemKind::SentryKit => self.sentry_kits,
            ItemKind::WarpBeacon => self.warp_beacons,
        }
    }

    fn count_mut(&mut self, kind: ItemKind) -> &mut u32 {
        match kind {
            ItemKind::ShieldCharge => &mut self.shield_charges,
            ItemKind::RepairKit => &mut self.repair_kits,
            ItemKind::BasicProbe => &mut self.basic_probes,
            ItemKind::DroneProbe => &mut self.drone_probes,
            ItemKind::Prospector => &mut self.prospectors,
            ItemKind::CollectorDrone => &mut self.collector_drones,
            ItemKind::Rocket => &mut self.rockets,
            ItemKind::Mine => &mut self.mines,
            ItemKind::EmpRocket => &mut self.emp_rockets,
            ItemKind::EmpMine => &mut self.emp_mines,
            ItemKind::Flare => &mut self.flares,
            ItemKind::Smoke => &mut self.smokes,
            ItemKind::Decoy => &mut self.decoys,
            ItemKind::MiningRig => &mut self.mining_rigs,
            ItemKind::CompressingRig => &mut self.compressing_rigs,
            ItemKind::CanisterDepot => &mut self.canister_depots,
            ItemKind::Synthesizer => &mut self.synthesizers,
            ItemKind::SentryKit => &mut self.sentry_kits,
            ItemKind::WarpBeacon => &mut self.warp_beacons,
        }
    }

    /// The spare weapons, the next one the swap button brings up first.
    pub fn weapons(&self) -> &[WeaponKind] {
        &self.weapons
    }

    /// The whole modules it carries, in the order it took them in.
    pub fn modules(&self) -> &[Module] {
        &self.modules
    }

    /// The damaged ones it carries.
    pub fn damaged_parts(&self) -> &[DamagedPart] {
        &self.damaged_parts
    }

    /// The valuables it carries.
    pub fn valuables(&self) -> &[Valuable] {
        &self.valuables
    }

    /// Everything in it.
    pub fn gear(&self) -> Gear {
        Gear {
            items: ItemKind::ALL
                .into_iter()
                .flat_map(|kind| repeat_n(kind, self.count(kind) as usize))
                .collect(),
            weapons: self.weapons.clone(),
            modules: self.modules.clone(),
            damaged_parts: self.damaged_parts.clone(),
            valuables: self.valuables.clone(),
            materials: self.materials,
            substances: self.substances,
        }
    }

    /// What it all weighs (g).
    pub fn load_grams(&self, config: &HoldConfig) -> u32 {
        config.gear_grams(&self.gear())
    }

    /// How much more it takes (g).
    pub fn free_grams(&self, config: &HoldConfig) -> u32 {
        self.capacity_grams.saturating_sub(self.load_grams(config))
    }

    /// How full it is, `0..=1`.
    pub fn fill(&self, config: &HoldConfig) -> f32 {
        (self.load_grams(config) as f32 / self.capacity_grams.max(1) as f32).min(1.0)
    }

    /// What its substances weigh (g).
    pub fn substance_grams(&self, config: &HoldConfig) -> u32 {
        self.substances.units() * config.substance_grams
    }

    /// The share of the hold that substances fill (0..1).
    pub fn substance_share(&self, config: &HoldConfig) -> f32 {
        (self.substance_grams(config) as f32 / self.capacity_grams.max(1) as f32).min(1.0)
    }

    /// How many more substance units fit.
    pub fn room_for_substances(&self, config: &HoldConfig) -> u32 {
        self.free_grams(config) / config.substance_grams.max(1)
    }

    pub fn fits(&self, thing: Thing, config: &HoldConfig) -> bool {
        config.grams(thing) <= self.free_grams(config)
    }

    /// Takes in as many of `substances` as fit, the most valuable first; returns what it
    /// took.
    pub fn add_substances(
        &mut self,
        mut substances: Substances,
        config: &HoldConfig,
    ) -> Substances {
        let taken = substances.take(self.room_for_substances(config));
        self.substances.add(taken);
        taken
    }

    /// Sets the substances it holds, whether or not they fit.
    pub fn set_substances(&mut self, substances: Substances) {
        self.substances = substances;
    }

    /// Gives out up to `units` substances, the most valuable first; returns them.
    pub fn take_substances(&mut self, units: u32) -> Substances {
        self.substances.take(units)
    }

    /// Takes in `thing` if it fits; returns whether it did.
    pub fn add(&mut self, thing: Thing, config: &HoldConfig) -> bool {
        let fits = self.fits(thing, config);
        if fits {
            self.put(thing, 1);
        }
        fits
    }

    /// Takes in `count` of `thing` whether or not they fit.
    fn put(&mut self, thing: Thing, count: u32) {
        let entries = count as usize;
        match thing {
            Thing::Item(kind) => *self.count_mut(kind) += count,
            Thing::Weapon(kind) => self.weapons.extend(repeat_n(kind, entries)),
            Thing::Module(module) => self.modules.extend(repeat_n(module, entries)),
            Thing::DamagedPart(part) => self.damaged_parts.extend(repeat_n(part, entries)),
            Thing::Valuable(kind) => self.valuables.extend(repeat_n(kind, entries)),
            Thing::Material(kind) => self.materials.add(Materials::of(kind, count)),
            Thing::Substance(kind) => self.substances.add(Substances::of(kind, count)),
        }
    }

    /// Takes in all of `gear`, whether or not it fits: a loadout fitted to the hold before
    /// the match, when the capacity may not be set yet.
    pub fn put_gear(&mut self, gear: &Gear) {
        for (thing, count) in gear.entries() {
            self.put(thing, count);
        }
    }

    /// How many of `thing` fit.
    pub fn room_for(&self, thing: Thing, config: &HoldConfig) -> u32 {
        self.free_grams(config) / config.grams(thing).max(1)
    }

    /// Takes in up to `count` of `thing`, as many as fit; returns how many it did.
    pub fn add_up_to(&mut self, thing: Thing, count: u32, config: &HoldConfig) -> u32 {
        let taken = count.min(self.room_for(thing, config));
        self.put(thing, taken);
        taken
    }

    /// Takes in as much of `gear` as fits, in order; returns the rest.
    pub fn add_gear(&mut self, gear: &Gear, config: &HoldConfig) -> Gear {
        let mut rest = Gear::default();
        for (thing, count) in gear.entries() {
            let taken = self.add_up_to(thing, count, config);
            rest.add(thing, count - taken);
        }
        rest
    }

    /// Takes one item out if there is any; returns whether it did.
    pub fn remove_item(&mut self, kind: ItemKind) -> bool {
        self.take(Thing::Item(kind), 1) > 0
    }

    /// Takes out up to `count` of `thing`; returns how many it did.
    pub fn take(&mut self, thing: Thing, count: u32) -> u32 {
        match thing {
            Thing::Item(kind) => {
                let held = self.count_mut(kind);
                let taken = count.min(*held);
                *held -= taken;
                taken
            }
            Thing::Weapon(kind) => take_first(&mut self.weapons, &kind, count),
            Thing::Module(module) => take_first(&mut self.modules, &module, count),
            Thing::DamagedPart(part) => take_first(&mut self.damaged_parts, &part, count),
            Thing::Valuable(kind) => take_first(&mut self.valuables, &kind, count),
            Thing::Material(kind) => self.materials.take_of(kind, count),
            Thing::Substance(kind) => self.substances.take_of(kind, count).units(),
        }
    }

    /// Gives out up to `units` substances of `kind`; returns them.
    pub fn take_substances_of(&mut self, kind: SubstanceKind, units: u32) -> Substances {
        self.substances.take_of(kind, units)
    }

    /// Swaps the `fitted` weapon for the spare `kind`, if it carries one; returns whether it
    /// did. `fitted` goes to the back of the spares, so fitting the first spare over and
    /// over cycles through them all.
    pub fn swap_weapon(&mut self, fitted: &mut WeaponKind, kind: WeaponKind) -> bool {
        if self.take(Thing::Weapon(kind), 1) == 0 {
            return false;
        }
        self.weapons.push(std::mem::replace(fitted, kind));
        true
    }

    /// Gives out what no longer fits its capacity: the least valuable substances first, then
    /// the rest, the last it lists first.
    pub(crate) fn take_overflow(&mut self, config: &HoldConfig) -> Gear {
        let mut overflow = Gear::default();
        let excess = |hold: &Self| hold.load_grams(config).saturating_sub(hold.capacity_grams);
        for kind in SubstanceKind::BY_WORTH.into_iter().rev() {
            let units = excess(self).div_ceil(config.substance_grams.max(1));
            overflow
                .substances
                .add(self.take_substances_of(kind, units));
        }
        while excess(self) > 0 {
            let Some((thing, _)) = self.gear().entries().last() else {
                break;
            };
            overflow.add(thing, self.take(thing, 1));
        }
        overflow
    }

    /// Empties it, returning everything it held.
    pub fn take_all(&mut self) -> Gear {
        let gear = self.gear();
        *self = Self::with_capacity(self.capacity_grams);
        gear
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_shares_the_weight() {
        let config = HoldConfig::default();
        let capacity = 60 * config.substance_grams;
        let mut hold = Hold::with_capacity(capacity);
        assert_eq!(hold.room_for_substances(&config), 60);
        assert!(hold.add(Thing::Weapon(WeaponKind::Cannon), &config));
        assert_eq!(
            hold.room_for_substances(&config),
            60 - config.weapon_grams / config.substance_grams
        );
        assert_eq!(
            hold.add_substances(Substances::of(SubstanceKind::Brack, 100), &config),
            Substances::of(SubstanceKind::Brack, 50),
            "as many as fit"
        );
        assert!(!hold.add(Thing::Item(ItemKind::RepairKit), &config), "full");
        assert_eq!(hold.take_substances(10).units(), 10);
        assert!(hold.add(Thing::Item(ItemKind::RepairKit), &config));
        assert_eq!(
            hold.load_grams(&config),
            capacity - 10 * config.substance_grams + config.repair_kit_grams
        );
    }

    /// What an extracted ship brings out is what [`Hold::take_all`] gives.
    #[test]
    fn materials_come_out_with_the_rest() {
        let config = HoldConfig::default();
        let mut hold = Hold::with_capacity(60 * config.substance_grams);
        let scrap = Thing::Material(MaterialKind::Scrap);
        assert_eq!(hold.add_up_to(scrap, 3, &config), 3);
        assert!(hold.add(Thing::Material(MaterialKind::DroneCore), &config));
        let gear = hold.take_all();
        assert_eq!(gear.materials.units_of(MaterialKind::Scrap), 3);
        assert_eq!(gear.materials.units_of(MaterialKind::DroneCore), 1);
        assert!(hold.materials().is_empty());
    }

    #[test]
    fn swapping_cycles_the_spare_weapons() {
        let config = HoldConfig::default();
        let mut hold = Hold::with_capacity(1_000_000);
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
    fn things_and_substances_come_out_by_kind() {
        let config = HoldConfig::default();
        let mut hold = Hold::with_capacity(1_000_000);
        hold.add(Thing::Item(ItemKind::Flare), &config);
        hold.add(Thing::Module(Module::CargoPod), &config);
        hold.add_substances(Substances::of(SubstanceKind::Brack, 12), &config);
        hold.add_substances(Substances::of(SubstanceKind::Morvane, 3), &config);
        assert_eq!(hold.take(Thing::Module(Module::CargoPod), 2), 1, "only one");
        assert_eq!(hold.take(Thing::Module(Module::CargoPod), 1), 0);
        assert_eq!(hold.take(Thing::Weapon(WeaponKind::Cannon), 1), 0);
        assert_eq!(hold.take(Thing::Item(ItemKind::Flare), 1), 1);
        let brack = Thing::Substance(SubstanceKind::Brack);
        assert_eq!(hold.take(brack, 10), 10);
        assert_eq!(hold.take(brack, 10), 2, "what is left");
        assert_eq!(hold.substances(), Substances::of(SubstanceKind::Morvane, 3));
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
        hold.set_substances(Substances::of(SubstanceKind::Halcene, 3));
        let gear = hold.take_all();
        assert_eq!(gear.modules, [Module::Frame, engine]);
        assert_eq!(gear.substances.units(), 3);
        assert!(hold.gear().is_empty());
    }

    /// As many of each stack as fit; the rest comes back.
    #[test]
    fn gear_goes_in_as_far_as_it_fits() {
        let config = HoldConfig::default();
        let halcene = Thing::Substance(SubstanceKind::Halcene);
        let mut hold = Hold::with_capacity(100 * config.substance_grams);
        let mut gear = Gear::default();
        gear.add(halcene, 150);
        gear.push(Thing::Item(ItemKind::Flare));
        let rest = hold.add_gear(&gear, &config);
        assert_eq!(
            hold.substances(),
            Substances::of(SubstanceKind::Halcene, 100)
        );
        assert_eq!(rest.count_of(halcene), 50);
        assert_eq!(rest.count(ItemKind::Flare), 1);
    }
}
