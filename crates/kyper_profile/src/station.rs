//! What the player's base station can make (`docs/PLAN.md` §12.4). **Blueprints** say what, and
//! **fabricators** how complex it may be; both are the [`Station`]'s, which no match touches but to
//! teach it more. What a thing takes to make is its [`Recipe`].

use std::collections::{BTreeMap, BTreeSet};

use kyper_sim::fitting::{Bow, Core, Engine, Jets, Module};
use kyper_sim::hold::Thing;
use kyper_sim::item::ItemKind;
use kyper_sim::loadout::Gear;
use kyper_sim::material::{MaterialKind, Materials};
use kyper_sim::rarity::Rarity;
use kyper_sim::substance::{SubstanceKind, Substances};
use kyper_sim::valuable::Valuable;
use kyper_sim::weapon::WeaponKind;
use rand::seq::IteratorRandom;
use serde::{Deserialize, Serialize};

use crate::Profile;

/// What the player builds things with. Each makes its own kind of thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum FabricatorKind {
    ShipParts,
    Weapons,
    /// Items and machines.
    Equipment,
}

impl FabricatorKind {
    pub const ALL: [FabricatorKind; 3] = [
        FabricatorKind::ShipParts,
        FabricatorKind::Weapons,
        FabricatorKind::Equipment,
    ];
}

/// How complex a thing a fabricator can make.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum FabricatorLevel {
    /// Common and rare things.
    One,
    /// Exotic ones too.
    Two,
    /// Legendary ones too.
    Three,
}

impl FabricatorLevel {
    pub const ALL: [FabricatorLevel; 3] = [
        FabricatorLevel::One,
        FabricatorLevel::Two,
        FabricatorLevel::Three,
    ];

    /// The lowest level that makes things of this class.
    pub fn needed_for(rarity: Rarity) -> Self {
        match rarity {
            Rarity::Common | Rarity::Rare => FabricatorLevel::One,
            Rarity::Exotic => FabricatorLevel::Two,
            Rarity::Legendary => FabricatorLevel::Three,
        }
    }

    /// The level after `current`; the first one if the fabricator isn't built (`None`).
    pub fn after(current: Option<Self>) -> Option<Self> {
        match current {
            None => Some(FabricatorLevel::One),
            Some(FabricatorLevel::One) => Some(FabricatorLevel::Two),
            Some(FabricatorLevel::Two) => Some(FabricatorLevel::Three),
            Some(FabricatorLevel::Three) => None,
        }
    }
}

/// What making a thing or building a fabricator uses up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cost {
    pub credits: u64,
    pub substances: Substances,
    pub materials: Materials,
}

impl Cost {
    /// Only credits, to add the rest to.
    fn credits(credits: u64) -> Self {
        Self {
            credits,
            substances: Substances::NONE,
            materials: Materials::NONE,
        }
    }

    fn substance(mut self, kind: SubstanceKind, units: u32) -> Self {
        self.substances.add(Substances::of(kind, units));
        self
    }

    fn material(mut self, kind: MaterialKind, units: u32) -> Self {
        self.materials.add(Materials::of(kind, units));
        self
    }

    /// The substances and materials, as the stash counts them.
    pub fn gear(&self) -> Gear {
        Gear {
            substances: self.substances,
            materials: self.materials,
            ..Gear::default()
        }
    }
}

/// How a thing is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Recipe {
    pub fabricator: FabricatorKind,
    /// The lowest level of the fabricator that makes it.
    pub level: FabricatorLevel,
    pub cost: Cost,
}

/// Where players get a thing from, besides finding it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    /// Made at the station. The trader has the common ones too.
    Made(Recipe),
    /// Nobody makes it, but the trader has it.
    Bought,
    FoundOnly,
}

