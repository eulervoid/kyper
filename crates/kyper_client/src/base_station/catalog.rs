//! What the base station lists: every item, weapon and module, with a description of what
//! it does and how it is used ([`description`], [`usage`]). Their icons are the HUD's
//! (`crate::icons`).

use kyper_sim::fitting::{Bow, Core, Engine, Jets, Module};
use kyper_sim::prelude::*;

/// What a thing does.
pub(super) fn description(thing: Thing) -> &'static str {
    match thing {
        Thing::Item(ItemKind::ShieldCharge) => {
            "RESTORES PART OF THE SHIELD, EVEN A BROKEN ONE. THE SHIELD NEVER RECHARGES BY ITSELF."
        }
        Thing::Item(ItemKind::RepairKit) => "RESTORES THE FULL HULL.",
        Thing::Item(ItemKind::BasicProbe) => {
            "PINGS THE SHIPS NEAR IT THAT NO ROCK HIDES, EVEN IN SHADOW AND FOG. AN ARROW AT THE PROBE POINTS AT EACH."
        }
        Thing::Item(ItemKind::DroneProbe) => {
            "A PROBE THAT FLIES ITSELF: ROUND THE ROCKS IN ITS WAY TO A POINT, WHERE IT HOVERS AND SCANS."
        }
        Thing::Item(ItemKind::Rocket) => {
            "SPEEDS UP AND EXPLODES WHERE IT HITS: A DIRECT HIT TAKES A FULL SHIELD AND PART OF THE HULL. IT DOESN'T HOME."
        }
        Thing::Item(ItemKind::MiningRig) => {
            "DRILLS A VEIN ON ITS OWN, FASTER THAN A SHIP AND WITH LESS LOST, INTO CANISTERS OF 40. LOUD, AND ANYONE CAN TAKE THEM: GUARD IT."
        }
        Thing::Item(ItemKind::Mine) => {
            "BLOWS UP ON ANY SHIP THAT COMES CLOSE, YOURS TOO. HARMLESS FOR 2 S AFTER IT IS DROPPED."
        }
        Thing::Item(ItemKind::EmpRocket) => {
            "FLIES LIKE A ROCKET, BUT DOES NO DAMAGE: SHIPS WITHIN 10 M LOSE THEIR CONTROLS AND DRIFT FOR 3 S. YOURS TOO."
        }
        Thing::Item(ItemKind::EmpMine) => {
            "GOES OFF NEAR ANY SHIP, YOURS TOO. NO DAMAGE: SHIPS WITHIN 12 M LOSE THEIR CONTROLS AND DRIFT FOR 3 S."
        }
        Thing::Item(ItemKind::Flare) => {
            "BURNS FOR 10 S AND LIGHTS UP EVERY SHIP NEAR IT, FOR EVERYONE TO SEE."
        }
        Thing::Item(ItemKind::Smoke) => {
            "A DENSE CLOUD THAT HIDES YOU AND WHAT IS BEHIND IT. THINS OUT AFTER ABOUT 12 S."
        }
        Thing::Item(ItemKind::Decoy) => {
            "SOUNDS LIKE A SHIP'S ENGINE FOR 15 S: AI SHIPS SEARCH WHERE THEY HEAR IT, PROBES PING IT AS A SHIP."
        }
        Thing::Weapon(WeaponKind::MiningLaser) => {
            "A STEADY BEAM: EATS THROUGH ROCKS AND KNOCKS CRYSTALS OFF THEM, BUT BARELY SCRATCHES A SHIELD."
        }
        Thing::Weapon(WeaponKind::Cannon) => {
            "FIRES BOLTS WHILE THE TRIGGER IS HELD; A FEW IN A ROW OVERHEAT IT. THE FREE SHIP COMES WITH ONE."
        }
        Thing::Weapon(WeaponKind::ChargeCannon) => {
            "CHARGES WHILE THE TRIGGER IS HELD, FIRES WHEN IT IS LET GO: THE LONGER THE CHARGE, THE HARDER THE SHOT."
        }
        Thing::Weapon(WeaponKind::GrenadeLauncher) => {
            "LOBS A SLOW SHELL THAT EXPLODES WHERE IT HITS OR RUNS OUT. THE BLAST HURTS YOU TOO, UP CLOSE."
        }
        Thing::Module(Module::Bow(Bow::Basic)) => {
            "THE FRONT OF THE SHIP: CARRIES THE RETROS AND A PAIR OF JETS."
        }
        Thing::Module(Module::Bow(Bow::Ram)) => {
            "A BOW REINFORCED FOR RAMMING: HEAVIER, TAKES LESS FROM WHAT IT HITS AND DEALS MORE."
        }
        Thing::Module(Module::Core(Core::Basic)) => {
            "SUPPLIES THE POWER VECTORED MODULES DRAW: ENOUGH FOR ONE ENGINE AND ONE PAIR OF JETS."
        }
        Thing::Module(Module::Core(Core::Large)) => {
            "POWER FOR THREE VECTORED ENGINES, OR FOR ONE AND VECTORED JETS ON BOW AND STERN; BIGGER AND HEAVIER."
        }
        Thing::Module(Module::Core(Core::Fusion)) => {
            "POWER FOR THREE VECTORED ENGINES AND VECTORED JETS ON BOW AND STERN; THE BIGGEST AND HEAVIEST CORE."
        }
        Thing::Module(Module::Frame) => "LENGTHENS THE SHIP AND CARRIES AN ENGINE ON EACH FLANK.",
        Thing::Module(Module::CargoPod) => {
            "A SEGMENT WITH A HOLD: MORE ROOM FOR CRYSTALS AND GEAR, A LONGER SHIP."
        }
        Thing::Module(Module::Stern) => {
            "THE BACK OF THE SHIP: ONE ENGINE IN THE MIDDLE AND A PAIR OF JETS."
        }
        Thing::Module(Module::Engine(Engine::Small)) => "A LIGHT ENGINE WITH LITTLE THRUST.",
        Thing::Module(Module::Engine(Engine::Large)) => {
            "THREE TIMES THE THRUST OF A SMALL ENGINE, FOR TWICE THE WEIGHT."
        }
        Thing::Module(Module::Engine(Engine::Double)) => {
            "TWO NOZZLES SIDE BY SIDE: THE MOST THRUST OF ANY ENGINE. HEAVY, SO THE SHIP TURNS SLOWER."
        }
        Thing::Module(Module::Engine(Engine::Vectored)) => {
            "A LARGE ENGINE WHOSE NOZZLE SWIVELS: IT ALSO TURNS AND STRAFES THE SHIP. DRAWS POWER."
        }
        Thing::Module(Module::Jets(Jets::Basic)) => {
            "MANOEUVRING JETS ON THE FLANKS: THEY PUSH THE SHIP SIDEWAYS AND TURN IT."
        }
        Thing::Module(Module::Jets(Jets::Strong)) => {
            "MORE THAN TWICE THE THRUST, FOR A LITTLE MORE WEIGHT: QUICKER TURNS AND STRAFING."
        }
        Thing::Module(Module::Jets(Jets::Vectored)) => {
            "JETS ON GIMBALS: THEY PUSH FORWARDS AND BACKWARDS TOO, NOT JUST SIDEWAYS. THEY DRAW POWER."
        }
    }
}

