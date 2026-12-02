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

use kyper_sim::fitting::{Core, Engine, Module};
use kyper_sim::item::{Inventory, ItemConfig, ItemKind};
use kyper_sim::loadout::{Gear, Haul, Loadout, LoadoutFitting};
use kyper_sim::weapon::WeaponKind;
use serde::{Deserialize, Serialize};

/// Credits a banked crystal is worth.
pub const CREDITS_PER_CRYSTAL: u64 = 1;

/// What an item costs at the base station. Weapons can't be bought, only found.
pub fn price(kind: ItemKind) -> u64 {
    match kind {
        ItemKind::ShieldCharge => 20,
        ItemKind::RepairKit => 30,
    }
}

/// What a module costs at the base station, until crafting makes them (`docs/PLAN.md`
/// §11.3).
pub fn module_price(module: Module) -> u64 {
    match module {
        Module::Bow => 20,
        Module::Core(Core::Basic) => 60,
        Module::Frame => 20,
        Module::CargoPod => 30,
        Module::Stern => 20,
        Module::Engine(Engine::Small) => 30,
        Module::Engine(Engine::Large) => 50,
    }
}

/// One player's progress.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Profile {
    pub stash: Stash,
    /// The loadout picked last, to start from next time. Not taken from the stash yet.
    pub loadout: Loadout,
}