/// Where `thing` comes from: the table of all recipes. What goes into a thing sells for at least
/// what the thing does, so making things to sell earns nothing, and for less than the thing
/// costs, so making is worth it.
pub fn source(thing: Thing) -> Source {
    let (fabricator, cost) = match thing {
        Thing::Item(kind) => match item_cost(kind) {
            Some(cost) => (FabricatorKind::Equipment, cost),
            None => return Source::FoundOnly,
        },
        Thing::Weapon(kind) => (FabricatorKind::Weapons, weapon_cost(kind)),
        Thing::Module(module) => (FabricatorKind::ShipParts, module_cost(module)),
        Thing::Substance(
            SubstanceKind::Brack | SubstanceKind::Halcene | SubstanceKind::Morvane,
        ) => {
            return Source::Bought;
        }
        // Machines make them, in a match.
        Thing::Substance(SubstanceKind::Pressed | SubstanceKind::Fused) => {
            return Source::FoundOnly;
        }
        // A part is only ever made whole.
        Thing::DamagedPart(_) | Thing::Valuable(_) | Thing::Material(_) => {
            return Source::FoundOnly;
        }
    };
    Source::Made(Recipe {
        fabricator,
        level: FabricatorLevel::needed_for(thing.rarity()),
        cost,
    })
}

/// `None` for what can only be found.
fn item_cost(kind: ItemKind) -> Option<Cost> {
    use MaterialKind::{DroneCore, Electronics, Scrap};
    use SubstanceKind::{Brack, Halcene};
    let cost = match kind {
        ItemKind::ShieldCharge => Cost::credits(10)
            .substance(Brack, 15)
            .material(Electronics, 1),
        ItemKind::RepairKit => Cost::credits(15).substance(Brack, 20).material(Scrap, 3),
        ItemKind::BasicProbe => Cost::credits(5).material(Electronics, 1),
        ItemKind::DroneProbe => Cost::credits(25)
            .material(Electronics, 1)
            .material(DroneCore, 1),
        ItemKind::Prospector => Cost::credits(60)
            .material(Scrap, 3)
            .material(Electronics, 3)
            .material(DroneCore, 1),
        ItemKind::CollectorDrone => Cost::credits(60)
            .material(Scrap, 3)
            .material(Electronics, 3)
            .material(DroneCore, 1),
        ItemKind::Rocket => Cost::credits(20).substance(Brack, 20).material(Scrap, 2),
        ItemKind::Mine => Cost::credits(15).substance(Brack, 15).material(Scrap, 2),
        ItemKind::EmpRocket => Cost::credits(20)
            .substance(Halcene, 5)
            .material(Scrap, 2)
            .material(Electronics, 2),
        ItemKind::EmpMine => Cost::credits(15)
            .substance(Halcene, 5)
            .material(Scrap, 1)
            .material(Electronics, 1),
        ItemKind::Flare => Cost::credits(10).substance(Brack, 10).material(Scrap, 1),
        ItemKind::Smoke => Cost::credits(15).substance(Brack, 15).material(Scrap, 1),
        ItemKind::Decoy => Cost::credits(10)
            .material(Scrap, 1)
            .material(Electronics, 2),
        ItemKind::MiningRig => Cost::credits(80)
            .substance(Brack, 40)
            .material(Scrap, 6)
            .material(Electronics, 2),
        ItemKind::CanisterDepot => Cost::credits(20)
            .material(Scrap, 5)
            .material(Electronics, 1)
            .material(DroneCore, 3),
        ItemKind::CompressingRig => Cost::credits(160)
            .substance(Halcene, 20)
            .material(Scrap, 12)
            .material(Electronics, 6),
        ItemKind::Synthesizer => Cost::credits(40)
            .substance(Halcene, 15)
            .material(Scrap, 10)
            .material(Electronics, 4)
            .material(DroneCore, 2),
        ItemKind::SentryKit => Cost::credits(100)
            .substance(Halcene, 5)
            .material(Scrap, 6)
            .material(Electronics, 4),
        ItemKind::WarpBeacon => return None,
    };
    Some(cost)
}

