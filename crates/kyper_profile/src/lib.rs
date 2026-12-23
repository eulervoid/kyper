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
use kyper_sim::fitting::{Bow, Core, Engine, Jets, Module};
use kyper_sim::hold::{HoldConfig, Thing};
use kyper_sim::item::ItemKind;
use kyper_sim::loadout::{Gear, Haul, Loadout, LoadoutFitting};
use kyper_sim::match_loop::ShipResult;
use kyper_sim::ship_stats::{ModuleConfig, ShipStats};
use kyper_sim::weapon::WeaponKind;
use serde::{Deserialize, Serialize};

/// What a thing costs at the base station.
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
        // So that they sell for their credits.
        Thing::Crystal(kind) => 2 * u64::from(kind.credits()),
    }
}

/// What the trader pays for a thing: half its [`price`].
pub fn sell_price(thing: Thing) -> u64 {
    price(thing) / 2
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
    /// with the ship.
    pub expenses: Gear,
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
        balance
    }

    /// How much more what was found would sell for than what was spent; negative after a loss.
    /// Exactly how much the match changed the stash's worth ([`Stash::worth`]).
    pub fn value_gained(&self) -> i64 {
        gear_worth(&self.found) as i64 - gear_worth(&self.expenses) as i64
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
}

/// What a player keeps between raids: credits, items, weapons, modules and crystals. The free ship and
/// the cannon it comes with are always there and never stashed.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stash {
    credits: u64,
    items: BTreeMap<ItemKind, u32>,
    weapons: BTreeMap<WeaponKind, u32>,
    #[serde(default)]
    modules: BTreeMap<Module, u32>,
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

    /// How many of `thing` it holds.
    pub fn count(&self, thing: Thing) -> u32 {
        match thing {
            Thing::Item(kind) => self.item_count(kind),
            Thing::Weapon(kind) => self.weapon_count(kind),
            Thing::Module(module) => self.module_count(module),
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
    /// picked. Without the modules or the weapon of an own ship it is the free ship, with
    /// the picked weapon if the stash holds that, or else with its free cannon.
    pub fn fit(&self, loadout: &Loadout, hold: &HoldConfig, modules: &ModuleConfig) -> Loadout {
        let mut left = self.clone();
        let unloaded = |fitting: LoadoutFitting| Loadout {
            fitting,
            weapon: loadout.weapon,
            carried: Gear::default(),
        };
        let mut fitted = [loadout.fitting.clone(), LoadoutFitting::Free]
            .map(unloaded)
            .into_iter()
            .find(|ship| left.take(&ship.gear()).is_ok())
            .unwrap_or_default();
        let mut free_grams = ShipStats::new(&fitted.fitting.fitting(), modules)
            .whole
            .hold_capacity_grams;
        for (thing, count) in loadout.carried.entries() {
            let grams = hold.grams(thing);
            let room = free_grams / grams.max(1);
            let taken = left.take_up_to(thing, count.min(room));
            free_grams -= grams * taken;
            fitted.carried.add(thing, taken);
        }
        fitted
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
            Thing::Crystal(kind) => take_up_to(&mut self.crystals, kind, count),
        }
    }

    /// Banks what a ship brought out. Nothing of it is sold: that is the player's choice.
    pub fn bank(&mut self, haul: &Haul) {
        self.put(&haul.extracted);
    }

    /// Buys one `thing` for its [`price`]; returns whether the credits were enough.
    pub fn buy(&mut self, thing: Thing) -> bool {
        let Some(credits) = self.credits.checked_sub(price(thing)) else {
            return false;
        };
        self.credits = credits;
        self.put_things(thing, 1);
        true
    }

    /// Sells up to `count` of `thing` for its [`sell_price`] each; returns how many it did.
    /// Players sell through [`Profile::sell`], which spares their loadout.
    fn sell(&mut self, thing: Thing, count: u32) -> u32 {
        let sold = self.take_up_to(thing, count);
        self.credits += sell_price(thing) * u64::from(sold);
        sold
    }

    /// Buys all of `modules` for their [`module_price`]s, or none if the credits aren't
    /// enough; returns whether it bought them.
    pub fn buy_modules(&mut self, modules: &[Module]) -> bool {
        let cost = modules.iter().map(|&module| module_price(module)).sum();
        let Some(credits) = self.credits.checked_sub(cost) else {
            return false;
        };
        self.credits = credits;
        for &module in modules {
            *self.modules.entry(module).or_default() += 1;
        }
        true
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
pub enum ProfileError {
    #[error("profile file: {0}")]
    Io(#[from] std::io::Error),
    #[error("profile file: {0}")]
    Parse(#[from] ron::error::SpannedError),
    #[error("profile file: {0}")]
    Write(#[from] ron::Error),
}

impl Profile {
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
    pub fn load(path: &Path) -> Result<Self, ProfileError> {
        match std::fs::read_to_string(path) {
            Ok(text) => Ok(ron::from_str(&text)?),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(error) => Err(error.into()),
        }
    }

    /// Writes the profile to `path`, replacing the old file only once the new one is
    /// complete.
    pub fn save(&self, path: &Path) -> Result<(), ProfileError> {
        let text = ron::ser::to_string_pretty(self, ron::ser::PrettyConfig::default())?;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let partial = path.with_extension("ron.partial");
        std::fs::write(&partial, text)?;
        std::fs::rename(&partial, path)?;
        Ok(())
    }
}

/// The file of the profile of local player `index` (0 for the first), in [`data_dir`].
pub fn profile_path(index: usize) -> Option<PathBuf> {
    Some(data_dir()?.join(format!("profile-{}.ron", index + 1)))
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
    use kyper_sim::match_loop::ShipFate;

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
        LoadoutFitting::Owned(StockFitting::Light.fitting())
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
            modules: picked.fitting.modules(),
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
    fn buying_modules_is_all_or_nothing() {
        let wanted = [Module::Frame, Module::Engine(Engine::Small)];
        let cost: u64 = wanted.iter().map(|&module| module_price(module)).sum();
        let mut stash = stash_of(cost - 1);
        let before = stash.clone();
        assert!(!stash.buy_modules(&wanted));
        assert_eq!(stash, before);

        stash.credits += 1;
        assert!(stash.buy_modules(&wanted));
        assert_eq!(stash.credits(), 0);
        assert!(wanted.iter().all(|&module| stash.module_count(module) == 1));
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
            fitting: LoadoutFitting::Owned(StockFitting::Heavy.fitting()),
            weapon: WeaponKind::ChargeCannon,
            carried: Gear {
                crystals: Crystals::of(CrystalKind::Exotic, 3),
                ..gear(&[ItemKind::RepairKit], &[WeaponKind::Cannon])
            },
        };
        profile.save(&path).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), profile);
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A file from when every loadout had a free cannon, fitted or as spares, and crystals were
    /// sold as they came out.
    #[test]
    fn an_old_profile_keeps_its_stash_and_its_loadout_is_fitted_to_it() {
        let own_ship = ron::to_string(&owned_light()).unwrap();
        let text = format!(
            "(stash: (credits: 7, items: {{RepairKit: 1}}, weapons: {{ChargeCannon: 1}}, \
             modules: {{Frame: 2}}), \
             loadout: (fitting: {own_ship}, weapon: Cannon, \
             carried: (items: [RepairKit], weapons: [Cannon, Cannon], modules: [])))"
        );
        let profile: Profile = ron::from_str(&text).unwrap();
        assert_eq!(profile.stash.credits(), 7);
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
}