/// What a player keeps between raids: credits, items, found weapons and modules. The stock
/// cannon is free and never stashed, and so is the free fitting.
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

    /// Whether a loadout can take `kind`: the cannon always, others while stashed.
    pub fn has_weapon(&self, kind: WeaponKind) -> bool {
        kind == WeaponKind::Cannon || self.weapon_count(kind) > 0
    }

    /// The part of `loadout` the stash holds, within the item capacities: what is left of
    /// a picked loadout after the stash lost some of it.
    pub fn fit(&self, loadout: &Loadout, config: &ItemConfig) -> Loadout {
        let mut inventory = Inventory::default();
        for kind in ItemKind::ALL {
            for _ in 0..loadout.inventory.count(kind).min(self.item_count(kind)) {
                inventory.add(kind, config);
            }
        }
        let weapon = if self.has_weapon(loadout.weapon) {
            loadout.weapon
        } else {
            WeaponKind::Cannon
        };
        let fitting = if self.missing_modules(&loadout.fitting.modules()).is_empty() {
            loadout.fitting.clone()
        } else {
            LoadoutFitting::Free
        };
        Loadout {
            fitting,
            weapon,
            inventory,
        }
    }

    /// Whether the stash holds all of `gear`.
    pub fn holds(&self, gear: &Gear) -> bool {
        let mut rest = self.clone();
        rest.take(gear).is_ok()
    }

    pub fn put(&mut self, gear: &Gear) {
        for &kind in &gear.items {
            *self.items.entry(kind).or_default() += 1;
        }
        for &kind in &gear.weapons {
            if kind != WeaponKind::Cannon {
                *self.weapons.entry(kind).or_default() += 1;
            }
        }
        for &module in &gear.modules {
            *self.modules.entry(module).or_default() += 1;
        }
    }

    /// Takes all of `gear` out, or nothing if any of it is missing.
    pub fn take(&mut self, gear: &Gear) -> Result<(), NotInStash> {
        let mut rest = self.clone();
        for &kind in &gear.items {
            take_one(&mut rest.items, kind)?;
        }
        for &kind in &gear.weapons {
            if kind != WeaponKind::Cannon {
                take_one(&mut rest.weapons, kind)?;
            }
        }
        for &module in &gear.modules {
            take_one(&mut rest.modules, module)?;
        }
        *self = rest;
        Ok(())
    }

    /// Banks what a ship brought out: its crystals become credits, its gear goes in.
    pub fn bank(&mut self, haul: &Haul) {
        self.credits += haul.crystals as u64 * CREDITS_PER_CRYSTAL;
        self.put(&haul.extracted);
    }

    /// Buys one `kind` for its [`price`]; returns whether the credits were enough.
    pub fn buy(&mut self, kind: ItemKind) -> bool {
        let Some(credits) = self.credits.checked_sub(price(kind)) else {
            return false;
        };
        self.credits = credits;
        *self.items.entry(kind).or_default() += 1;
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

/// The file of this game's identity, the iroh key it joins servers with, in [`data_dir`].
pub fn identity_key_path() -> Option<PathBuf> {
    Some(data_dir()?.join("identity.key"))
}

/// The key file of the `kyper_server` the lobby's Host starts, in [`data_dir`], so its
/// invite code stays the same between playtests.
pub fn child_server_key_path() -> Option<PathBuf> {
    Some(data_dir()?.join("child_server.key"))
}

/// The directory of the players' profiles on the `kyper_server` the lobby's Host starts, in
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
                Module::Bow,
                Module::Core(Core::Basic),
                Module::Stern,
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
        let config = ItemConfig::default();
        let picked = Loadout {
            fitting: owned_light(),
            ..Loadout::default()
        };
        let mut stash = Stash::default();
        stash.put(&Gear {
            modules: vec![Module::Bow, Module::Core(Core::Basic), Module::Stern],
            ..Gear::default()
        });
        assert_eq!(stash.fit(&picked, &config).fitting, LoadoutFitting::Free);
        stash.put(&Gear {
            modules: vec![Module::Engine(Engine::Large)],
            ..Gear::default()
        });
        assert_eq!(stash.fit(&picked, &config), picked);
    }

    #[test]
    fn modules_are_banked_when_extracted_and_not_when_lost() {
        let mut stash = Stash::default();
        stash.bank(&Haul {
            crystals: 0,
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
            crystals: (cost / CREDITS_PER_CRYSTAL) as u32 - 1,
            ..Default::default()
        });
        let before = stash.clone();
        assert!(!stash.buy_modules(&wanted));
        assert_eq!(stash, before);

        stash.bank(&Haul {
            crystals: 1,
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
        let config = ItemConfig::default();
        let mut inventory = Inventory::default();
        inventory.add(ItemKind::RepairKit, &config);
        inventory.add(ItemKind::RepairKit, &config);
        let picked = Loadout {
            weapon: WeaponKind::GrenadeLauncher,
            inventory,
            ..Loadout::default()
        };
        let mut stash = Stash::default();
        stash.put(&gear(&[ItemKind::RepairKit], &[]));
        let fitted = stash.fit(&picked, &config);
        assert_eq!(fitted.weapon, WeaponKind::Cannon);
        assert_eq!(fitted.inventory.count(ItemKind::RepairKit), 1);
        assert!(stash.holds(&fitted.gear()));

        stash.put(&picked.gear());
        assert_eq!(stash.fit(&picked, &config), picked, "all there");
    }

    #[test]
    fn the_cannon_is_free_and_never_stashed() {
        let mut stash = Stash::default();
        assert!(stash.has_weapon(WeaponKind::Cannon));
        assert!(!stash.has_weapon(WeaponKind::GrenadeLauncher));
        stash.put(&gear(&[], &[WeaponKind::Cannon]));
        assert_eq!(stash, Stash::default());
        assert_eq!(stash.take(&gear(&[], &[WeaponKind::Cannon])), Ok(()));
    }

    #[test]
    fn a_haul_banks_credits_and_gear_but_not_what_was_lost() {
        let mut stash = Stash::default();
        stash.bank(&Haul {
            crystals: 40,
            extracted: gear(&[ItemKind::ShieldCharge], &[WeaponKind::GrenadeLauncher]),
            lost: gear(&[ItemKind::RepairKit], &[]),
        });
        assert_eq!(stash.credits(), 40 * CREDITS_PER_CRYSTAL);
        assert_eq!(stash.item_count(ItemKind::ShieldCharge), 1);
        assert_eq!(stash.weapon_count(WeaponKind::GrenadeLauncher), 1);
        assert_eq!(stash.item_count(ItemKind::RepairKit), 0);
    }

    #[test]
    fn buying_spends_credits() {
        let mut stash = Stash::default();
        assert!(!stash.buy(ItemKind::ShieldCharge));
        stash.bank(&Haul {
            crystals: (price(ItemKind::ShieldCharge) / CREDITS_PER_CRYSTAL) as u32,
            ..Default::default()
        });
        assert!(stash.buy(ItemKind::ShieldCharge));
        assert_eq!(stash.credits(), 0);
        assert_eq!(stash.item_count(ItemKind::ShieldCharge), 1);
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
            crystals: 12,
            extracted: gear(&[ItemKind::RepairKit], &[WeaponKind::ChargeCannon]),
            lost: Gear::default(),
        });
        let mut inventory = Inventory::default();
        inventory.add(ItemKind::RepairKit, &ItemConfig::default());
        profile.loadout = Loadout {
            fitting: LoadoutFitting::Owned(StockFitting::Heavy.fitting()),
            weapon: WeaponKind::ChargeCannon,
            inventory,
        };
        profile.save(&path).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), profile);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