fn weapon_cost(kind: WeaponKind) -> Cost {
    use MaterialKind::{Electronics, Scrap};
    use SubstanceKind::{Brack, Halcene, Morvane};
    match kind {
        WeaponKind::MiningLaser => Cost::credits(45)
            .substance(Halcene, 10)
            .material(Scrap, 2)
            .material(Electronics, 1),
        WeaponKind::Cannon => Cost::credits(35).substance(Brack, 20).material(Scrap, 4),
        WeaponKind::GrenadeLauncher => Cost::credits(80)
            .substance(Halcene, 10)
            .material(Scrap, 6)
            .material(Electronics, 1),
        WeaponKind::IonCannon => Cost::credits(150)
            .substance(Morvane, 10)
            .material(Scrap, 4)
            .material(Electronics, 5),
        WeaponKind::ChargeCannon => Cost::credits(70)
            .substance(Morvane, 3)
            .material(Scrap, 4)
            .material(Electronics, 3),
    }
}

fn module_cost(module: Module) -> Cost {
    use MaterialKind::{DroneCore, Electronics, Scrap};
    use SubstanceKind::{Brack, Halcene, Morvane};
    match module {
        Module::Bow(Bow::Basic) => Cost::credits(15).substance(Brack, 10).material(Scrap, 2),
        Module::Bow(Bow::Ram) => Cost::credits(40).substance(Halcene, 8).material(Scrap, 8),
        Module::Bow(Bow::Scanner) => Cost::credits(130)
            .substance(Morvane, 8)
            .material(Scrap, 4)
            .material(Electronics, 8),
        Module::Bow(Bow::Salvage) => Cost::credits(70)
            .substance(Halcene, 10)
            .material(Scrap, 8)
            .material(Electronics, 1),
        Module::Core(Core::Basic) => Cost::credits(50)
            .substance(Brack, 30)
            .material(Scrap, 2)
            .material(Electronics, 1),
        Module::Core(Core::Large) => Cost::credits(150)
            .substance(Morvane, 10)
            .material(Scrap, 6)
            .material(Electronics, 5),
        Module::Core(Core::Fusion) => Cost::credits(300)
            .substance(Morvane, 25)
            .material(Scrap, 10)
            .material(Electronics, 8)
            .material(DroneCore, 2),
        Module::Frame | Module::Stern => Cost::credits(10).substance(Brack, 10).material(Scrap, 3),
        Module::CargoPod => Cost::credits(15).substance(Brack, 15).material(Scrap, 5),
        Module::Engine(Engine::Small) => Cost::credits(20).substance(Brack, 15).material(Scrap, 3),
        Module::Engine(Engine::Large) => Cost::credits(35)
            .substance(Brack, 30)
            .material(Scrap, 3)
            .material(Electronics, 1),
        Module::Engine(Engine::Double) => Cost::credits(100)
            .substance(Halcene, 20)
            .material(Scrap, 6)
            .material(Electronics, 1),
        Module::Engine(Engine::Vectored) => Cost::credits(200)
            .substance(Morvane, 15)
            .material(Scrap, 6)
            .material(Electronics, 4)
            .material(DroneCore, 1),
        Module::Jets(Jets::Basic) => Cost::credits(5).substance(Brack, 5).material(Scrap, 1),
        Module::Jets(Jets::Strong) => Cost::credits(100)
            .substance(Halcene, 20)
            .material(Scrap, 4)
            .material(Electronics, 2),
        Module::Jets(Jets::Vectored) => Cost::credits(150)
            .substance(Morvane, 12)
            .material(Scrap, 4)
            .material(Electronics, 4)
            .material(DroneCore, 1),
    }
}

