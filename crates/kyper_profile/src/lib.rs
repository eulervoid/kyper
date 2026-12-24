//! What a player keeps between matches (`docs/PLAN.md` §11.2): their [`Profile`], with the
//! [`Stash`] they build loadouts from at the base station and put their hauls into.
//!
//! Plain data, no sim: the match only sees the [`Loadout`] a ship takes in and returns the
//! [`Haul`] it brought out. Profiles live in local files for now ([`Profile::load`],
//! [`Profile::save`]); later the server owns them, so they can't be edited.
//!
//! A match settles a profile in two steps: the loadout leaves the stash when the match
//! starts ([`Stash::take`]), and the haul comes in when it ends ([`Stash::bank`]). A match
//! left early, without results, gives the loadout back ([`Stash::put`]). What the match did to
//! the stash's worth is its [`MatchBalance`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kyper_sim::crystal::CrystalKind;
use kyper_sim::fitting::{Bow, Core, Engine, Fitting, Jets, Module, Segment, Spine};
use kyper_sim::hold::{HoldConfig, Thing};
use kyper_sim::item::ItemKind;
use kyper_sim::loadout::{Gear, Haul, Loadout, LoadoutFitting};
use kyper_sim::match_loop::ShipResult;
use kyper_sim::part_damage::{ConditionPercent, DamagedPart, FittedConditions};
use kyper_sim::ship_color::ShipColor;
use kyper_sim::ship_stats::ModuleConfig;
use kyper_sim::weapon::WeaponKind;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

/// What a thing costs at the base station; a damaged part, which nobody sells, what a new one
/// does without the repair.
pub fn price(thing: Thing) -> u64 {
    match thing {
        Thing::Item(ItemKind::ShieldCharge) => 50,
        Thing::Item(ItemKind::RepairKit) => 75,
        Thing::Item(ItemKind::BasicProbe) => 25,
        Thing::Item(ItemKind::DroneProbe) => 110,
        Thing::Item(ItemKind::Rocket) => 75,
        Thing::Item(ItemKind::Mine) => 60,
        Thing::Item(ItemKind::EmpRocket) => 90,
        Thing::Item(ItemKind::EmpMine) => 75,
        Thing::Item(ItemKind::Flare) => 35,
        Thing::Item(ItemKind::Smoke) => 50,
        Thing::Item(ItemKind::Decoy) => 60,
        Thing::Item(ItemKind::MiningRig) => 300,
        Thing::Weapon(WeaponKind::MiningLaser) => 150,
        Thing::Weapon(WeaponKind::Cannon) => 100,
        Thing::Weapon(WeaponKind::GrenadeLauncher) => 225,
        Thing::Weapon(WeaponKind::ChargeCannon) => 300,
        Thing::Module(module) => module_price(module),
        // No trader sells them ([`Stash::buy`]): what it takes to have one like it.
        Thing::DamagedPart(part) => module_price(part.module) - repair_cost(part),
        // So that they sell for their credits.
        Thing::Crystal(kind) => 2 * u64::from(kind.credits()),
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
        Thing::Item(_) | Thing::Weapon(_) | Thing::Module(_) | Thing::Crystal(_) => {
            price(thing) / 2
        }
    }
}

/// What making a damaged part whole costs: just what it then sells for more. So repairing to sell
/// gains nothing, a repair costs half a new part at most, less than selling the damaged one and
/// buying a new one would, and the damage a match does ([`MatchBalance`]) is what repairing it
/// costs.
pub fn repair_cost(part: DamagedPart) -> u64 {
    sell_price(Thing::Module(part.module)) - sell_price(Thing::DamagedPart(part))
}

/// What all of `gear` costs at the base station.
pub fn gear_price(gear: &Gear) -> u64 {
    gear.entries()
        .map(|(thing, count)| price(thing) * u64::from(count))
        .sum()
}

/// What all of `gear` would sell for.
pub fn gear_worth(gear: &Gear) -> u64 {
    gear.entries()
        .map(|(thing, count)| sell_price(thing) * u64::from(count))
        .sum()
}

/// What a match did to the stash a ship was outfitted from: what the ship took in against what
/// it brought out, kind by kind. Things of a kind are all alike, so one used up and another
/// like it found cancel out.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct MatchBalance {
    /// Brought out beyond what was taken in.
    pub found: Gear,
    /// Taken in and brought out again.
    pub kept: Gear,
    /// Taken in and not brought out: used up, thrown out, swapped for something else or lost
    /// with the ship. Of an own ship that came back, the parts that broke.
    pub expenses: Gear,
    /// Taken in and brought out in another condition.
    pub changed_parts: Vec<ChangedPart>,
}

/// A part a match left in another condition: damaged, or mended by a repair kit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChangedPart {
    pub module: Module,
    pub before: ConditionPercent,
    pub after: ConditionPercent,
}

impl ChangedPart {
    /// How much more it sells for; negative if it was damaged.
    pub fn value_gained(&self) -> i64 {
        let worth = |condition| sell_price(Thing::of_module(self.module, condition)) as i64;
        worth(self.after) - worth(self.before)
    }
}

impl MatchBalance {
    pub fn of(ship: &ShipResult) -> Self {
        let mut balance = Self {
            expenses: ship.taken_in.clone(),
            ..Self::default()
        };
        for (thing, count) in ship.haul.extracted.entries() {
            let kept = balance.expenses.take(thing, count);
            balance.kept.add(thing, kept);
            balance.found.add(thing, count - kept);
        }
        // A part missing in one condition and found in another is the same part, for all that
        // matters.
        let missing: Vec<Thing> = balance.expenses.entries().map(|(thing, _)| thing).collect();
        for before in missing {
            let Some((module, condition)) = before.as_module() else {
                continue;
            };
            let found = balance.found.entries().find_map(|(after, _)| {
                let (found_module, condition) = after.as_module()?;
                (found_module == module).then_some((after, condition))
            });
            if let Some((after, after_condition)) = found {
                balance.expenses.take(before, 1);
                balance.found.take(after, 1);
                balance.changed_parts.push(ChangedPart {
                    module,
                    before: condition,
                    after: after_condition,
                });
            }
        }
        balance
    }

    /// What the expenses would sell for, with what the damaged parts lost.
    pub fn spent(&self) -> u64 {
        let changes = self.changed_parts.iter().map(ChangedPart::value_gained);
        let damage: i64 = changes.filter(|&change| change < 0).sum();
        gear_worth(&self.expenses) + damage.unsigned_abs()
    }

    /// What the finds would sell for, with what the mended parts gained.
    pub fn earned(&self) -> u64 {
        let changes = self.changed_parts.iter().map(ChangedPart::value_gained);
        let mended: i64 = changes.filter(|&change| change > 0).sum();
        gear_worth(&self.found) + mended.unsigned_abs()
    }

    /// How much more what was found would sell for than what was spent; negative after a loss.
    /// Exactly how much the match changed the stash's worth ([`Stash::worth`]).
    pub fn value_gained(&self) -> i64 {
        self.earned() as i64 - self.spent() as i64
    }
}

