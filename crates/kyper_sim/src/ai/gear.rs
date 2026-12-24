//! What an AI ship starts a match with (`docs/PLAN.md` §8, §11.4): a weapon, a fitting of
//! its own modules, a miner's machines and now and then a mining rig or a prospector, rolled at
//! random, most of it common and a little rare. It is owned, so a kill drops it (§3.3), and better modules make
//! a pilot bolder.

use bevy::prelude::*;
use rand::RngExt;
use rand::seq::IndexedRandom;

use super::Temperament;
use crate::fitting::{Bow, Core, Engine, Fitting, Jets, Module, Spine, StockFitting};
use crate::item::ItemKind;
use crate::rng::SimRng;
use crate::weapon::WeaponKind;

/// Relative odds of each part of an AI ship's starting gear. The weights of a list don't
/// need to add up to 1.
#[derive(Reflect, Debug, Clone)]
pub struct StartingGearOdds {
    /// The fitted weapon. One other than the cannon comes with a cannon as a spare, to fall
    /// back on.
    pub weapons: Vec<(f32, WeaponKind)>,
    /// The shape of the fitting, which the rolls below upgrade.
    pub shapes: Vec<(f32, StockFitting)>,
    pub bows: Vec<(f32, Bow)>,
    /// The jets on both mounts, the bow's and the stern's.
    pub jets: Vec<(f32, Jets)>,
    pub cores: Vec<(f32, Core)>,
    pub stern_engines: Vec<(f32, Engine)>,
    /// The mining rigs a miner starts its operation with, and what it has for it besides.
    pub miners_rigs: usize,
    pub miners_support: Vec<(f32, ItemKind)>,
    /// The chance (0–1) that any other carries a mining rig in its hold.
    pub mining_rig_chance: f64,
    /// Likewise a prospector.
    pub prospector_chance: f64,
}

impl Default for StartingGearOdds {
    fn default() -> Self {
        Self {
            // With what the temperaments favour, about half fly a found weapon.
            weapons: vec![
                (0.80, WeaponKind::Cannon),
                (0.20, WeaponKind::MiningLaser),
                (0.18, WeaponKind::ChargeCannon),
                (0.12, WeaponKind::GrenadeLauncher),
                (0.03, WeaponKind::IonCannon),
            ],
            shapes: vec![
                (0.6, StockFitting::Medium),
                (0.2, StockFitting::Light),
                (0.2, StockFitting::Heavy),
            ],
            bows: vec![
                (0.85, Bow::Basic),
                (0.15, Bow::Ram),
                (0.02, Bow::Scanner),
                (0.03, Bow::Salvage),
            ],
            jets: vec![
                (0.8, Jets::Basic),
                (0.15, Jets::Strong),
                (0.05, Jets::Vectored),
            ],
            cores: vec![
                (0.85, Core::Basic),
                (0.12, Core::Large),
                (0.03, Core::Fusion),
            ],
            stern_engines: vec![(0.9, Engine::Large), (0.1, Engine::Vectored)],
            miners_rigs: 2,
            miners_support: vec![(0.5, ItemKind::CanisterDepot), (0.5, ItemKind::SentryKit)],
            mining_rig_chance: 0.2,
            prospector_chance: 0.1,
        }
    }
}

/// Rolls while the core can't power the vectored modules rolled, before settling for the plain shape.
const FITTING_ROLLS: usize = 16;