/// What building a fabricator (level one) or raising it to `level` costs. Each kind takes a material
/// and a substance that no other takes, so what the player goes after decides which one comes
/// first. A level is worth about the same for each kind, set against what a match pays on average,
/// about 380 credits' worth (`tests/balance.rs`): the first fabricator is there after about three
/// good ones, whichever it is, all of them at their highest level after some 25.
pub fn fabricator_cost(kind: FabricatorKind, level: FabricatorLevel) -> Cost {
    use FabricatorLevel::{One, Three, Two};
    use MaterialKind::{DroneCore, Electronics, Scrap};
    use SubstanceKind::{Brack, Halcene, Morvane};
    match kind {
        FabricatorKind::ShipParts => {
            let (credits, scrap, brack) = match level {
                One => (450, 15, 90),
                Two => (500, 30, 280),
                Three => (800, 50, 450),
            };
            Cost::credits(credits)
                .material(Scrap, scrap)
                .substance(Brack, brack)
        }
        FabricatorKind::Weapons => {
            let (credits, drone_cores, halcene) = match level {
                One => (450, 2, 15),
                Two => (500, 5, 45),
                Three => (800, 8, 75),
            };
            Cost::credits(credits)
                .material(DroneCore, drone_cores)
                .substance(Halcene, halcene)
        }
        // Only a little Morvane, so more credits.
        FabricatorKind::Equipment => {
            let (credits, electronics, morvane) = match level {
                One => (450, 6, 5),
                Two => (600, 14, 10),
                Three => (900, 24, 20),
            };
            Cost::credits(credits)
                .material(Electronics, electronics)
                .substance(Morvane, morvane)
        }
    }
}

/// Every thing with a recipe.
pub fn things_with_recipe() -> impl Iterator<Item = Thing> {
    let items = ItemKind::ALL.into_iter().map(Thing::Item);
    let weapons = WeaponKind::ALL.into_iter().map(Thing::Weapon);
    let modules = Module::ALL.into_iter().map(Thing::Module);
    items
        .chain(weapons)
        .chain(modules)
        .filter(|&thing| has_recipe(thing))
}

fn has_recipe(thing: Thing) -> bool {
    matches!(source(thing), Source::Made(_))
}

/// Whether a new player knows how to make it: the common things, and the mining rig, as mining
/// is what everybody starts with.
fn is_known_from_the_start(thing: Thing) -> bool {
    has_recipe(thing)
        && (thing.rarity() == Rarity::Common || thing == Thing::Item(ItemKind::MiningRig))
}

/// What lasts of a player's progress: never lost, whatever a match does to the stash.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Station {
    /// Beyond those known from the start, so a profile learns of new common things by itself.
    learned_blueprints: BTreeSet<Thing>,
    /// Those that are built.
    fabricators: BTreeMap<FabricatorKind, FabricatorLevel>,
}

impl Station {
    /// Whether the player has the blueprint of `thing`.
    pub fn knows(&self, thing: Thing) -> bool {
        is_known_from_the_start(thing) || self.learned_blueprints.contains(&thing)
    }

    /// `None` if it isn't built.
    pub fn fabricator(&self, kind: FabricatorKind) -> Option<FabricatorLevel> {
        self.fabricators.get(&kind).copied()
    }

    /// The things of this class a data core can still teach.
    pub fn unknown_things(&self, rarity: Rarity) -> impl Iterator<Item = Thing> {
        things_with_recipe().filter(move |&thing| thing.rarity() == rarity && !self.knows(thing))
    }

    /// The things, whole, whose blueprints bringing out `gear` would teach.
    pub fn new_blueprints(&self, gear: &Gear) -> BTreeSet<Thing> {
        let things = gear.entries().map(|(thing, _)| thing.whole());
        things
            .filter(|&thing| has_recipe(thing) && !self.knows(thing))
            .collect()
    }

    /// Learns the blueprint of `thing`, of the whole one if it is damaged; nothing if it has no
    /// recipe or is known already.
    pub(crate) fn learn(&mut self, thing: Thing) {
        let thing = thing.whole();
        if has_recipe(thing) && !self.knows(thing) {
            self.learned_blueprints.insert(thing);
        }
    }

    /// How to make `thing`, if the blueprint is known and its fabricator good enough.
    pub fn usable_recipe(&self, thing: Thing) -> Option<Recipe> {
        let Source::Made(recipe) = source(thing) else {
            return None;
        };
        let good_enough = self.fabricator(recipe.fabricator) >= Some(recipe.level);
        (self.knows(thing) && good_enough).then_some(recipe)
    }
}

impl Profile {
    /// Whether the credits and what the loadout doesn't take cover `cost`.
    pub fn can_pay(&self, cost: &Cost) -> bool {
        self.stash.credits >= cost.credits
            && cost
                .gear()
                .entries()
                .all(|(thing, count)| self.spare_count(thing) >= count)
    }