/// What a module that draws power draws, or a core supplies.
pub(super) fn power_fact(thing: Thing) -> Option<String> {
    match thing {
        Thing::Module(Module::Core(core)) => {
            Some(format!("SUPPLIES {} POWER", core.power_budget()))
        }
        Thing::Module(module) if module.power() > 0 => {
            Some(format!("DRAWS {} POWER", module.power()))
        }
        Thing::Module(_) | Thing::Item(_) | Thing::Weapon(_) => None,
    }
}

/// The buttons that use things, named for a player's device.
pub(super) struct UseButtons {
    /// Uses the ready item (tap) or opens the item menu (hold).
    pub item: &'static str,
    pub fire: &'static str,
    pub swap_weapon: &'static str,
}

/// How a thing is used in a match.
pub(super) fn usage(thing: Thing, buttons: &UseButtons) -> String {
    let item = buttons.item;
    let item_use = |how: &str| {
        format!("{how}. TAP {item} TO USE THE READY ITEM, HOLD IT TO PICK ONE FROM THE ITEM MENU.")
    };
    match thing {
        Thing::Item(ItemKind::ShieldCharge | ItemKind::RepairKit) => {
            item_use("TAKES A MOMENT, WHILE THE SHIP SHOWS UP")
        }
        Thing::Item(ItemKind::BasicProbe) => item_use("SHOT ALONG YOUR AIM; DRIFTS ON, SLOWING"),
        Thing::Item(ItemKind::DroneProbe) => item_use("FLIES OUT ALONG YOUR AIM"),
        Thing::Item(ItemKind::Rocket | ItemKind::EmpRocket | ItemKind::Flare | ItemKind::Decoy) => {
            item_use("FIRED ALONG YOUR AIM")
        }
        Thing::Item(ItemKind::Mine | ItemKind::EmpMine) => item_use("DROPPED BEHIND YOU"),
        Thing::Item(ItemKind::Smoke) => item_use("DROPPED WHERE YOU ARE"),
        Thing::Item(ItemKind::MiningRig) => {
            item_use("SET ON THE VEIN YOUR AIM POINTS AT, UP TO 12 M OFF")
        }
        Thing::Weapon(_) => format!(
            "FIT IT, OR CARRY IT AS A SPARE. {} FIRES THE FITTED WEAPON, {} SWAPS IN THE NEXT SPARE.",
            buttons.fire, buttons.swap_weapon
        ),
        Thing::Module(_) => "PART OF THE SHIP, AND LOST WITH IT.".into(),
    }
}