impl StartingGearOdds {
    /// These odds with what suits a pilot of `temperament` made likelier. What has no chance
    /// here gets none.
    pub fn suited_to(&self, temperament: Temperament) -> Self {
        let mut odds = self.clone();
        match temperament {
            Temperament::Balanced => {}
            // Room for substances, and the tools to get them.
            Temperament::Miner => {
                favour(&mut odds.weapons, WeaponKind::MiningLaser, 5.0);
                favour(&mut odds.shapes, StockFitting::Heavy, 4.0);
                // It has no mounts for canisters.
                favour(&mut odds.shapes, StockFitting::Light, 0.0);
                odds.prospector_chance = (odds.prospector_chance * 4.0).min(1.0);
            }
            // Quick to a spill, and away from it.
            Temperament::Scavenger => {
                favour(&mut odds.shapes, StockFitting::Light, 2.0);
                favour(&mut odds.bows, Bow::Salvage, 4.0);
                favour(&mut odds.jets, Jets::Strong, 2.0);
                favour(&mut odds.stern_engines, Engine::Vectored, 2.0);
            }
            // A better gun, and a hull to fight with.
            Temperament::Hunter => {
                favour(&mut odds.weapons, WeaponKind::MiningLaser, 0.25);
                favour(&mut odds.weapons, WeaponKind::ChargeCannon, 4.0);
                favour(&mut odds.weapons, WeaponKind::GrenadeLauncher, 4.0);
                favour(&mut odds.weapons, WeaponKind::IonCannon, 8.0);
                favour(&mut odds.bows, Bow::Ram, 3.0);
                favour(&mut odds.bows, Bow::Scanner, 6.0);
                favour(&mut odds.bows, Bow::Salvage, 4.0);
                favour(&mut odds.jets, Jets::Strong, 2.0);
            }
            // One good shot out of the dark, from a small ship.
            Temperament::Ghost => {
                favour(&mut odds.weapons, WeaponKind::ChargeCannon, 3.0);
                favour(&mut odds.shapes, StockFitting::Light, 4.0);
            }
        }
        odds
    }

    pub fn roll_weapon(&self, rng: &mut SimRng) -> WeaponKind {
        pick(&self.weapons, rng).unwrap_or(WeaponKind::Cannon)
    }

    /// A shape with each of its modules rolled, rolled again while the core can't power it;
    /// the plain shape if none of the rolls flies.
    pub fn roll_fitting(&self, rng: &mut SimRng) -> Fitting {
        let shape = pick(&self.shapes, rng).unwrap_or_default().fitting();
        (0..FITTING_ROLLS)
            .find_map(|_| {
                let mut spine = shape.spine().clone();
                spine.bow = pick(&self.bows, rng).unwrap_or(spine.bow);
                let jets = pick(&self.jets, rng).unwrap_or(spine.bow_jets);
                spine.bow_jets = jets;
                spine.stern.jets = jets;
                spine.core = pick(&self.cores, rng).unwrap_or(spine.core);
                spine.stern.engine = pick(&self.stern_engines, rng).or(spine.stern.engine);
                Fitting::new(spine).ok()
            })
            .unwrap_or(shape)
    }

    /// The items it carries in its hold.
    pub fn roll_items(&self, temperament: Temperament, rng: &mut SimRng) -> Vec<ItemKind> {
        let mut items = match temperament {
            Temperament::Miner => self.roll_operation(rng),
            Temperament::Balanced
            | Temperament::Scavenger
            | Temperament::Hunter
            | Temperament::Ghost => {
                let has_rig = rng.random_bool(self.mining_rig_chance.clamp(0.0, 1.0));
                Vec::from_iter(has_rig.then_some(ItemKind::MiningRig))
            }
        };
        if rng.random_bool(self.prospector_chance.clamp(0.0, 1.0)) {
            items.push(ItemKind::Prospector);
        }
        items
    }

    /// The machines of a miner's operation.
    pub fn roll_operation(&self, rng: &mut SimRng) -> Vec<ItemKind> {
        std::iter::repeat_n(ItemKind::MiningRig, self.miners_rigs)
            .chain(pick(&self.miners_support, rng))
            .collect()
    }
}

/// Makes `part` this many times as likely against the others in `odds`.
fn favour<T: PartialEq>(odds: &mut [(f32, T)], part: T, times: f32) {
    for (weight, _) in odds.iter_mut().filter(|(_, value)| *value == part) {
        *weight *= times;
    }
}

/// One of `odds` by weight; `None` if all weights are zero (or the list is empty).
fn pick<T: Copy>(odds: &[(f32, T)], rng: &mut SimRng) -> Option<T> {
    odds.choose_weighted(&mut **rng, |&(weight, _)| weight.max(0.0))
        .ok()
        .map(|&(_, value)| value)
}

/// How much better than the free fitting's a fitting's modules are: 1 for each uncommon
/// module (ram bow, strong jets, large core, double engine), 2 for each rare one (vectored engine or jets,
/// fusion core). The weapon isn't in it: the fight-or-flee estimate counts it at its rate.
pub(crate) fn gear_grade(spine: &Spine) -> u32 {
    spine.modules().into_iter().map(module_grade).sum()
}

