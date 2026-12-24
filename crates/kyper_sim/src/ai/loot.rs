//! What an AI pilot takes and what it throws out to make room (`docs/PLAN.md` §8, §6.9):
//! it takes what it can use, by value; for something better it throws out common crystals
//! or its least valuable gear, gear it can't use first; it leaves gear it can't use.

use crate::crystal::CrystalKind;
use crate::hold::{Hold, HoldConfig, Thing};
use crate::input::InventoryAction;
use crate::inventory::InventoryConfig;
use crate::item::ItemKind;
use crate::salvage::{Loot, LootTable};
use crate::weapon::{WeaponKind, Weapons};

/// What a thing is worth to a pilot (credits, about its base-station price), `None` for what
/// it can't use: modules and valuables (it keeps no stash).
fn worth(thing: Thing) -> Option<u32> {
    match thing {
        Thing::Item(ItemKind::ShieldCharge) => Some(50),
        Thing::Item(ItemKind::RepairKit) => Some(75),
        Thing::Item(ItemKind::Mine) => Some(60),
        Thing::Item(ItemKind::Smoke) => Some(50),
        Thing::Item(ItemKind::BasicProbe) => Some(25),
        Thing::Item(ItemKind::DroneProbe) => Some(110),
        Thing::Item(ItemKind::Rocket) => Some(75),
        Thing::Item(ItemKind::EmpRocket) => Some(90),
        Thing::Item(ItemKind::EmpMine) => Some(75),
        Thing::Item(ItemKind::Flare) => Some(35),
        Thing::Item(ItemKind::Decoy) => Some(60),
        Thing::Item(ItemKind::MiningRig) => Some(300),
        Thing::Item(ItemKind::WarpBeacon) => Some(1200),
        Thing::Weapon(WeaponKind::Cannon) => Some(100),
        Thing::Weapon(WeaponKind::MiningLaser) => Some(150),
        Thing::Weapon(WeaponKind::GrenadeLauncher) => Some(225),
        Thing::Weapon(WeaponKind::ChargeCannon) => Some(300),
        Thing::Crystal(kind) => Some(kind.credits()),
        Thing::Module(_) | Thing::DamagedPart(_) | Thing::Valuable(_) => None,
    }
}

/// Whether a pilot can take `thing` now, or after throwing out the press `Drop` names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Room {
    Fits,
    /// Throw this out first (then look again).
    Drop(InventoryAction),
    /// Not without throwing out more than it is worth.
    None,
}

/// A pilot's judgement of loot, from its hold and weapons.
pub(super) struct LootSense<'a> {
    pub hold: &'a Hold,
    pub weapons: &'a Weapons,
    pub hold_config: &'a HoldConfig,
    pub inventory_config: &'a InventoryConfig,
    /// [`AiConfig::gear_worth`](super::AiConfig).
    pub gear_worth: f32,
}