/// What a module costs at the base station, until crafting makes them (`docs/PLAN.md`
/// §11.3).
pub fn module_price(module: Module) -> u64 {
    match module {
        Module::Bow(Bow::Basic) => 50,
        Module::Bow(Bow::Ram) => 200,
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

/// One player's progress.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub stash: Stash,
    /// The loadout picked last, to start from next time. Not taken from the stash yet.
    pub loadout: Loadout,
    /// What their ship is painted in, the free one and their own.
    #[serde(default)]
    pub ship_color: ShipColor,
}

/// What a player keeps between raids: credits, items, weapons, modules and crystals. The free ship and
/// the cannon it comes with are always there and never stashed.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stash {
    credits: u64,
    items: BTreeMap<ItemKind, u32>,
    weapons: BTreeMap<WeaponKind, u32>,
    /// Whole ones.
    #[serde(default)]
    modules: BTreeMap<Module, u32>,
    #[serde(default)]
    damaged_parts: BTreeMap<DamagedPart, u32>,
    #[serde(default)]
    crystals: BTreeMap<CrystalKind, u32>,
}

/// Taking gear the stash doesn't hold.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("the stash doesn't hold that")]
pub struct NotInStash;

impl Stash {
    pub fn credits(&self) -> u64 {
        self.credits
    }

    pub fn item_count(&self, kind: ItemKind) -> u32 {
        self.items.get(&kind).copied().unwrap_or(0)
    }

    pub fn weapon_count(&self, kind: WeaponKind) -> u32 {
        self.weapons.get(&kind).copied().unwrap_or(0)
    }

    pub fn module_count(&self, module: Module) -> u32 {
        self.modules.get(&module).copied().unwrap_or(0)
    }

    pub fn crystal_count(&self, kind: CrystalKind) -> u32 {
        self.crystals.get(&kind).copied().unwrap_or(0)
    }

    /// The kinds of damaged parts it holds, each condition of its own.
    pub fn damaged_parts(&self) -> impl Iterator<Item = DamagedPart> + '_ {
        self.damaged_parts.keys().copied()
    }

    /// How many of `thing` it holds.
    pub fn count(&self, thing: Thing) -> u32 {
        match thing {
            Thing::Item(kind) => self.item_count(kind),
            Thing::Weapon(kind) => self.weapon_count(kind),
            Thing::Module(module) => self.module_count(module),
            Thing::DamagedPart(part) => self.damaged_parts.get(&part).copied().unwrap_or(0),
            Thing::Crystal(kind) => self.crystal_count(kind),
        }
    }

    /// What everything in it would sell for ([`sell_price`]), without the credits. What the
    /// picked loadout takes counts too: it stays in the stash until the match starts.
    pub fn worth(&self) -> u64 {
        fn sum<K: Copy>(counts: &BTreeMap<K, u32>, thing: impl Fn(K) -> Thing) -> u64 {
            counts
                .iter()
                .map(|(&kind, &count)| sell_price(thing(kind)) * u64::from(count))
                .sum()
        }
        sum(&self.items, Thing::Item)
            + sum(&self.weapons, Thing::Weapon)
            + sum(&self.modules, Thing::Module)
            + sum(&self.damaged_parts, Thing::DamagedPart)
            + sum(&self.crystals, Thing::Crystal)
    }

    /// What of `gear` the stash lacks.
    pub fn missing(&self, gear: &Gear) -> Gear {
        let mut rest = self.clone();
        let mut missing = Gear::default();
        for (thing, count) in gear.entries() {
            missing.add(thing, count - rest.take_up_to(thing, count));
        }
        missing
    }

    /// The part of `loadout` the stash holds and its fitting's hold takes: what is left of a
    /// picked loadout after the stash lost some of it, or after a smaller fitting was
    /// picked. An own ship flies on without the cargo pods and engines it lacks, if one engine is
    /// left. Without its other modules or its weapon it is the free ship, with the picked weapon
    /// if the stash holds that, or else with its free cannon.
    pub fn fit(&self, loadout: &Loadout, hold: &HoldConfig, modules: &ModuleConfig) -> Loadout {
        let mut left = self.clone();
        let mut fitted = [&loadout.fitting, &LoadoutFitting::Free]
            .into_iter()
            .find_map(|fitting| {
                let mut rest = self.clone();
                let ship = Loadout {
                    fitting: rest.take_ship(fitting)?,
                    weapon: loadout.weapon,
                    carried: Gear::default(),
                };
                left.take(&ship.gear()).ok()?;
                Some(ship)
            })
            .unwrap_or_default();
        let mut free_grams = fitted.fitting.hold_capacity_grams(modules);
        for (thing, count) in loadout.carried.entries() {
            let grams = hold.grams(thing);
            let room = free_grams / grams.max(1);
            let taken = left.take_up_to(thing, count.min(room));
            free_grams -= grams * taken;
            fitted.carried.add(thing, taken);
        }
        fitted
    }

    /// Takes out what there is of a ship's modules, each part by [`Self::take_part`]; returns
    /// the ship they make, or `None` if they make none.
    fn take_ship(&mut self, ship: &LoadoutFitting) -> Option<LoadoutFitting> {
        let LoadoutFitting::Owned(fitting, conditions) = ship else {
            return Some(LoadoutFitting::Free);
        };
        let mut spine = fitting.spine().clone();
        self.take(&hull_gear(&spine)).ok()?;
        let parts = spine.breakable_modules().into_iter().enumerate();
        let taken: Vec<Option<ConditionPercent>> = parts
            .map(|(part, module)| self.take_part(module, conditions.get(part)))
            .collect();
        let mut taken_parts = taken.iter();
        let mut has_next = || taken_parts.next().is_some_and(Option::is_some);
        for segments in [&mut spine.fore, &mut spine.aft] {
            segments.retain_mut(|segment| match segment {
                Segment::Frame { left, right } => {
                    for engine in [left, right] {
                        if engine.is_some() && !has_next() {
                            *engine = None;
                        }
                    }
                    true
                }
                Segment::CargoPod => has_next(),
            });
        }
        if spine.stern.engine.is_some() && !has_next() {
            spine.stern.engine = None;
        }
        let has_jets = [has_next(), has_next()] == [true, true];
        let fitting = Fitting::new(spine).ok().filter(|_| has_jets)?;
        let conditions = FittedConditions::new(taken.into_iter().flatten());
        Some(LoadoutFitting::Owned(fitting, conditions))
    }

    /// Takes out a part of this kind and condition, or else a whole one: a slot whose part
    /// broke or was repaired takes the next best that is there. Returns the condition of what it
    /// took.
    fn take_part(
        &mut self,
        module: Module,
        condition: ConditionPercent,
    ) -> Option<ConditionPercent> {
        [condition, ConditionPercent::WHOLE]
            .into_iter()
            .find(|&condition| self.take_up_to(Thing::of_module(module, condition), 1) == 1)
    }

    /// Whether it holds the modules of a ship that can't break. They come out of a match whenever
    /// the ship does.
    fn holds_hull(&self, spine: &Spine) -> bool {
        self.holds(&hull_gear(spine))
    }

    /// Whether the stash holds all of `gear`.
    pub fn holds(&self, gear: &Gear) -> bool {
        self.missing(gear).is_empty()
    }

    pub fn put(&mut self, gear: &Gear) {
        for (thing, count) in gear.entries() {
            self.put_things(thing, count);
        }
    }

    /// Puts `count` of `thing` in.
    fn put_things(&mut self, thing: Thing, count: u32) {
        let held = match thing {
            Thing::Item(kind) => self.items.entry(kind).or_default(),
            Thing::Weapon(kind) => self.weapons.entry(kind).or_default(),
            Thing::Module(module) => self.modules.entry(module).or_default(),
            Thing::DamagedPart(part) => self.damaged_parts.entry(part).or_default(),
            Thing::Crystal(kind) => self.crystals.entry(kind).or_default(),
        };
        *held += count;
    }

    /// Takes all of `gear` out, or nothing if any of it is missing.
    pub fn take(&mut self, gear: &Gear) -> Result<(), NotInStash> {
        let mut rest = self.clone();
        for (thing, count) in gear.entries() {
            if rest.take_up_to(thing, count) < count {
                return Err(NotInStash);
            }
        }
        *self = rest;
        Ok(())
    }

    /// Takes out up to `count` of `thing`; returns how many it did.
    fn take_up_to(&mut self, thing: Thing, count: u32) -> u32 {
        match thing {
            Thing::Item(kind) => take_up_to(&mut self.items, kind, count),
            Thing::Weapon(kind) => take_up_to(&mut self.weapons, kind, count),
            Thing::Module(module) => take_up_to(&mut self.modules, module, count),
            Thing::DamagedPart(part) => take_up_to(&mut self.damaged_parts, part, count),
            Thing::Crystal(kind) => take_up_to(&mut self.crystals, kind, count),
        }
    }

    /// Banks what a ship brought out. Nothing of it is sold: that is the player's choice.
    pub fn bank(&mut self, haul: &Haul) {
        self.put(&haul.extracted);
    }

    /// Buys one `thing` for its [`price`]; returns whether it is for sale and the credits were
    /// enough. Traders sell whole parts only.
    pub fn buy(&mut self, thing: Thing) -> bool {
        match thing {
            Thing::DamagedPart(_) => return false,
            Thing::Item(_) | Thing::Weapon(_) | Thing::Module(_) | Thing::Crystal(_) => {}
        }
        let Some(credits) = self.credits.checked_sub(price(thing)) else {
            return false;
        };
        self.credits = credits;
        self.put_things(thing, 1);
        true
    }

    /// Makes one `part` whole for its [`repair_cost`]; returns whether it was there and the
    /// credits were enough. A loadout with that part takes the whole one ([`Self::fit`]).
    pub fn repair(&mut self, part: DamagedPart) -> bool {
        let Some(credits) = self.credits.checked_sub(repair_cost(part)) else {
            return false;
        };
        if self.take_up_to(Thing::DamagedPart(part), 1) == 0 {
            return false;
        }
        self.credits = credits;
        self.put_things(Thing::Module(part.module), 1);
        true
    }

    /// Sells up to `count` of `thing` for its [`sell_price`] each; returns how many it did.
    /// Players sell through [`Profile::sell`], which spares their loadout.
    fn sell(&mut self, thing: Thing, count: u32) -> u32 {
        let sold = self.take_up_to(thing, count);
        self.credits += sell_price(thing) * u64::from(sold);
        sold
    }
}