    /// Pays all of `cost`, or nothing if something is missing; returns whether it did.
    fn pay(&mut self, cost: &Cost) -> bool {
        if !self.can_pay(cost) || self.stash.take(&cost.gear()).is_err() {
            return false;
        }
        self.stash.credits -= cost.credits;
        true
    }

    /// Makes one `thing` for its recipe's cost and puts it in the stash; returns whether the
    /// station can ([`Station::usable_recipe`]) and the cost was covered.
    pub fn make(&mut self, thing: Thing) -> bool {
        let Some(recipe) = self.station.usable_recipe(thing) else {
            return false;
        };
        let paid = self.pay(&recipe.cost);
        if paid {
            self.stash.put_things(thing, 1);
        }
        paid
    }

    /// Builds a fabricator (level one) or raises it to `level`, one level at a time; returns
    /// whether that was the next level and its cost was covered.
    pub fn raise_fabricator(&mut self, kind: FabricatorKind, level: FabricatorLevel) -> bool {
        let next = FabricatorLevel::after(self.station.fabricator(kind));
        if next != Some(level) || !self.pay(&fabricator_cost(kind, level)) {
            return false;
        }
        self.station.fabricators.insert(kind, level);
        true
    }

    /// Uses up a data core of this class to learn a random blueprint of it; returns what it
    /// teaches. `None`, and the core stays, if there is none or nothing left to learn.
    pub fn decode_data_core(&mut self, rarity: Rarity) -> Option<Thing> {
        let core = Thing::Valuable(Valuable::DataCore(rarity));
        if self.spare_count(core) == 0 {
            return None;
        }
        let thing = self
            .station
            .unknown_things(rarity)
            .choose(&mut rand::rng())?;
        self.stash.take_up_to(core, 1);
        self.station.learn(thing);
        Some(thing)
    }
}

#[cfg(test)]
mod tests {
    use kyper_sim::part_damage::{ConditionPercent, DamagedPart};

    use super::*;
    use crate::{gear_worth, is_for_sale, price, sell_price};
    use kyper_sim::substance::DepositKind;

    const LAUNCHER: Thing = Thing::Weapon(WeaponKind::GrenadeLauncher);
    const VECTORED_ENGINE: Thing = Thing::Module(Module::Engine(Engine::Vectored));

    /// What it would bring in instead.
    fn worth(cost: &Cost) -> u64 {
        cost.credits + gear_worth(&cost.gear())
    }

