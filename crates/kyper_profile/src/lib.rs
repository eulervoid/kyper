//! What a player keeps between matches (`docs/PLAN.md` §11.2): their [`Profile`], with the
//! [`Stash`] they build loadouts from at the base station and bank their hauls into.
//!
//! Plain data, no sim: the match only sees the [`Loadout`] a ship takes in and returns the
//! [`Haul`] it brought out. Profiles live in local files for now ([`Profile::load`],
//! [`Profile::save`]); later the server owns them, so they can't be edited.
//!
//! A match settles a profile in two steps: the loadout leaves the stash when the match
//! starts ([`Stash::take`]), and the haul comes in when it ends ([`Stash::bank`]). A match
//! left early, without results, gives the loadout back ([`Stash::put`]).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use kyper_sim::fitting::{Bow, Core, Engine, Jets, Module};
use kyper_sim::hold::{HoldConfig, Thing};
use kyper_sim::item::ItemKind;
use kyper_sim::loadout::{Gear, Haul, Loadout, LoadoutFitting};
use kyper_sim::ship_stats::{ModuleConfig, ShipStats};
use kyper_sim::weapon::WeaponKind;
use serde::{Deserialize, Serialize};

/// What a thing costs at the base station; `None` for [`Loadout::FREE_WEAPON`], which
/// costs nothing and is never stashed, so there is nothing to buy.
pub fn price(thing: Thing) -> Option<u64> {
    match thing {
        Thing::Item(ItemKind::ShieldCharge) => Some(50),
        Thing::Item(ItemKind::RepairKit) => Some(75),
        Thing::Item(ItemKind::BasicProbe) => Some(25),
        Thing::Item(ItemKind::DroneProbe) => Some(110),
        Thing::Item(ItemKind::Rocket) => Some(75),
        Thing::Item(ItemKind::Mine) => Some(60),
        Thing::Item(ItemKind::EmpRocket) => Some(90),
        Thing::Item(ItemKind::EmpMine) => Some(75),
        Thing::Item(ItemKind::Flare) => Some(35),
        Thing::Item(ItemKind::Smoke) => Some(50),
        Thing::Item(ItemKind::Decoy) => Some(60),
        Thing::Item(ItemKind::MiningRig) => Some(300),
        Thing::Weapon(WeaponKind::MiningLaser) => Some(150),
        Thing::Weapon(WeaponKind::Cannon) => None,
        Thing::Weapon(WeaponKind::GrenadeLauncher) => Some(225),
        Thing::Weapon(WeaponKind::ChargeCannon) => Some(300),
        Thing::Module(module) => Some(module_price(module)),
    }
}