fn module_grade(module: Module) -> u32 {
    match module {
        // The scanner and salvage bows are tools: they don't fight any better.
        Module::Bow(Bow::Basic | Bow::Scanner | Bow::Salvage)
        | Module::Core(Core::Basic)
        | Module::Jets(Jets::Basic)
        | Module::Engine(Engine::Small | Engine::Large)
        | Module::Frame
        | Module::CargoPod
        | Module::Stern => 0,
        Module::Bow(Bow::Ram)
        | Module::Core(Core::Large)
        | Module::Engine(Engine::Double)
        | Module::Jets(Jets::Strong) => 1,
        Module::Core(Core::Fusion)
        | Module::Engine(Engine::Vectored)
        | Module::Jets(Jets::Vectored) => 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every roll flies, most fly common modules and a few rare ones.
    #[test]
    fn most_rolled_fittings_are_common_and_a_few_rare() {
        let odds = StartingGearOdds::default();
        let mut rng = SimRng::from_seed(7);
        let grades: Vec<u32> = (0..1000)
            .map(|_| gear_grade(odds.roll_fitting(&mut rng).spine()))
            .collect();
        let plain = grades.iter().filter(|&&grade| grade == 0).count();
        let rare = grades.iter().filter(|&&grade| grade >= 3).count();
        assert!(plain > 400, "{plain} of 1000 plain");
        assert!((20..200).contains(&rare), "{rare} of 1000 rare");
    }

    /// A hunter mostly brings a better gun than the cannon, a miner the mining laser and
    /// cargo pods.
    #[test]
    fn starting_gear_suits_the_temperament() {
        let share = |temperament, suits: fn(WeaponKind, &Fitting) -> bool| {
            let odds = StartingGearOdds::default().suited_to(temperament);
            let mut rng = SimRng::from_seed(3);
            let suited = (0..1000)
                .filter(|_| suits(odds.roll_weapon(&mut rng), &odds.roll_fitting(&mut rng)))
                .count();
            suited as f32 / 1000.0
        };
        let better_gun = |weapon, _: &Fitting| {
            matches!(
                weapon,
                WeaponKind::ChargeCannon | WeaponKind::GrenadeLauncher | WeaponKind::IonCannon
            )
        };
        let laser = |weapon, _: &Fitting| weapon == WeaponKind::MiningLaser;
        let big_hold = |_, fitting: &Fitting| {
            let modules = fitting.spine().modules();
            modules.iter().filter(|&&m| m == Module::CargoPod).count() >= 2
        };
        let (hunter, miner) = (Temperament::Hunter, Temperament::Miner);
        assert!(share(hunter, better_gun) > 0.5);
        assert!(share(miner, better_gun) < 0.3);
        assert!(share(miner, laser) > 0.4);
        assert!(share(hunter, laser) < 0.1);
        assert!(share(miner, big_hold) > 2.0 * share(hunter, big_hold));
    }

    #[test]
    fn a_fitting_the_core_cannot_power_is_rolled_again() {
        // The heavy shape with vectored jets and engine draws 2 × 3 + 6 = 12 power.
        let odds = StartingGearOdds {
            shapes: vec![(1.0, StockFitting::Heavy)],
            jets: vec![(1.0, Jets::Vectored)],
            cores: vec![(0.5, Core::Basic), (0.5, Core::Large)],
            stern_engines: vec![(1.0, Engine::Vectored)],
            ..default()
        };
        let mut rng = SimRng::from_seed(1);
        for _ in 0..50 {
            assert_eq!(odds.roll_fitting(&mut rng).spine().core, Core::Large);
        }
        // No core powers it: the plain shape.
        let odds = StartingGearOdds {
            cores: vec![(1.0, Core::Basic)],
            ..odds
        };
        assert_eq!(odds.roll_fitting(&mut rng), StockFitting::Heavy.fitting());
    }

    #[test]
    fn the_free_fitting_has_no_grade() {
        assert_eq!(gear_grade(Fitting::default().spine()), 0);
        let mut spine = Fitting::default().spine().clone();
        spine.bow = Bow::Ram;
        spine.stern.engine = Some(Engine::Vectored);
        assert_eq!(gear_grade(&spine), 3);
    }
}