    /// A profile with just what `costs` take together.
    fn profile_with<'a>(costs: impl IntoIterator<Item = &'a Cost>) -> Profile {
        let mut profile = Profile::default();
        for cost in costs {
            profile.stash.credits += cost.credits;
            profile.stash.put(&cost.gear());
        }
        profile
    }

    fn recipe(thing: Thing) -> Recipe {
        match source(thing) {
            Source::Made(recipe) => recipe,
            other => panic!("{thing:?}: {other:?}"),
        }
    }

    fn data_cores(rarity: Rarity, count: u32) -> Gear {
        let mut gear = Gear::default();
        gear.add(Thing::Valuable(Valuable::DataCore(rarity)), count);
        gear
    }

    /// And making a thing takes less than it costs, or would if the trader had it.
    #[test]
    fn making_things_to_sell_earns_nothing() {
        for thing in things_with_recipe() {
            let worth = worth(&recipe(thing).cost);
            assert!(worth >= sell_price(thing), "{thing:?}: {worth}");
            assert!(worth < price(thing), "{thing:?}: {worth}");
        }
    }

    #[test]
    fn the_trader_has_common_things_and_mined_substances_only() {
        for thing in things_with_recipe() {
            assert_eq!(is_for_sale(thing), thing.rarity() == Rarity::Common);
        }
        for kind in DepositKind::BY_WORTH {
            assert!(is_for_sale(Thing::Substance(kind.substance())));
        }
        assert!(!is_for_sale(Thing::Item(ItemKind::WarpBeacon)));
    }

    #[test]
    fn a_new_profile_knows_the_common_things_and_the_mining_rig() {
        let station = Profile::default().station;
        for thing in things_with_recipe() {
            let expected =
                thing.rarity() == Rarity::Common || thing == Thing::Item(ItemKind::MiningRig);
            assert_eq!(station.knows(thing), expected, "{thing:?}");
        }
        assert!(!station.knows(Thing::Item(ItemKind::WarpBeacon)));
        for kind in FabricatorKind::ALL {
            assert_eq!(station.fabricator(kind), None);
        }
    }

    /// Against what a match pays on average, substances, loot and materials together
    /// (`tests/balance.rs`).
    #[test]
    fn fabricators_take_a_few_good_matches_and_all_of_them_a_few_dozen() {
        const MATCH: u64 = 380;
        let mut all = 0;
        for level in FabricatorLevel::ALL {
            let worths = FabricatorKind::ALL.map(|kind| worth(&fabricator_cost(kind, level)));
            let (least, most) = (worths.iter().min().unwrap(), worths.iter().max().unwrap());
            assert!(most * 100 <= least * 105, "{level:?}: {worths:?}");
            if level == FabricatorLevel::One {
                assert!(*least >= MATCH && *most <= 3 * MATCH, "{worths:?}");
            }
            all += worths.iter().sum::<u64>();
        }
        assert!((20 * MATCH..=36 * MATCH).contains(&all), "{all}");
    }

    /// The same two things at every level, more of them each time.
    #[test]
    fn each_fabricator_takes_a_material_and_a_substance_of_its_own() {
        let mut taken = BTreeSet::new();
        for kind in FabricatorKind::ALL {
            let [first, second, third] = FabricatorLevel::ALL.map(|level| {
                let cost = fabricator_cost(kind, level);
                assert_eq!(cost.materials.kinds().count(), 1, "{kind:?} {level:?}");
                assert_eq!(cost.substances.kinds().count(), 1, "{kind:?} {level:?}");
                cost.gear().entries().collect::<BTreeMap<_, _>>()
            });
            assert!(first.keys().eq(second.keys()) && first.keys().eq(third.keys()));
            for (thing, count) in &first {
                assert!(*count < second[thing] && second[thing] < third[thing]);
                assert!(taken.insert(*thing), "{thing:?} is taken by two");
            }
        }
    }

    #[test]
    fn making_takes_the_blueprint_the_fabricator_and_the_cost() {
        let recipe = recipe(VECTORED_ENGINE);
        assert_eq!(recipe.level, FabricatorLevel::Two);
        let levels = [FabricatorLevel::One, FabricatorLevel::Two]
            .map(|level| fabricator_cost(FabricatorKind::ShipParts, level));
        let mut profile = profile_with(levels.iter().chain([&recipe.cost]));

        assert!(!profile.make(VECTORED_ENGINE), "nothing built");
        assert!(profile.raise_fabricator(FabricatorKind::ShipParts, FabricatorLevel::One));
        profile.station.learn(VECTORED_ENGINE);
        assert!(!profile.make(VECTORED_ENGINE), "too low a level");
        assert!(profile.raise_fabricator(FabricatorKind::ShipParts, FabricatorLevel::Two));
        profile.station.learned_blueprints.clear();
        let before = profile.clone();
        assert!(!profile.make(VECTORED_ENGINE), "no blueprint");
        assert_eq!(profile, before);
        profile.station.learn(VECTORED_ENGINE);

        assert!(profile.make(VECTORED_ENGINE));
        assert_eq!(profile.stash.count(VECTORED_ENGINE), 1);
        assert_eq!(profile.stash.credits(), 0);
        assert_eq!(profile.stash.worth(), sell_price(VECTORED_ENGINE));
        assert!(!profile.make(VECTORED_ENGINE), "used up");
    }

    /// Each part of the cost counts, and what the loadout takes is not used up.
    #[test]
    fn a_cost_is_paid_in_full_or_not_at_all() {
        let kit = Thing::Item(ItemKind::RepairKit);
        let cost = recipe(kit).cost;
        let mut stocked = profile_with([&cost]);
        stocked
            .station
            .fabricators
            .insert(FabricatorKind::Equipment, FabricatorLevel::One);

        let mut short = vec![stocked.clone(); 2];
        short[0].stash.credits -= 1;
        short[1]
            .loadout
            .carried
            .add(Thing::Substance(SubstanceKind::Brack), 1);
        for (thing, _) in cost.gear().entries() {
            let mut lacking = stocked.clone();
            lacking.stash.take_up_to(thing, 1);
            short.push(lacking);
        }
        for mut profile in short {
            let before = profile.clone();
            assert!(!profile.make(kit));
            assert_eq!(profile, before);
        }
        assert!(stocked.make(kit));
    }

    #[test]
    fn a_fabricator_is_built_and_raised_level_by_level() {
        let kind = FabricatorKind::Weapons;
        let costs = FabricatorLevel::ALL.map(|level| fabricator_cost(kind, level));
        let mut profile = profile_with(&costs);
        for level in FabricatorLevel::ALL {
            for other in FabricatorLevel::ALL {
                if other != level {
                    assert!(!profile.raise_fabricator(kind, other), "{other:?}");
                }
            }
            assert!(profile.raise_fabricator(kind, level));
            assert_eq!(profile.station.fabricator(kind), Some(level));
        }
        assert_eq!(profile.stash, crate::Stash::default(), "all paid");
        assert_eq!(profile.station.fabricator(FabricatorKind::Equipment), None);
        assert!(!profile.raise_fabricator(FabricatorKind::Equipment, FabricatorLevel::One));
    }

    /// Then the core can only be sold.
    #[test]
    fn data_cores_teach_what_is_unknown_until_nothing_is_left() {
        for rarity in [Rarity::Rare, Rarity::Exotic, Rarity::Legendary] {
            let core = Thing::Valuable(Valuable::DataCore(rarity));
            let mut profile = Profile::default();
            assert_eq!(profile.decode_data_core(rarity), None, "no core");
            let unknown = profile.station.unknown_things(rarity).count() as u32;
            assert!(unknown > 0);
            profile.stash.put(&data_cores(rarity, unknown + 1));
            for _ in 0..unknown {
                let before = profile.station.clone();
                let thing = profile.decode_data_core(rarity).unwrap();
                assert_eq!(thing.rarity(), rarity);
                assert!(!before.knows(thing) && profile.station.knows(thing));
            }
            assert_eq!(profile.decode_data_core(rarity), None);
            assert_eq!(profile.stash.count(core), 1);
            assert_eq!(profile.sell(core, 1), 1);
        }
    }

    #[test]
    fn only_things_with_a_recipe_are_learned() {
        let mut station = Station::default();
        for thing in [
            Thing::Item(ItemKind::WarpBeacon),
            Thing::Valuable(Valuable::Relic),
            Thing::Material(MaterialKind::DroneCore),
            Thing::Substance(SubstanceKind::Morvane),
            Thing::Item(ItemKind::RepairKit),
        ] {
            station.learn(thing);
        }
        assert_eq!(station, Station::default());
        station.learn(LAUNCHER);
        station.learn(Thing::DamagedPart(DamagedPart {
            module: Module::Engine(Engine::Vectored),
            condition: ConditionPercent::new(30),
        }));
        assert!(station.knows(LAUNCHER) && station.knows(VECTORED_ENGINE));
        assert_eq!(station.learned_blueprints.len(), 2);
    }

    /// Each once, whatever its condition, and only what is unknown.
    #[test]
    fn gear_teaches_what_is_unknown() {
        let mut station = Station::default();
        station.learn(LAUNCHER);
        let mut gear = Gear::default();
        for thing in [
            LAUNCHER,
            VECTORED_ENGINE,
            Thing::DamagedPart(DamagedPart {
                module: Module::Engine(Engine::Vectored),
                condition: ConditionPercent::new(30),
            }),
            Thing::Item(ItemKind::RepairKit),
            Thing::Item(ItemKind::WarpBeacon),
        ] {
            gear.push(thing);
        }
        assert_eq!(station.new_blueprints(&gear), [VECTORED_ENGINE].into());
    }
}