/// What the trader pays for a thing: half its [`price`]. `None` for what isn't for sale
/// (the free weapon).
pub fn sell_price(thing: Thing) -> Option<u64> {
    price(thing).map(|price| price / 2)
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

/// What a player keeps between raids: credits, items, weapons and modules. The free
/// loadout's parts (the free fitting and [`Loadout::FREE_WEAPON`]) are there for the taking
/// and never stashed.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stash {
    credits: u64,
    items: BTreeMap<ItemKind, u32>,
    weapons: BTreeMap<WeaponKind, u32>,
    #[serde(default)]
    modules: BTreeMap<Module, u32>,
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

    /// The modules of `modules` the stash lacks, one entry each.
    pub fn missing_modules(&self, modules: &[Module]) -> Vec<Module> {
        let mut rest = self.modules.clone();
        modules
            .iter()
            .copied()
            .filter(|&module| take_one(&mut rest, module).is_err())
            .collect()
    }

    /// Whether a loadout can take `kind`: the free one always, others while stashed.
    pub fn has_weapon(&self, kind: WeaponKind) -> bool {
        kind == Loadout::FREE_WEAPON || self.weapon_count(kind) > 0
    }

    /// The part of `loadout` the stash holds and its fitting's hold takes: what is left of a
    /// picked loadout after the stash lost some of it, or after a smaller fitting was
    /// picked. A weapon the stash no longer holds is swapped for the free one, and a
    /// fitting whose modules it no longer holds for the free fitting.
    pub fn fit(&self, loadout: &Loadout, hold: &HoldConfig, modules: &ModuleConfig) -> Loadout {
        let mut left = self.clone();
        let is_free = |thing| thing == Thing::Weapon(Loadout::FREE_WEAPON);
        let mut take = |thing| is_free(thing) || left.take_thing(thing).is_ok();
        let weapon = if take(Thing::Weapon(loadout.weapon)) {
            loadout.weapon
        } else {
            Loadout::FREE_WEAPON
        };
        let fitting = if self.missing_modules(&loadout.fitting.modules()).is_empty() {
            loadout.fitting.clone()
        } else {
            LoadoutFitting::Free
        };
        let mut free_grams = ShipStats::new(&fitting.fitting(), modules).hold_capacity_grams;
        let mut carried = Gear::default();
        for thing in loadout.carried.things() {
            let grams = hold.grams(thing);
            if grams <= free_grams && take(thing) {
                free_grams -= grams;
                carried.push(thing);
            }
        }
        Loadout {
            fitting,
            weapon,
            carried,
        }
    }

    /// Whether the stash holds all of `gear`.
    pub fn holds(&self, gear: &Gear) -> bool {
        let mut rest = self.clone();
        rest.take(gear).is_ok()
    }

    pub fn put(&mut self, gear: &Gear) {
        for thing in gear.things() {
            self.put_thing(thing);
        }
    }

    /// Puts one `thing` in; the free weapon is never stashed.
    fn put_thing(&mut self, thing: Thing) {
        match thing {
            Thing::Item(kind) => *self.items.entry(kind).or_default() += 1,
            Thing::Weapon(Loadout::FREE_WEAPON) => {}
            Thing::Weapon(kind) => *self.weapons.entry(kind).or_default() += 1,
            Thing::Module(module) => *self.modules.entry(module).or_default() += 1,
        }
    }

    /// Takes all of `gear` out (the free weapon costs nothing), or nothing if any of it is
    /// missing.
    pub fn take(&mut self, gear: &Gear) -> Result<(), NotInStash> {
        let mut rest = self.clone();
        for thing in gear.things() {
            if thing != Thing::Weapon(Loadout::FREE_WEAPON) {
                rest.take_thing(thing)?;
            }
        }
        *self = rest;
        Ok(())
    }

    fn take_thing(&mut self, thing: Thing) -> Result<(), NotInStash> {
        match thing {
            Thing::Item(kind) => take_one(&mut self.items, kind),
            Thing::Weapon(kind) => take_one(&mut self.weapons, kind),
            Thing::Module(module) => take_one(&mut self.modules, module),
        }
    }

    /// Banks what a ship brought out: its crystals become credits, its gear goes in.
    pub fn bank(&mut self, haul: &Haul) {
        self.credits += haul.crystals.credits() as u64;
        self.put(&haul.extracted);
    }

    /// Buys one `thing` for its [`price`]; returns whether it is for sale and the credits
    /// were enough.
    pub fn buy(&mut self, thing: Thing) -> bool {
        let Some(credits) = price(thing).and_then(|price| self.credits.checked_sub(price)) else {
            return false;
        };
        self.credits = credits;
        self.put_thing(thing);
        true
    }

    /// Sells one `thing` for its [`sell_price`]; returns whether the stash held one and it
    /// sells.
    pub fn sell(&mut self, thing: Thing) -> bool {
        let Some(credits) = sell_price(thing) else {
            return false;
        };
        if self.take_thing(thing).is_err() {
            return false;
        }
        self.credits += credits;
        true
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

fn take_one<K: Ord>(counts: &mut BTreeMap<K, u32>, kind: K) -> Result<(), NotInStash> {
    let count = counts.get_mut(&kind).filter(|count| **count > 0);
    let count = count.ok_or(NotInStash)?;
    *count -= 1;
    if *count == 0 {
        counts.remove(&kind);
    }
    Ok(())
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
    /// Sells one `thing` out of the stash ([`Stash::sell`]); the loadout lets go of what
    /// the stash no longer holds.
    pub fn sell(&mut self, thing: Thing, hold: &HoldConfig, modules: &ModuleConfig) -> bool {
        let sold = self.stash.sell(thing);
        if sold {
            self.loadout = self.stash.fit(&self.loadout, hold, modules);
        }
        sold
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
    use kyper_sim::crystal::{CrystalKind, Crystals};
    use kyper_sim::fitting::StockFitting;

    fn gear(items: &[ItemKind], weapons: &[WeaponKind]) -> Gear {
        Gear {
            items: items.to_vec(),
            weapons: weapons.to_vec(),
            modules: Vec::new(),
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
        assert_eq!(stash.missing_modules(&modules), modules);
        assert_eq!(stash.take(&loadout.gear()), Err(NotInStash));

        stash.put(&loadout.gear());
        assert!(stash.missing_modules(&modules).is_empty());
        assert_eq!(stash.take(&loadout.gear()), Ok(()));
        assert_eq!(stash, Stash::default());
        assert!(
            Loadout::default().gear().is_empty(),
            "the free fitting takes nothing"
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

    #[test]
    fn modules_are_banked_when_extracted_and_not_when_lost() {
        let mut stash = Stash::default();
        stash.bank(&Haul {
            crystals: Crystals::of(CrystalKind::Common, 0),
            extracted: Gear {
                modules: vec![Module::Frame, Module::Frame],
                ..Gear::default()
            },
            lost: Gear {
                modules: vec![Module::CargoPod],
                ..Gear::default()
            },
        });
        assert_eq!(stash.module_count(Module::Frame), 2);
        assert_eq!(stash.module_count(Module::CargoPod), 0);
    }

    #[test]
    fn buying_modules_is_all_or_nothing() {
        let wanted = [Module::Frame, Module::Engine(Engine::Small)];
        let cost: u64 = wanted.iter().map(|&module| module_price(module)).sum();
        let mut stash = Stash::default();
        stash.bank(&Haul {
            crystals: Crystals::of(CrystalKind::Common, cost as u32 - 1),
            ..Default::default()
        });
        let before = stash.clone();
        assert!(!stash.buy_modules(&wanted));
        assert_eq!(stash, before);

        stash.bank(&Haul {
            crystals: Crystals::of(CrystalKind::Common, 1),
            ..Default::default()
        });
        assert!(stash.buy_modules(&wanted));
        assert_eq!(stash.credits(), 0);
        assert!(stash.missing_modules(&wanted).is_empty());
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
                &[WeaponKind::GrenadeLauncher, Loadout::FREE_WEAPON],
            ),
            ..Loadout::default()
        };
        let mut stash = Stash::default();
        stash.put(&gear(
            &[ItemKind::RepairKit],
            &[WeaponKind::GrenadeLauncher],
        ));
        let fitted = stash.fit(&picked, &hold, &modules);
        assert_eq!(fitted.weapon, WeaponKind::GrenadeLauncher);
        assert_eq!(
            fitted.carried,
            gear(&[ItemKind::RepairKit], &[Loadout::FREE_WEAPON]),
            "one launcher, and it is fitted"
        );
        assert!(stash.holds(&fitted.gear()));

        stash.put(&picked.gear());
        assert_eq!(stash.fit(&picked, &hold, &modules), picked, "all there");
    }

    #[test]
    fn a_loadout_fits_to_its_hold() {
        let (hold, modules) = (HoldConfig::default(), ModuleConfig::default());
        let capacity =
            ShipStats::new(&Loadout::default().fitting.fitting(), &modules).hold_capacity_grams;
        let lasers = (capacity / hold.weapon_grams + 2) as usize;
        let picked = Loadout {
            carried: gear(&[], &vec![Loadout::FREE_WEAPON; lasers]),
            ..Loadout::default()
        };
        let fitted = Stash::default().fit(&picked, &hold, &modules);
        assert_eq!(fitted.carried.weapons.len(), lasers - 2);
        assert!(hold.gear_grams(&fitted.carried) <= capacity);
    }

    #[test]
    fn the_free_weapon_is_free_and_never_stashed() {
        let mut stash = Stash::default();
        assert!(stash.has_weapon(Loadout::FREE_WEAPON));
        assert!(!stash.has_weapon(WeaponKind::GrenadeLauncher));
        stash.put(&gear(&[], &[Loadout::FREE_WEAPON]));
        assert_eq!(stash, Stash::default());
        assert_eq!(stash.take(&gear(&[], &[Loadout::FREE_WEAPON])), Ok(()));
    }

    #[test]
    fn a_haul_banks_credits_and_gear_but_not_what_was_lost() {
        let mut stash = Stash::default();
        stash.bank(&Haul {
            crystals: Crystals::of(CrystalKind::Common, 40),
            extracted: gear(&[ItemKind::ShieldCharge], &[WeaponKind::GrenadeLauncher]),
            lost: gear(&[ItemKind::RepairKit], &[]),
        });
        assert_eq!(stash.credits(), 40);
        assert_eq!(stash.item_count(ItemKind::ShieldCharge), 1);
        assert_eq!(stash.weapon_count(WeaponKind::GrenadeLauncher), 1);
        assert_eq!(stash.item_count(ItemKind::RepairKit), 0);
    }

    #[test]
    fn buying_spends_credits() {
        let shield = Thing::Item(ItemKind::ShieldCharge);
        let laser = Thing::Weapon(WeaponKind::MiningLaser);
        let cost = price(shield).unwrap() + price(laser).unwrap();
        let mut stash = Stash::default();
        assert!(!stash.buy(shield));
        stash.bank(&Haul {
            crystals: Crystals::of(CrystalKind::Common, cost as u32),
            ..Default::default()
        });
        assert!(stash.buy(shield));
        assert!(stash.buy(laser));
        assert_eq!(stash.credits(), 0);
        assert_eq!(stash.item_count(ItemKind::ShieldCharge), 1);
        assert_eq!(stash.weapon_count(WeaponKind::MiningLaser), 1);
    }

    #[test]
    fn the_free_weapon_is_not_for_sale() {
        let mut stash = Stash::default();
        stash.bank(&Haul {
            crystals: Crystals::of(CrystalKind::Common, 1000),
            ..Default::default()
        });
        assert!(!stash.buy(Thing::Weapon(Loadout::FREE_WEAPON)));
        assert_eq!(stash.credits(), 1000);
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
            crystals: Crystals::of(CrystalKind::Common, 12),
            extracted: gear(&[ItemKind::RepairKit], &[WeaponKind::ChargeCannon]),
            lost: Gear::default(),
        });
        profile.loadout = Loadout {
            fitting: LoadoutFitting::Owned(StockFitting::Heavy.fitting()),
            weapon: WeaponKind::ChargeCannon,
            carried: gear(&[ItemKind::RepairKit], &[WeaponKind::Cannon]),
        };
        profile.save(&path).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), profile);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn selling_pays_half_the_price_and_the_loadout_lets_go_of_it() {
        let config = (HoldConfig::default(), ModuleConfig::default());
        let mut profile = Profile::default();
        profile
            .stash
            .put(&gear(&[ItemKind::RepairKit], &[WeaponKind::ChargeCannon]));
        profile.loadout.weapon = WeaponKind::ChargeCannon;
        profile
            .loadout
            .carried
            .push(Thing::Item(ItemKind::RepairKit));

        let charge_cannon = Thing::Weapon(WeaponKind::ChargeCannon);
        assert!(profile.sell(charge_cannon, &config.0, &config.1));
        assert_eq!(profile.stash.credits(), price(charge_cannon).unwrap() / 2);
        assert_eq!(profile.loadout.weapon, Loadout::FREE_WEAPON);
        assert_eq!(profile.loadout.carried.count(ItemKind::RepairKit), 1);

        assert!(
            !profile.sell(charge_cannon, &config.0, &config.1),
            "none left"
        );
        let cannon = Thing::Weapon(WeaponKind::Cannon);
        assert!(
            !profile.sell(cannon, &config.0, &config.1),
            "free, never stashed"
        );
    }
}