/// The modules of `spine` that can't break.
fn hull_gear(spine: &Spine) -> Gear {
    let mut modules = spine.modules();
    modules.retain(|module| !module.can_break());
    Gear {
        modules,
        ..Gear::default()
    }
}

fn take_up_to<K: Ord>(counts: &mut BTreeMap<K, u32>, kind: K, count: u32) -> u32 {
    let Some(held) = counts.get_mut(&kind) else {
        return 0;
    };
    let taken = count.min(*held);
    *held -= taken;
    if *held == 0 {
        counts.remove(&kind);
    }
    taken
}

#[derive(Debug, thiserror::Error)]
pub enum SaveFileError {
    #[error("saved file: {0}")]
    Io(#[from] std::io::Error),
    #[error("saved file: {0}")]
    Parse(#[from] ron::error::SpannedError),
    #[error("saved file: {0}")]
    Write(#[from] ron::Error),
}

impl Profile {
    /// A match starts: takes the picked loadout out of the stash, as far as that holds it, and
    /// returns it.
    pub fn take_loadout(&mut self, hold: &HoldConfig, modules: &ModuleConfig) -> Loadout {
        self.loadout = self.stash.fit(&self.loadout, hold, modules);
        self.stash
            .take(&self.loadout.gear())
            .expect("a fitted loadout is in the stash");
        self.loadout.clone()
    }

    /// The match that took the loadout ([`Self::take_loadout`]) is over: banks what `ship`
    /// brought out. The loadout has its parts in the condition they came out in.
    pub fn settle(&mut self, ship: &ShipResult, hold: &HoldConfig, modules: &ModuleConfig) {
        self.stash.bank(&ship.haul);
        let parts = &ship.haul.extracted_parts;
        if let LoadoutFitting::Owned(fitting, conditions) = &mut self.loadout.fitting
            && fitting
                .spine()
                .breakable_modules()
                .into_iter()
                .eq(parts.iter().map(|part| part.module))
        {
            // Only a whole one takes the place of one that broke.
            let whole = ConditionPercent::WHOLE;
            let left = parts.iter().map(|part| part.condition.unwrap_or(whole));
            *conditions = FittedConditions::new(left);
        }
        self.refit(hold, modules);
    }

    /// Trims the loadout to what the stash still holds. An own ship stays picked while its hull
    /// is there, even if it can't fly without the parts it lacks, so the player sees what to
    /// replace; without the hull it is lost, and the loadout is the free ship.
    pub fn refit(&mut self, hold: &HoldConfig, modules: &ModuleConfig) {
        match &self.loadout.fitting {
            LoadoutFitting::Owned(fitting, _) if self.stash.holds_hull(fitting.spine()) => {
                let mut left = self.stash.clone();
                left.take_up_to(Thing::Weapon(self.loadout.weapon), 1);
                let mut carried = Gear::default();
                for (thing, count) in self.loadout.carried.entries() {
                    carried.add(thing, left.take_up_to(thing, count));
                }
                self.loadout.carried = carried;
            }
            LoadoutFitting::Owned(..) | LoadoutFitting::Free => {
                self.loadout = self.stash.fit(&self.loadout, hold, modules);
            }
        }
    }

    /// How many of `thing` the stash holds beyond what the picked loadout takes: what can be
    /// sold.
    pub fn spare_count(&self, thing: Thing) -> u32 {
        let taken = self.loadout.gear().count_of(thing);
        self.stash.count(thing).saturating_sub(taken)
    }

    /// Sells up to `count` spare ones of `thing` for its [`sell_price`] each; returns how many
    /// there were ([`Self::spare_count`]). What the loadout takes can't be sold: without one of its
    /// modules the player would be back on the free ship.
    pub fn sell(&mut self, thing: Thing, count: u32) -> u32 {
        self.stash.sell(thing, count.min(self.spare_count(thing)))
    }

    /// Loads the profile at `path`; a new one if there is no file yet.
    pub fn load(path: &Path) -> Result<Self, SaveFileError> {
        load_or_default(path)
    }

    /// Writes the profile to `path`, replacing the old file only once the new one is
    /// complete.
    pub fn save(&self, path: &Path) -> Result<(), SaveFileError> {
        save(self, path)
    }
}

/// Loads what [`save`] wrote to `path`; the default if there is no file yet.
pub fn load_or_default<T: Default + DeserializeOwned>(path: &Path) -> Result<T, SaveFileError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(ron::from_str(&text)?),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(T::default()),
        Err(error) => Err(error.into()),
    }
}

/// Writes `value` to `path` as RON, replacing the old file only once the new one is complete.
pub fn save<T: Serialize>(value: &T, path: &Path) -> Result<(), SaveFileError> {
    let text = ron::ser::to_string_pretty(value, ron::ser::PrettyConfig::default())?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let partial = path.with_extension("ron.partial");
    std::fs::write(&partial, text)?;
    std::fs::rename(&partial, path)?;
    Ok(())
}

/// The file of the profile of local player `index` (0 for the first), in [`data_dir`].
pub fn profile_path(index: usize) -> Option<PathBuf> {
    Some(data_dir()?.join(format!("profile-{}.ron", index + 1)))
}

/// The file of the controls the players of this machine changed, in [`data_dir`].
pub fn controls_path() -> Option<PathBuf> {
    Some(data_dir()?.join("controls.ron"))
}

/// The file of an identity, an iroh key the game joins servers with, in [`data_dir`]: `copy`
/// 0 is the player's; the others are for more copies of the game running at once.
pub fn identity_key_path(copy: usize) -> Option<PathBuf> {
    let name = match copy {
        0 => "identity.key".to_string(),
        _ => format!("identity-{}.key", copy + 1),
    };
    Some(data_dir()?.join(name))
}

/// The key file of the `kyper_server` the base station's Host starts, in [`data_dir`], so its
/// invite code stays the same between playtests.
pub fn child_server_key_path() -> Option<PathBuf> {
    Some(data_dir()?.join("child_server.key"))
}

/// The directory of the players' profiles on the `kyper_server` the base station's Host starts, in
/// [`data_dir`].
pub fn child_server_profile_dir() -> Option<PathBuf> {
    Some(data_dir()?.join("child_server_profiles"))
}

/// Where the game keeps what lasts between runs: `KYPER_PROFILE_DIR` if set (so two games on
/// one machine can be different players), else the user's data directory. `None` if there
/// is none.
fn data_dir() -> Option<PathBuf> {
    match std::env::var_os("KYPER_PROFILE_DIR") {
        Some(dir) => Some(PathBuf::from(dir)),
        None => Some(dirs::data_dir()?.join("kyper")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kyper_sim::crystal::Crystals;
    use kyper_sim::fitting::StockFitting;
    use kyper_sim::loadout::ExtractedPart;
    use kyper_sim::match_loop::ShipFate;
    use kyper_sim::ship_stats::ShipStats;

    fn gear(items: &[ItemKind], weapons: &[WeaponKind]) -> Gear {
        Gear {
            items: items.to_vec(),
            weapons: weapons.to_vec(),
            ..Gear::default()
        }
    }

    const COMMON: Thing = Thing::Crystal(CrystalKind::Common);

    /// A stash with nothing but `credits`.
    fn stash_of(credits: u64) -> Stash {
        Stash {
            credits,
            ..Stash::default()
        }
    }

    /// The light stock fitting, of own modules.
    fn owned_light() -> LoadoutFitting {
        LoadoutFitting::whole(StockFitting::Light.fitting())
    }

    #[test]
    fn an_own_fitting_takes_its_modules_out_of_the_stash() {
        let loadout = Loadout {
            fitting: owned_light(),
            ..Loadout::default()
        };
        let modules = loadout.gear().modules;
        assert_eq!(
            modules,
            [
                Module::Bow(Bow::Basic),
                Module::Jets(Jets::Basic),
                Module::Core(Core::Basic),
                Module::Stern,
                Module::Jets(Jets::Basic),
                Module::Engine(Engine::Large)
            ]
        );
        let mut stash = Stash::default();
        assert_eq!(stash.missing(&loadout.gear()), loadout.gear());
        assert_eq!(stash.take(&loadout.gear()), Err(NotInStash));

        stash.put(&loadout.gear());
        assert!(stash.missing(&loadout.gear()).is_empty());
        assert_eq!(stash.take(&loadout.gear()), Ok(()));
        assert_eq!(stash, Stash::default());
        assert!(
            Loadout::default().gear().is_empty(),
            "the free ship and its cannon take nothing"
        );
    }

    #[test]
    fn an_own_fitting_the_stash_lacks_falls_back_to_the_free_one() {
        let config = (HoldConfig::default(), ModuleConfig::default());
        let picked = Loadout {
            fitting: owned_light(),
            ..Loadout::default()
        };
        let mut stash = Stash::default();
        stash.put(&Gear {
            weapons: vec![WeaponKind::Cannon],
            modules: vec![
                Module::Bow(Bow::Basic),
                Module::Jets(Jets::Basic),
                Module::Core(Core::Basic),
                Module::Stern,
                Module::Jets(Jets::Basic),
            ],
            ..Gear::default()
        });
        assert_eq!(
            stash.fit(&picked, &config.0, &config.1).fitting,
            LoadoutFitting::Free
        );
        stash.put(&Gear {
            modules: vec![Module::Engine(Engine::Large)],
            ..Gear::default()
        });
        assert_eq!(stash.fit(&picked, &config.0, &config.1), picked);
    }

    /// All its modules are there, but only the free ship comes with a cannon.
    #[test]
    fn an_own_ship_needs_an_own_weapon() {
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let picked = Loadout {
            fitting: owned_light(),
            ..Loadout::default()
        };
        let mut stash = Stash::default();
        stash.put(&Gear {
            modules: picked.fitting.gear().modules,
            ..Gear::default()
        });
        assert_eq!(
            stash.missing(&picked.gear()),
            gear(&[], &[WeaponKind::Cannon])
        );
        assert_eq!(stash.fit(&picked, &hold, &modules), Loadout::default());

        stash.put(&gear(&[], &[WeaponKind::Cannon]));
        assert_eq!(stash.fit(&picked, &hold, &modules), picked);
        stash.take(&picked.gear()).unwrap();
        assert_eq!(stash, Stash::default(), "the cannon goes along");
    }

    #[test]
    fn the_free_ship_fits_a_stashed_weapon_or_its_cannon() {
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let picked = Loadout {
            weapon: WeaponKind::GrenadeLauncher,
            ..Loadout::default()
        };
        let mut stash = Stash::default();
        assert_eq!(stash.fit(&picked, &hold, &modules), Loadout::default());
        stash.put(&gear(&[], &[WeaponKind::GrenadeLauncher]));
        assert_eq!(stash.fit(&picked, &hold, &modules), picked);
        assert_eq!(
            picked.gear(),
            gear(&[], &[WeaponKind::GrenadeLauncher]),
            "at risk"
        );
    }

    /// Bought, taken as a spare and sold like any other weapon.
    #[test]
    fn a_cannon_beyond_the_free_one_is_gear() {
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let cannon = Thing::Weapon(WeaponKind::Cannon);
        let cheapest = WeaponKind::ALL
            .into_iter()
            .min_by_key(|&kind| price(Thing::Weapon(kind)));
        assert_eq!(cheapest, Some(WeaponKind::Cannon));

        let mut profile = Profile::default();
        profile.loadout.carried.push(cannon);
        assert_eq!(
            profile.stash.fit(&profile.loadout, &hold, &modules),
            Loadout::default(),
            "no free spares"
        );
        assert_eq!(profile.sell(cannon, 1), 0, "nor to sell");

        profile.stash.credits = price(cannon);
        assert!(profile.stash.buy(cannon));
        assert_eq!(profile.stash.credits(), 0);
        assert_eq!(
            profile.stash.fit(&profile.loadout, &hold, &modules),
            profile.loadout
        );
        assert_eq!(profile.loadout.gear(), gear(&[], &[WeaponKind::Cannon]));

        assert_eq!(profile.sell(cannon, 1), 0, "the loadout carries it");
        profile.loadout = Loadout::default();
        assert_eq!(profile.sell(cannon, 1), 1);
        assert_eq!(profile.stash.credits(), sell_price(cannon));
        assert_eq!(
            profile.sell(cannon, 1),
            0,
            "the free ship's is not for sale"
        );
    }

    #[test]
    fn extracted_modules_are_banked() {
        let mut stash = Stash::default();
        stash.bank(&Haul {
            extracted: Gear {
                modules: vec![Module::Frame, Module::Frame],
                ..Gear::default()
            },
            extracted_parts: Vec::new(),
        });
        assert_eq!(stash.module_count(Module::Frame), 2);
    }

    #[test]
    fn taking_is_all_or_nothing() {
        let mut stash = Stash::default();
        stash.put(&gear(&[ItemKind::RepairKit], &[WeaponKind::ChargeCannon]));
        let before = stash.clone();
        let too_much = gear(&[ItemKind::RepairKit, ItemKind::RepairKit], &[]);
        assert_eq!(stash.take(&too_much), Err(NotInStash));
        assert_eq!(stash, before);

        let loadout = gear(&[ItemKind::RepairKit], &[WeaponKind::ChargeCannon]);
        assert!(stash.holds(&loadout));
        assert_eq!(stash.take(&loadout), Ok(()));
        assert_eq!(stash, Stash::default());
    }

    #[test]
    fn a_loadout_fits_to_what_the_stash_holds() {
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let picked = Loadout {
            weapon: WeaponKind::GrenadeLauncher,
            carried: gear(
                &[ItemKind::RepairKit, ItemKind::RepairKit],
                &[WeaponKind::GrenadeLauncher, WeaponKind::ChargeCannon],
            ),
            ..Loadout::default()
        };
        let mut stash = Stash::default();
        stash.put(&gear(
            &[ItemKind::RepairKit],
            &[WeaponKind::GrenadeLauncher, WeaponKind::ChargeCannon],
        ));
        let fitted = stash.fit(&picked, &hold, &modules);
        assert_eq!(fitted.weapon, WeaponKind::GrenadeLauncher);
        assert_eq!(
            fitted.carried,
            gear(&[ItemKind::RepairKit], &[WeaponKind::ChargeCannon]),
            "one launcher, and it is fitted"
        );
        assert!(stash.holds(&fitted.gear()));

        stash.put(&picked.gear());
        assert_eq!(stash.fit(&picked, &hold, &modules), picked, "all there");
    }

    #[test]
    fn a_loadout_fits_to_its_hold() {
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let capacity = ShipStats::new(&Loadout::default().fitting.fitting(), &modules)
            .whole
            .hold_capacity_grams;
        let lasers = (capacity / hold.weapon_grams + 2) as usize;
        let picked = Loadout {
            carried: gear(&[], &vec![WeaponKind::MiningLaser; lasers]),
            ..Loadout::default()
        };
        let mut stash = Stash::default();
        stash.put(&picked.gear());
        let fitted = stash.fit(&picked, &hold, &modules);
        assert_eq!(fitted.carried.weapons.len(), lasers - 2);
        assert!(hold.gear_grams(&fitted.carried) <= capacity);
    }

    #[test]
    fn a_haul_goes_into_the_stash_unsold() {
        let mut stash = Stash::default();
        stash.bank(&Haul {
            extracted: Gear {
                crystals: Crystals::of(CrystalKind::Common, 40),
                ..gear(&[ItemKind::ShieldCharge], &[WeaponKind::GrenadeLauncher])
            },
            extracted_parts: Vec::new(),
        });
        assert_eq!(stash.credits(), 0);
        assert_eq!(stash.crystal_count(CrystalKind::Common), 40);
        assert_eq!(stash.item_count(ItemKind::ShieldCharge), 1);
        assert_eq!(stash.weapon_count(WeaponKind::GrenadeLauncher), 1);
    }

    #[test]
    fn buying_spends_credits() {
        let shield = Thing::Item(ItemKind::ShieldCharge);
        let laser = Thing::Weapon(WeaponKind::MiningLaser);
        let cost = price(shield) + price(laser);
        assert!(!Stash::default().buy(shield));
        let mut stash = stash_of(cost);
        assert!(stash.buy(shield));
        assert!(stash.buy(laser));
        assert_eq!(stash.credits(), 0);
        assert_eq!(stash.item_count(ItemKind::ShieldCharge), 1);
        assert_eq!(stash.weapon_count(WeaponKind::MiningLaser), 1);
    }

    #[test]
    fn a_profile_survives_its_file() {
        let dir = std::env::temp_dir().join(format!("kyper_profile_test_{}", std::process::id()));
        let path = dir.join("profile-1.ron");
        assert_eq!(
            Profile::load(&path).unwrap(),
            Profile::default(),
            "no file yet"
        );

        let mut profile = Profile::default();
        profile.stash.bank(&Haul {
            extracted: Gear {
                crystals: Crystals::of(CrystalKind::Exotic, 12),
                ..gear(&[ItemKind::RepairKit], &[WeaponKind::ChargeCannon])
            },
            extracted_parts: Vec::new(),
        });
        profile.loadout = Loadout {
            fitting: LoadoutFitting::whole(StockFitting::Heavy.fitting()),
            weapon: WeaponKind::ChargeCannon,
            carried: Gear {
                crystals: Crystals::of(CrystalKind::Exotic, 3),
                ..gear(&[ItemKind::RepairKit], &[WeaponKind::Cannon])
            },
        };
        profile.ship_color = ShipColor::Pink;
        profile.save(&path).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), profile);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file from when every loadout had a free cannon, fitted or as spares, and crystals were
    /// sold as they came out.
    #[test]
    fn an_old_profile_keeps_its_stash_and_its_loadout_is_fitted_to_it() {
        // Without conditions, as it was written before damage lasted.
        let light = ron::to_string(&StockFitting::Light.fitting()).unwrap();
        let own_ship = format!("Owned({light})");
        assert_eq!(
            ron::from_str::<LoadoutFitting>(&own_ship).unwrap(),
            owned_light()
        );
        let text = format!(
            "(stash: (credits: 7, items: {{RepairKit: 1}}, weapons: {{ChargeCannon: 1}}, \
             modules: {{Frame: 2}}), \
             loadout: (fitting: {own_ship}, weapon: Cannon, \
             carried: (items: [RepairKit], weapons: [Cannon, Cannon], modules: [])))"
        );
        let profile: Profile = ron::from_str(&text).unwrap();
        assert_eq!(profile.stash.credits(), 7);
        assert_eq!(profile.ship_color, ShipColor::Cyan, "as all ships were");
        assert_eq!(profile.stash.item_count(ItemKind::RepairKit), 1);
        assert_eq!(profile.stash.weapon_count(WeaponKind::ChargeCannon), 1);
        assert_eq!(profile.stash.module_count(Module::Frame), 2);

        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        assert_eq!(
            profile.stash.fit(&profile.loadout, &hold, &modules),
            Loadout {
                carried: gear(&[ItemKind::RepairKit], &[]),
                ..Loadout::default()
            }
        );
    }

    /// Items, weapons, modules and crystals alike.
    #[test]
    fn every_kind_of_thing_is_bought_and_sold() {
        for thing in [
            Thing::Item(ItemKind::RepairKit),
            Thing::Weapon(WeaponKind::ChargeCannon),
            Thing::Module(Module::Engine(Engine::Vectored)),
            COMMON,
            Thing::Crystal(CrystalKind::Exotic),
        ] {
            let mut profile = Profile::default();
            assert!(!profile.stash.buy(thing), "no credits");
            assert_eq!(profile.sell(thing, 1), 0, "none there");
            profile.stash.credits = price(thing);

            assert!(profile.stash.buy(thing));
            assert_eq!(profile.stash.credits(), 0);
            assert_eq!(profile.spare_count(thing), 1);
            assert_eq!(profile.stash.worth(), sell_price(thing));
            assert_eq!(profile.loadout, Loadout::default(), "only into the stash");

            assert_eq!(profile.sell(thing, 1), 1);
            assert_eq!(profile.stash.credits(), price(thing) / 2);
            assert_eq!(profile.spare_count(thing), 0);
            assert_eq!(profile.stash.worth(), 0);
            assert_eq!(profile.sell(thing, 1), 0, "none left");
        }
    }

    /// What they banked for while they were sold as they came out.
    #[test]
    fn crystals_sell_for_their_credits() {
        for (kind, credits) in [
            (CrystalKind::Common, 1),
            (CrystalKind::Rare, 4),
            (CrystalKind::Exotic, 12),
        ] {
            assert_eq!(sell_price(Thing::Crystal(kind)), credits);
            assert_eq!(u64::from(kind.credits()), credits);
        }
    }

    #[test]
    fn a_stack_sells_at_once_but_for_what_the_loadout_takes() {
        let mut profile = Profile::default();
        profile.stash.put_things(COMMON, 150);
        profile.loadout.carried.add(COMMON, 30);
        assert_eq!(profile.sell(COMMON, 20), 20);
        assert_eq!(profile.stash.credits(), 20);
        assert_eq!(profile.sell(COMMON, u32::MAX), 100);
        assert_eq!(profile.stash.credits(), 120);
        assert_eq!(profile.stash.count(COMMON), 30);
    }

    /// Taken in, they leave the stash like anything else; as many as it and the hold have.
    #[test]
    fn crystals_are_taken_in_by_the_stack() {
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let mut profile = Profile::default();
        profile.stash.put_things(COMMON, 100);
        profile.loadout.carried.add(COMMON, 120);
        let mut fitted = profile.stash.fit(&profile.loadout, &hold, &modules);
        assert_eq!(fitted.carried.count_of(COMMON), 100);
        let mut missing = Gear::default();
        missing.add(COMMON, 20);
        assert_eq!(profile.stash.missing(&profile.loadout.gear()), missing);
        assert_eq!(profile.stash.take(&profile.loadout.gear()), Err(NotInStash));
        assert_eq!(profile.stash.take(&fitted.gear()), Ok(()));
        assert_eq!(profile.stash, Stash::default());

        profile.stash.put_things(COMMON, 1000);
        fitted.carried.add(COMMON, 900);
        let fitted = profile.stash.fit(&fitted, &hold, &modules);
        let capacity = ShipStats::new(&fitted.fitting.fitting(), &modules)
            .whole
            .hold_capacity_grams;
        assert_eq!(
            fitted.carried.count_of(COMMON),
            capacity / hold.crystal_grams
        );
    }

    #[test]
    fn what_the_loadout_takes_is_not_for_sale() {
        let loadout = Loadout {
            fitting: owned_light(),
            weapon: WeaponKind::ChargeCannon,
            carried: gear(&[ItemKind::RepairKit], &[]),
        };
        let mut profile = Profile {
            loadout: loadout.clone(),
            ..Profile::default()
        };
        profile.stash.put(&loadout.gear());
        let before = profile.clone();
        for (thing, count) in loadout.gear().entries() {
            assert_eq!(profile.spare_count(thing), 0);
            assert_eq!(profile.sell(thing, count), 0, "{thing:?}");
        }
        assert_eq!(profile, before);

        let jets = Thing::Module(Module::Jets(Jets::Basic));
        profile.stash.put_things(jets, 1);
        assert_eq!(profile.spare_count(jets), 1, "both fitted pairs stay");
        assert_eq!(profile.sell(jets, 3), 1);
        assert_eq!(profile.loadout, loadout);
        assert!(profile.stash.holds(&loadout.gear()));
    }

    #[test]
    fn the_worth_of_the_stash_leaves_out_credits_and_ignores_the_loadout() {
        let loadout = Loadout {
            fitting: owned_light(),
            ..Loadout::default()
        };
        let mut profile = Profile::default();
        profile.stash.credits = 500;
        assert_eq!(profile.stash.worth(), 0);

        profile.stash.put(&loadout.gear());
        profile.stash.put(&gear(&[ItemKind::RepairKit; 2], &[]));
        let gear_sells = loadout.gear();
        let sold_for: u64 = gear_sells
            .entries()
            .map(|(thing, _)| sell_price(thing))
            .sum();
        let worth = sold_for + 2 * sell_price(Thing::Item(ItemKind::RepairKit));
        assert_eq!(profile.stash.worth(), worth);
        profile.loadout = loadout;
        assert_eq!(profile.stash.worth(), worth, "fitted or not");
    }

    /// So many of each thing.
    fn counted(things: &[(Thing, u32)]) -> Gear {
        let mut gear = Gear::default();
        for &(thing, count) in things {
            gear.add(thing, count);
        }
        gear
    }

    /// A match in which `loadout` was taken in and `extracted` brought out.
    fn ship_result(loadout: &Loadout, extracted: Gear) -> ShipResult {
        ShipResult {
            name: "P1".into(),
            taken_in: loadout.gear(),
            haul: Haul {
                extracted,
                ..Haul::default()
            },
            fate: ShipFate::Extracted,
            kills: 0,
            drilled: Crystals::NONE,
        }
    }

    const ROCKET: Thing = Thing::Item(ItemKind::Rocket);
    const CHARGE_CANNON: Thing = Thing::Weapon(WeaponKind::ChargeCannon);
    const FRAME: Thing = Thing::Module(Module::Frame);

    /// Per kind of thing: more came out, the rest is found; less came out, the rest is an
    /// expense.
    #[test]
    fn the_balance_compares_each_kind_of_thing() {
        let loadout = Loadout {
            carried: counted(&[(COMMON, 30), (ROCKET, 2), (CHARGE_CANNON, 1)]),
            ..Loadout::default()
        };
        // Both rockets fired and one found.
        let extracted = counted(&[(COMMON, 50), (ROCKET, 1), (CHARGE_CANNON, 2), (FRAME, 1)]);
        let balance = MatchBalance::of(&ship_result(&loadout, extracted));
        assert_eq!(
            balance,
            MatchBalance {
                found: counted(&[(COMMON, 20), (CHARGE_CANNON, 1), (FRAME, 1)]),
                kept: counted(&[(COMMON, 30), (ROCKET, 1), (CHARGE_CANNON, 1)]),
                expenses: counted(&[(ROCKET, 1)]),
                changed_parts: Vec::new(),
            }
        );
        let found = 20 * sell_price(COMMON) + sell_price(CHARGE_CANNON) + sell_price(FRAME);
        assert_eq!(
            balance.value_gained(),
            (found - sell_price(ROCKET)) as i64,
            "at what it sells for"
        );
    }

    #[test]
    fn everything_not_brought_back_is_an_expense() {
        let loadout = Loadout {
            fitting: owned_light(),
            weapon: WeaponKind::ChargeCannon,
            carried: counted(&[(COMMON, 30), (ROCKET, 2)]),
        };
        let lost = MatchBalance::of(&ship_result(&loadout, Gear::default()));
        assert_eq!(lost.expenses, loadout.gear());
        assert_eq!(lost.value_gained(), -(gear_worth(&loadout.gear()) as i64));

        // Banked in a canister before the ship was lost.
        let rare = Thing::Crystal(CrystalKind::Rare);
        let banked = MatchBalance::of(&ship_result(&loadout, counted(&[(rare, 5)])));
        assert_eq!(banked.expenses, loadout.gear());
        assert_eq!(banked.found, counted(&[(rare, 5)]));
        assert_eq!(
            banked.value_gained() - lost.value_gained(),
            5 * sell_price(rare) as i64
        );
    }

    #[test]
    fn the_free_ship_and_its_cannon_are_no_expense() {
        let lost = MatchBalance::of(&ship_result(&Loadout::default(), Gear::default()));
        assert_eq!(lost, MatchBalance::default());
        assert_eq!(lost.value_gained(), 0);
    }

    /// From before the loadout leaves the stash to after the haul is in it.
    #[test]
    fn the_value_gained_is_what_the_match_changed_the_stash_worth_by() {
        let own_ship = Loadout {
            fitting: owned_light(),
            weapon: WeaponKind::Cannon,
            carried: counted(&[(COMMON, 7), (ROCKET, 2), (Thing::Item(ItemKind::Flare), 1)]),
        };
        let mut more = own_ship.gear();
        more.append(counted(&[(FRAME, 1), (COMMON, 41)]));
        for (loadout, extracted) in [
            (Loadout::default(), Gear::default()),
            (Loadout::default(), counted(&[(CHARGE_CANNON, 1)])),
            (own_ship.clone(), Gear::default()),
            (own_ship.clone(), counted(&[(ROCKET, 3), (COMMON, 2)])),
            (own_ship.clone(), own_ship.gear()),
            (own_ship, more),
        ] {
            let mut stash = stash_of(100);
            stash.put(&loadout.gear());
            stash.put(&counted(&[(ROCKET, 4), (FRAME, 1)]));
            let worth_before = stash.worth() as i64;

            let ship = ship_result(&loadout, extracted);
            stash.take(&loadout.gear()).unwrap();
            stash.bank(&ship.haul);
            assert_eq!(
                stash.worth() as i64 - worth_before,
                MatchBalance::of(&ship).value_gained(),
                "{ship:?}"
            );
            assert_eq!(stash.credits(), 100);
        }
    }

    const ENGINE: Module = Module::Engine(Engine::Large);
    const JETS: Module = Module::Jets(Jets::Basic);

    fn damaged(module: Module, percent: u8) -> DamagedPart {
        DamagedPart {
            module,
            condition: ConditionPercent::new(percent),
        }
    }

    /// The light ship: its engine, then its bow's jets and its stern's, in these conditions (%).
    fn worn_light(percents: [u8; 3]) -> LoadoutFitting {
        let conditions = FittedConditions::new(percents.map(ConditionPercent::new));
        LoadoutFitting::Owned(StockFitting::Light.fitting(), conditions)
    }

    /// The light ship with a cannon, and a profile that has just that.
    fn light_profile(percents: [u8; 3]) -> Profile {
        let loadout = Loadout {
            fitting: worn_light(percents),
            ..Loadout::default()
        };
        let mut profile = Profile::default();
        profile.stash.put(&loadout.gear());
        profile.loadout = loadout;
        profile
    }

    /// The match the light ship came out of with its parts in these conditions, `None` if they
    /// broke.
    fn extracted_light(taken_in: &Loadout, percents: [Option<u8>; 3]) -> ShipResult {
        let modules = [ENGINE, JETS, JETS];
        let mut extracted = Gear {
            modules: hull_gear(StockFitting::Light.fitting().spine()).modules,
            weapons: vec![taken_in.weapon],
            ..Gear::default()
        };
        let mut extracted_parts = Vec::new();
        for (module, percent) in modules.into_iter().zip(percents) {
            let condition = percent.map(ConditionPercent::new);
            if let Some(condition) = condition {
                extracted.push(Thing::of_module(module, condition));
            }
            extracted_parts.push(ExtractedPart { module, condition });
        }
        let mut ship = ship_result(taken_in, extracted);
        ship.haul.extracted_parts = extracted_parts;
        ship
    }

    /// Takes the loadout of `profile` into a match that ends like this.
    fn play(profile: &mut Profile, percents: [Option<u8>; 3]) -> ShipResult {
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let taken = profile.take_loadout(&hold, &modules);
        let ship = extracted_light(&taken, percents);
        profile.settle(&ship, &hold, &modules);
        ship
    }

    #[test]
    fn damage_lasts_from_match_to_match_and_in_the_file() {
        let mut profile = light_profile([100; 3]);
        play(&mut profile, [Some(60), Some(100), Some(25)]);
        let engine = Thing::DamagedPart(damaged(ENGINE, 60));
        assert_eq!(profile.stash.count(engine), 1);
        assert_eq!(profile.stash.module_count(ENGINE), 0);
        assert_eq!(profile.stash.module_count(JETS), 1);
        assert_eq!(profile.loadout.fitting, worn_light([60, 100, 25]));

        let text = ron::to_string(&profile).unwrap();
        assert_eq!(ron::from_str::<Profile>(&text).unwrap(), profile);

        // Taken in as it is, and damaged further.
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let fitted = profile.stash.fit(&profile.loadout, &hold, &modules);
        assert_eq!(fitted, profile.loadout);
        play(&mut profile, [Some(30), Some(90), Some(25)]);
        assert_eq!(profile.loadout.fitting, worn_light([30, 90, 25]));
        assert_eq!(profile.stash.count(engine), 0);
    }

    #[test]
    fn a_broken_part_is_gone_but_the_ship_stays_picked() {
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let mut profile = light_profile([100; 3]);
        play(&mut profile, [None, Some(100), Some(50)]);
        assert_eq!(profile.stash.module_count(ENGINE), 0);
        assert_eq!(
            profile.loadout.fitting,
            worn_light([100, 100, 50]),
            "still the own ship, whose engine the stash lacks"
        );
        assert_eq!(
            profile.stash.missing(&profile.loadout.gear()).modules,
            [ENGINE]
        );
        let fitted = profile.stash.fit(&profile.loadout, &hold, &modules);
        assert_eq!(fitted.fitting, LoadoutFitting::Free, "it can't fly");

        // A whole one takes its place.
        profile.stash.credits = price(Thing::Module(ENGINE));
        assert!(profile.stash.buy(Thing::Module(ENGINE)));
        let fitted = profile.stash.fit(&profile.loadout, &hold, &modules);
        assert_eq!(fitted, profile.loadout);
    }

    /// Not even its hull came back.
    #[test]
    fn a_lost_ship_makes_way_for_the_free_one() {
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let mut profile = light_profile([60, 100, 100]);
        profile.stash.put_things(Thing::Module(ENGINE), 1);
        let taken = profile.take_loadout(&hold, &modules);
        profile.settle(&ship_result(&taken, Gear::default()), &hold, &modules);
        assert_eq!(profile.loadout, Loadout::default());
        assert_eq!(profile.stash.module_count(ENGINE), 1, "the spare one");
    }

    /// Of a longer ship: it flies on without a pod and a flank engine.
    #[test]
    fn a_ship_flies_without_the_parts_it_can_do_without() {
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let small = Module::Engine(Engine::Small);
        // Small engines left and right, two pods, the stern's engine, two pairs of jets.
        let percents = [70, 80, 40, 50, 90].map(ConditionPercent::new);
        let picked = Loadout {
            fitting: LoadoutFitting::Owned(
                StockFitting::Heavy.fitting(),
                FittedConditions::new(percents),
            ),
            ..Loadout::default()
        };
        let mut stash = Stash::default();
        stash.put(&picked.gear());
        assert_eq!(stash.fit(&picked, &hold, &modules), picked);

        for part in [damaged(small, 70), damaged(Module::CargoPod, 40)] {
            assert_eq!(stash.take_up_to(Thing::DamagedPart(part), 1), 1);
        }
        let fitted = stash.fit(&picked, &hold, &modules);
        let mut spine = StockFitting::Heavy.fitting().spine().clone();
        spine.fore = vec![Segment::Frame {
            left: None,
            right: Some(Engine::Small),
        }];
        spine.aft.remove(0);
        let left = [80, 50, 90].map(ConditionPercent::new);
        assert_eq!(
            fitted.fitting,
            LoadoutFitting::Owned(Fitting::new(spine).unwrap(), FittedConditions::new(left))
        );
        assert_eq!(stash.take(&fitted.gear()), Ok(()));
        assert_eq!(stash, Stash::default());
    }

    #[test]
    fn a_repair_makes_one_part_whole_for_its_cost() {
        let part = damaged(ENGINE, 40);
        let mut profile = light_profile([40, 100, 100]);
        assert!(!profile.stash.repair(part), "no credits");
        profile.stash.credits = repair_cost(part) + 7;
        assert!(!profile.stash.repair(damaged(ENGINE, 41)), "not there");
        let everything = profile.stash.credits() + profile.stash.worth();
        assert!(profile.stash.repair(part));
        assert_eq!(profile.stash.credits(), 7);
        assert_eq!(profile.stash.module_count(ENGINE), 1);
        assert_eq!(profile.stash.count(Thing::DamagedPart(part)), 0);
        assert_eq!(profile.stash.credits() + profile.stash.worth(), everything);
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let fitted = profile.stash.fit(&profile.loadout, &hold, &modules);
        assert_eq!(fitted.fitting, owned_light(), "the ship has it");
    }

    #[test]
    fn repairs_are_worth_it_but_no_way_to_earn() {
        for module in Module::ALL.into_iter().filter(|module| module.can_break()) {
            let whole = Thing::Module(module);
            for percent in 1..100 {
                let part = damaged(module, percent);
                let (cost, sells) = (repair_cost(part), sell_price(Thing::DamagedPart(part)));
                assert!(cost > 0 && cost <= price(whole), "{part:?}");
                assert!(sells < sell_price(whole), "{part:?}");
                assert!(price(whole) - sells >= cost, "selling and buying: {part:?}");
                assert!(
                    sell_price(whole) - sells <= cost,
                    "repairing to sell: {part:?}"
                );
                assert!(!stash_of(100_000).buy(Thing::DamagedPart(part)));
            }
        }
    }

    /// Damage, a broken part and a mended one, each at what it does to the stash's worth.
    #[test]
    fn damage_is_an_expense() {
        let mut profile = light_profile([100, 100, 40]);
        let worth_before = profile.stash.worth() as i64;
        let ship = play(&mut profile, [Some(60), None, Some(70)]);
        let balance = MatchBalance::of(&ship);
        let changed = |module, before, after| ChangedPart {
            module,
            before: ConditionPercent::new(before),
            after: ConditionPercent::new(after),
        };
        // Which pair of jets broke doesn't matter.
        assert_eq!(
            balance.changed_parts,
            [changed(JETS, 100, 70), changed(ENGINE, 100, 60)]
        );
        assert_eq!(balance.expenses.damaged_parts, [damaged(JETS, 40)]);
        assert!(balance.found.is_empty());
        assert_eq!(balance.kept.modules.len(), 3, "the hull");
        assert_eq!(
            balance.value_gained(),
            profile.stash.worth() as i64 - worth_before
        );
        assert_eq!(balance.value_gained(), -(balance.spent() as i64));

        let worth_before = profile.stash.worth() as i64;
        profile.stash.put_things(Thing::Module(JETS), 1);
        let jets_worth = sell_price(Thing::Module(JETS)) as i64;
        let ship = play(&mut profile, [Some(100), Some(100), Some(70)]);
        let balance = MatchBalance::of(&ship);
        assert_eq!(balance.changed_parts, [changed(ENGINE, 60, 100)]);
        assert_eq!(balance.spent(), 0);
        let repaired = repair_cost(damaged(ENGINE, 60));
        assert_eq!(balance.earned(), repaired);
        assert_eq!(
            profile.stash.worth() as i64 - worth_before - jets_worth,
            balance.value_gained()
        );
    }
}