impl LootSense<'_> {
    /// What `thing` is worth to the pilot if it would take it: something it can use, and not
    /// a weapon it already has aboard.
    fn wanted_worth(&self, thing: Thing) -> Option<u32> {
        let aboard = match thing {
            Thing::Weapon(kind) => {
                self.weapons.fitted() == kind || self.hold.weapons().contains(&kind)
            }
            Thing::Item(_)
            | Thing::Module(_)
            | Thing::DamagedPart(_)
            | Thing::Valuable(_)
            | Thing::Crystal(_) => false,
        };
        worth(thing).filter(|_| !aboard)
    }

    /// How the pilot gets `thing` into its hold, if it wants it at all.
    pub fn room_for(&self, thing: Thing) -> Room {
        let Some(gain) = self.wanted_worth(thing) else {
            return Room::None;
        };
        let needed = self
            .hold_config
            .grams(thing)
            .saturating_sub(self.hold.free_grams(self.hold_config));
        if needed == 0 {
            return Room::Fits;
        }
        // What it would throw out, in turn: gear it can't use, common crystals a batch at a
        // time, then its gear by value, each (press, grams, worth).
        let gear = self.hold.gear();
        let mut throwable: Vec<(InventoryAction, u32, u32)> = gear
            .entries()
            .filter(|&(thing, _)| worth(thing).is_none())
            .map(|(thing, count)| {
                (
                    InventoryAction::Drop { thing, count },
                    self.hold_config.grams(thing) * count,
                    0,
                )
            })
            .collect();
        let batch = self.inventory_config.crystal_batch_units.max(1);
        let mut commons = self.hold.crystals().units_of(CrystalKind::Common);
        while commons > 0 {
            let units = commons.min(batch);
            throwable.push((
                InventoryAction::Drop {
                    thing: Thing::Crystal(CrystalKind::Common),
                    count: batch,
                },
                units * self.hold_config.crystal_grams,
                units * CrystalKind::Common.credits(),
            ));
            commons -= units;
        }
        let mut usable: Vec<(Thing, u32)> = gear
            .entries()
            .filter(|(thing, _)| !matches!(thing, Thing::Crystal(_)))
            .filter_map(|(thing, _)| Some((thing, worth(thing)?)))
            .collect();
        usable.sort_by_key(|&(_, worth)| worth);
        throwable.extend(usable.into_iter().map(|(thing, worth)| {
            (
                InventoryAction::Drop { thing, count: 1 },
                self.hold_config.grams(thing),
                worth,
            )
        }));

        let (mut freed, mut lost) = (0, 0);
        for (_, grams, worth) in &throwable {
            if freed >= needed {
                break;
            }
            freed += grams;
            lost += worth;
        }
        match throwable.first() {
            Some(&(first, ..)) if freed >= needed && lost < gain => Room::Drop(first),
            Some(_) | None => Room::None,
        }
    }

    /// How the pilot takes what a hatch holds, if it wants it: crystals while it has room
    /// for some, a thing as [`Self::room_for`] says.
    pub fn room_for_loot(&self, loot: Loot) -> Room {
        match loot {
            Loot::Nothing => Room::None,
            Loot::Crystals { .. } if self.hold.room_for_crystals(self.hold_config) > 0 => {
                Room::Fits
            }
            Loot::Crystals { .. } => Room::None,
            Loot::Item(_)
            | Loot::Weapon(_)
            | Loot::Module(_)
            | Loot::DamagedPart(_)
            | Loot::Valuable(_) => loot
                .thing()
                .map_or(Room::None, |thing| self.room_for(thing)),
        }
    }

    /// What taking `thing` counts for (credits, `gear_worth` of its worth): nothing if the
    /// pilot wouldn't take it.
    pub fn gain_of(&self, thing: Thing) -> f32 {
        match self.room_for(thing) {
            Room::Fits | Room::Drop(_) => {
                self.wanted_worth(thing).unwrap_or(0) as f32 * self.gear_worth
            }
            Room::None => 0.0,
        }
    }

    /// What taking `loot` brings the pilot (credits): of crystals, as many as fit.
    pub fn gain_from(&self, loot: Loot) -> f32 {
        match loot {
            Loot::Nothing => 0.0,
            Loot::Crystals { kind, units } => {
                let units = units.min(self.hold.room_for_crystals(self.hold_config));
                (units * kind.credits()) as f32
            }
            Loot::Item(_)
            | Loot::Weapon(_)
            | Loot::Module(_)
            | Loot::DamagedPart(_)
            | Loot::Valuable(_) => loot.thing().map_or(0.0, |thing| self.gain_of(thing)),
        }
    }

    /// What a hatch rolled from `table` brings the pilot on average (credits).
    pub fn expected_gain(&self, table: &LootTable) -> f32 {
        let odds = table.odds((table.min_crystals + table.max_crystals) / 2);
        let total: f32 = odds.iter().map(|(weight, _)| weight.max(0.0)).sum();
        let gain: f32 = odds
            .iter()
            .map(|&(weight, loot)| weight.max(0.0) * self.gain_from(loot))
            .sum();
        gain / total.max(1e-6)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::crystal::Crystals;
    use crate::fitting::{Jets, Module};

    fn sense_of<'a>(
        hold: &'a Hold,
        weapons: &'a Weapons,
        hold_config: &'a HoldConfig,
        inventory_config: &'a InventoryConfig,
    ) -> LootSense<'a> {
        LootSense {
            hold,
            weapons,
            hold_config,
            inventory_config,
            gear_worth: 1.0,
        }
    }

    #[test]
    fn a_pilot_leaves_what_it_cannot_use_and_weapons_it_has() {
        let (config, inventory) = (HoldConfig::default(), InventoryConfig::default());
        let hold = Hold::with_capacity(1_000_000);
        let weapons = Weapons::new(WeaponKind::ChargeCannon);
        let sense = sense_of(&hold, &weapons, &config, &inventory);
        assert_eq!(sense.room_for(Thing::Module(Module::CargoPod)), Room::None);
        assert_eq!(
            sense.room_for(Thing::Weapon(WeaponKind::ChargeCannon)),
            Room::None
        );
        for kind in ItemKind::ALL {
            assert_eq!(sense.room_for(Thing::Item(kind)), Room::Fits, "{kind:?}");
        }
    }

    /// A full hold makes room for something better: gear it can't use first, then commons,
    /// never more than the new thing is worth.
    #[test]
    fn a_full_pilot_throws_out_what_is_worth_less() {
        let (config, inventory) = (HoldConfig::default(), InventoryConfig::default());
        let weapons = Weapons::default();
        let jets = Thing::Module(Module::Jets(Jets::Basic));
        let mut hold = Hold::with_capacity(config.weapon_grams + config.grams(jets));
        hold.add(jets, &config);
        hold.add_crystals(Crystals::of(CrystalKind::Common, 100), &config);
        let sense = sense_of(&hold, &weapons, &config, &inventory);
        assert_eq!(
            sense.room_for(Thing::Weapon(WeaponKind::MiningLaser)),
            Room::Drop(InventoryAction::Drop {
                thing: jets,
                count: 1
            }),
            "the jets it can't use first"
        );

        let mut hold = Hold::with_capacity(config.weapon_grams);
        hold.add_crystals(Crystals::of(CrystalKind::Common, 100), &config);
        let sense = sense_of(&hold, &weapons, &config, &inventory);
        assert_eq!(
            sense.room_for(Thing::Weapon(WeaponKind::MiningLaser)),
            Room::Drop(InventoryAction::Drop {
                thing: Thing::Crystal(CrystalKind::Common),
                count: 10,
            }),
            "ten commons are worth less than a laser"
        );

        let mut hold = Hold::with_capacity(config.weapon_grams);
        hold.add_crystals(Crystals::of(CrystalKind::Exotic, 100), &config);
        let sense = sense_of(&hold, &weapons, &config, &inventory);
        assert_eq!(
            sense.room_for(Thing::Weapon(WeaponKind::MiningLaser)),
            Room::None,
            "exotics are worth more"
        );
    }
}
