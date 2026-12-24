//! How rare the things are that a ship can carry (`docs/PLAN.md` §12.2). The class follows from
//! the kind of thing alone: there are no random stats, so the stash goes on counting by kind.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::fitting::{Bow, Core, Engine, Jets, Module};
use crate::hold::Thing;
use crate::item::ItemKind;
use crate::material::MaterialKind;
use crate::part_damage::DamagedPart;
use crate::substance::SubstanceKind;
use crate::valuable::Valuable;
use crate::weapon::WeaponKind;

/// From the most common up.
#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum Rarity {
    Common,
    Rare,
    Exotic,
    Legendary,
}

impl Thing {
    /// By what it costs (`kyper_profile::price`) and how seldom a hatch holds one
    /// ([`LootTable`](crate::salvage::LootTable)). A damaged part is as rare as a whole one.
    pub fn rarity(self) -> Rarity {
        match self {
            Thing::Item(kind) => item_rarity(kind),
            Thing::Weapon(kind) => weapon_rarity(kind),
            Thing::Module(module) | Thing::DamagedPart(DamagedPart { module, .. }) => {
                module_rarity(module)
            }
            Thing::Valuable(Valuable::Relic) => Rarity::Exotic,
            Thing::Valuable(Valuable::DataCore(rarity)) => rarity,
            Thing::Material(kind) => material_rarity(kind),
            Thing::Substance(kind) => substance_rarity(kind),
        }
    }
}

fn item_rarity(kind: ItemKind) -> Rarity {
    match kind {
        ItemKind::ShieldCharge
        | ItemKind::RepairKit
        | ItemKind::BasicProbe
        | ItemKind::Rocket
        | ItemKind::Mine
        | ItemKind::Flare
        | ItemKind::Smoke
        | ItemKind::Decoy => Rarity::Common,
        ItemKind::DroneProbe
        | ItemKind::Prospector
        | ItemKind::CollectorDrone
        | ItemKind::EmpRocket
        | ItemKind::EmpMine
        | ItemKind::MiningRig
        | ItemKind::CanisterDepot
        | ItemKind::SentryKit => Rarity::Rare,
        ItemKind::CompressingRig | ItemKind::Synthesizer => Rarity::Exotic,
        ItemKind::WarpBeacon => Rarity::Legendary,
    }
}

fn weapon_rarity(kind: WeaponKind) -> Rarity {
    match kind {
        WeaponKind::MiningLaser | WeaponKind::Cannon => Rarity::Common,
        WeaponKind::GrenadeLauncher | WeaponKind::ChargeCannon => Rarity::Rare,
        WeaponKind::IonCannon => Rarity::Exotic,
    }
}

fn module_rarity(module: Module) -> Rarity {
    match module {
        Module::Bow(Bow::Basic)
        | Module::Core(Core::Basic)
        | Module::Frame
        | Module::CargoPod
        | Module::Stern
        | Module::Engine(Engine::Small | Engine::Large)
        | Module::Jets(Jets::Basic) => Rarity::Common,
        Module::Bow(Bow::Ram | Bow::Salvage)
        | Module::Engine(Engine::Double)
        | Module::Jets(Jets::Strong) => Rarity::Rare,
        Module::Bow(Bow::Scanner)
        | Module::Core(Core::Large)
        | Module::Engine(Engine::Vectored)
        | Module::Jets(Jets::Vectored) => Rarity::Exotic,
        Module::Core(Core::Fusion) => Rarity::Legendary,
    }
}

fn material_rarity(kind: MaterialKind) -> Rarity {
    match kind {
        // What every other hatch holds is no discovery.
        MaterialKind::Scrap | MaterialKind::Electronics => Rarity::Common,
        MaterialKind::DroneCore => Rarity::Rare,
    }
}

fn substance_rarity(kind: SubstanceKind) -> Rarity {
    match kind {
        SubstanceKind::Brack => Rarity::Common,
        SubstanceKind::Halcene | SubstanceKind::Pressed => Rarity::Rare,
        SubstanceKind::Morvane | SubstanceKind::Fused => Rarity::Exotic,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::part_damage::ConditionPercent;
    use crate::salvage::SalvageConfig;

    #[test]
    fn a_damaged_part_is_as_rare_as_a_whole_one() {
        let worn = ConditionPercent::new(40);
        for module in Module::ALL {
            let damaged = Thing::of_module(module, worn);
            assert!(matches!(damaged, Thing::DamagedPart(_)));
            assert_eq!(damaged.rarity(), Thing::Module(module).rarity());
        }
    }

    /// A wreck's hatches hold what is rarer less often, class by class.
    #[test]
    fn wrecks_hold_rarer_classes_less_often() {
        let mut shares = [0.0; 4];
        for (weight, loot) in SalvageConfig::default().wreck_loot.odds(1) {
            if let Some(rarity) = loot.rarity() {
                shares[rarity as usize] += weight;
            }
        }
        assert!(shares.is_sorted_by(|more, less| more > less), "{shares:?}");
        assert!(shares[3] > 0.0, "a legendary thing can be found");
    }
}
