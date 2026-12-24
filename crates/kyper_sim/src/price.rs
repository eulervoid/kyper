//! What things are worth in credits. The base station trades by these prices
//! (`kyper_profile`); in a match a scan tells by them what a cargo is worth ([`crate::scan`]).

use crate::fitting::{Bow, Core, Engine, Jets, Module};
use crate::hold::Thing;
use crate::item::ItemKind;
use crate::part_damage::DamagedPart;
use crate::rarity::Rarity;
use crate::valuable::Valuable;
use crate::weapon::WeaponKind;

/// What a thing costs at the base station, if that sells it
/// (`kyper_profile::is_for_sale`); a damaged part
/// what a new one does without the repair.
pub fn price(thing: Thing) -> u64 {
    match thing {
        Thing::Item(ItemKind::ShieldCharge) => 50,
        Thing::Item(ItemKind::RepairKit) => 75,
        Thing::Item(ItemKind::BasicProbe) => 25,
        Thing::Item(ItemKind::DroneProbe) => 110,
        Thing::Item(ItemKind::Prospector) => 250,
        Thing::Item(ItemKind::Rocket) => 75,
        Thing::Item(ItemKind::Mine) => 60,
        Thing::Item(ItemKind::EmpRocket) => 90,
        Thing::Item(ItemKind::EmpMine) => 75,
        Thing::Item(ItemKind::Flare) => 35,
        Thing::Item(ItemKind::Smoke) => 50,
        Thing::Item(ItemKind::Decoy) => 60,
        Thing::Item(ItemKind::MiningRig) => 300,
        Thing::Item(ItemKind::WarpBeacon) => 1200,
        Thing::Weapon(WeaponKind::MiningLaser) => 150,
        Thing::Weapon(WeaponKind::Cannon) => 100,
        Thing::Weapon(WeaponKind::GrenadeLauncher) => 225,
        Thing::Weapon(WeaponKind::ChargeCannon) => 300,
        Thing::Weapon(WeaponKind::IonCannon) => 500,
        Thing::Module(module) => module_price(module),
        // What it takes to have one like it.
        Thing::DamagedPart(part) => module_price(part.module) - repair_cost(part),
        Thing::Valuable(kind) => valuable_price(kind),
        // So that they sell for their credits.
        Thing::Material(kind) => 2 * u64::from(kind.credits()),
        Thing::Crystal(kind) => 2 * u64::from(kind.credits()),
    }
}

/// Twice what they sell for: a relic is all about its credits, while a data core is worth more
/// to who can decode it than to the trader.
fn valuable_price(kind: Valuable) -> u64 {
    match kind {
        Valuable::Relic => 1000,
        // There is none; it would hold what everybody knows.
        Valuable::DataCore(Rarity::Common) => 0,
        Valuable::DataCore(Rarity::Rare) => 300,
        Valuable::DataCore(Rarity::Exotic) => 700,
        Valuable::DataCore(Rarity::Legendary) => 1500,
    }
}

/// What the trader pays for a thing: half its [`price`], and for a damaged part that much of a
/// whole one's as is left of it.
pub fn sell_price(thing: Thing) -> u64 {
    match thing {
        Thing::DamagedPart(part) => {
            let whole = sell_price(Thing::Module(part.module));
            whole * u64::from(part.condition.percent()) / 100
        }
        Thing::Item(_)
        | Thing::Weapon(_)
        | Thing::Module(_)
        | Thing::Valuable(_)
        | Thing::Material(_)
        | Thing::Crystal(_) => price(thing) / 2,
    }
}

/// What making a damaged part whole costs: just what it then sells for more. So repairing to sell
/// gains nothing, a repair costs half a new part at most, less than selling the damaged one and
/// buying a new one would, and the damage a match does (`kyper_profile::MatchBalance`) is what repairing it
/// costs.
pub fn repair_cost(part: DamagedPart) -> u64 {
    sell_price(Thing::Module(part.module)) - sell_price(Thing::DamagedPart(part))
}

/// What a module costs at the base station, until crafting makes them (`docs/PLAN.md`
/// §11.3).
pub fn module_price(module: Module) -> u64 {
    match module {
        Module::Bow(Bow::Basic) => 50,
        Module::Bow(Bow::Ram) => 200,
        Module::Bow(Bow::Scanner) => 500,
        Module::Bow(Bow::Salvage) => 250,
        Module::Core(Core::Basic) => 150,
        Module::Core(Core::Large) => 500,
        Module::Core(Core::Fusion) => 1125,
        Module::Frame => 50,
        Module::CargoPod => 75,
        Module::Stern => 50,
        Module::Engine(Engine::Small) => 75,
        Module::Engine(Engine::Large) => 125,
        Module::Engine(Engine::Double) => 300,
        // Premium: the gimbal turns a slow ship round.
        Module::Engine(Engine::Vectored) => 750,
        Module::Jets(Jets::Basic) => 25,
        Module::Jets(Jets::Strong) => 300,
        Module::Jets(Jets::Vectored) => 625,
    }
}
