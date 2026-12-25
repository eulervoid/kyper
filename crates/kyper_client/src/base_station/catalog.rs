//! What the base station lists: every substance, item, weapon, module, valuable and material, with a
//! description of what it does and how it is used ([`description`], [`usage`]), and the order to find them in
//! ([`things_by_kind_and_price`]). Their icons are the HUD's
//! (`crate::icons`).

use std::borrow::Cow;

use kyper_profile::price;
use kyper_sim::fitting::{Bow, Core, Engine, Jets, Module};
use kyper_sim::prelude::*;

use crate::button_labels::ButtonCap;
use crate::prompt::{PromptText, prompt};
use crate::ui;
use crate::units;

/// What a thing is for: things of a kind are listed together, in this order.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ThingKind {
    Substance,
    Item,
    Weapon,
    Bow,
    Core,
    /// The rest of the hull: segments and the stern.
    Hull,
    Engine,
    Jets,
    Valuable,
    Material,
}

impl ThingKind {
    fn of(thing: Thing) -> Self {
        match thing {
            Thing::Substance(_) => ThingKind::Substance,
            Thing::Item(_) => ThingKind::Item,
            Thing::Weapon(_) => ThingKind::Weapon,
            Thing::Module(Module::Bow(_)) => ThingKind::Bow,
            Thing::Module(Module::Core(_)) => ThingKind::Core,
            Thing::Module(Module::Frame | Module::CargoPod | Module::Stern) => ThingKind::Hull,
            Thing::Module(Module::Engine(_)) => ThingKind::Engine,
            Thing::Module(Module::Jets(_)) => ThingKind::Jets,
            Thing::Valuable(_) => ThingKind::Valuable,
            Thing::Material(_) => ThingKind::Material,
            Thing::DamagedPart(_) => ThingKind::of(thing.whole()),
        }
    }
}

/// Every substance, item, weapon, module, valuable and material: by kind, and the cheapest of a
/// kind first.
pub(super) fn things_by_kind_and_price() -> Vec<Thing> {
    let substances = SubstanceKind::BY_WORTH.into_iter().map(Thing::Substance);
    let items = ItemKind::ALL.into_iter().map(Thing::Item);
    let weapons = WeaponKind::ALL.into_iter().map(Thing::Weapon);
    let modules = Module::ALL.into_iter().map(Thing::Module);
    let valuables = Valuable::ALL.into_iter().map(Thing::Valuable);
    let materials = MaterialKind::BY_WORTH.into_iter().map(Thing::Material);
    let mut things: Vec<Thing> = substances
        .chain(items)
        .chain(weapons)
        .chain(modules)
        .chain(valuables)
        .chain(materials)
        .collect();
    things.sort_by_key(|&thing| (ThingKind::of(thing), price(thing)));
    things
}

/// Those with `damaged` parts, each after the whole one of its kind, the best first.
pub(super) fn things_with_damaged(damaged: impl IntoIterator<Item = DamagedPart>) -> Vec<Thing> {
    let mut damaged: Vec<DamagedPart> = damaged.into_iter().collect();
    damaged.sort_by_key(|part| std::cmp::Reverse(part.condition));
    let after = |thing: Thing| {
        let same = damaged.iter().copied().map(Thing::DamagedPart);
        same.filter(move |damaged| damaged.whole() == thing)
    };
    things_by_kind_and_price()
        .into_iter()
        .flat_map(|thing| [thing].into_iter().chain(after(thing)).collect::<Vec<_>>())
        .collect()
}

/// What a thing does.
pub(super) fn description(
    thing: Thing,
    rockets: &RocketConfig,
    mines: &MineConfig,
    rigs: &RigConfig,
) -> Cow<'static, str> {
    let brack = ui::substance_name(SubstanceKind::Brack);
    let halcene = ui::substance_name(SubstanceKind::Halcene);
    let morvane = ui::substance_name(SubstanceKind::Morvane);
    let text = match thing {
        Thing::DamagedPart(_) => return description(thing.whole(), rockets, mines, rigs),
        Thing::Substance(SubstanceKind::Brack) => {
            "A MINERAL, MINED FROM ROCKS WITH SEAMS OF GREY TEAL METAL."
        }
        Thing::Substance(SubstanceKind::Halcene) => {
            "A CRYSTAL, MINED FROM ROCKS WITH ALMOST WHITE SHARDS IN THEM, AWAY FROM THE CENTRE."
        }
        Thing::Substance(SubstanceKind::Morvane) => {
            "A LIQUID METAL, MINED FROM ROCKS WITH DARK, SHINY CRACKS, FAR FROM THE CENTRE."
        }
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
        Thing::Item(ItemKind::Prospector) => {
            "A DRONE THAT FLIES FROM ROCK TO ROCK AND MARKS WHAT CAN BE DRILLED, FOR YOU ALONE. FINDS HIDDEN VEINS: RICH ROCKS THAT LOOK BARE. COMES BACK AFTER A MINUTE: PICK IT UP AND USE IT AGAIN."
        }
        Thing::Item(ItemKind::CollectorDrone) => {
            "A DRONE THAT FLIES WITH YOU AND TOWS THE LOOSE THINGS NEAR YOU INTO YOUR HOLD, THE BEST FIRST, AS LONG AS THEY FIT. LEAVES CANISTERS ALONE. SWITCHES OFF BESIDE YOU AFTER 90 S: PICK IT UP AND USE IT AGAIN."
        }
        Thing::Item(ItemKind::Rocket) => {
            "SPEEDS UP AND EXPLODES WHERE IT HITS: A DIRECT HIT TAKES A FULL SHIELD AND PART OF THE HULL. IT DOESN'T HOME."
        }
        Thing::Substance(SubstanceKind::Pressed) => {
            return format!(
                "PRESSED BY A COMPRESSING RIG FROM 8 {brack} EACH: WORTH 6 OF THEM, AS LIGHT AS ONE."
            )
            .into();
        }
        Thing::Substance(SubstanceKind::Fused) => {
            return format!(
                "MADE BY A SYNTHESIZER FROM 6 {brack} AND 2 {halcene} EACH, AS LIGHT AS ONE."
            )
            .into();
        }
        Thing::Item(ItemKind::CompressingRig) => {
            return format!(
                "DRILLS A ROCK WITH {brack} ON ITS OWN AND PRESSES IT, 8 INTO 1 WORTH 6, INTO CANISTERS OF 10. LOUD, AND ANYONE CAN TAKE THEM."
            )
            .into();
        }
        Thing::Item(ItemKind::MiningRig) => {
            return format!(
                "DRILLS A ROCK ON ITS OWN, SLOWER THAN A SHIP, INTO CANISTERS OF {} {brack}, {} {halcene} OR {} {morvane}. LOUD, AND ANYONE CAN TAKE THEM: GUARD IT.",
                rigs.brack_canister_units, rigs.halcene_canister_units, rigs.morvane_canister_units
            )
            .into();
        }
        Thing::Item(ItemKind::CanisterDepot) => {
            "ITS 3 DRONES FETCH THE CANISTERS YOUR MACHINES PUSH OUT WITHIN 60 M AND MOOR UP TO 8. TAKE THEM WITH YOUR BEAM, AS ANYONE CAN: GUARD IT."
        }
        Thing::Item(ItemKind::Synthesizer) => {
            return format!(
                "A STATION THAT MAKES 1 {} OF 6 {brack} AND 2 {halcene}. ITS 3 DRONES BRING IT YOUR RIGS' CANISTERS FROM WITHIN 60 M: ABOUT 3 RIGS KEEP IT BUSY. LOUD, BRIGHT AND WORTH ROBBING: GUARD IT.",
                ui::substance_name(SubstanceKind::Fused)
            )
            .into();
        }
        Thing::Item(ItemKind::SentryKit) => {
            "YOUR OWN SENTRY. FIRES AT GUARDS AND HAZARDS, AT A SHIP ONLY FOR A MINUTE AFTER IT HARMED YOU OR YOUR MACHINES OR TOOK YOUR CANISTER. BLUE LIGHT: PEACEFUL. MAX 3."
        }
        Thing::Item(ItemKind::WarpBeacon) => {
            "TAKES THE SHIP OUT ON THE SPOT WITH ALL IT CARRIES, AS IF A TRANSPORT HAD: NO ZONE, NO LANE. GOOD FOR ONE USE."
        }
        Thing::Item(ItemKind::Mine) => {
            "BLOWS UP ON ANY SHIP THAT COMES CLOSE, YOURS TOO. HARMLESS FOR 2 S AFTER IT IS DROPPED."
        }
        Thing::Item(ItemKind::EmpRocket) => {
            return format!(
                "FLIES LIKE A ROCKET, BUT DOES NO DAMAGE: SHIPS WITHIN {} LOSE THEIR CONTROLS AND DRIFT FOR 3 S. YOURS TOO.",
                units::length(rockets.emp.radius)
            )
            .into();
        }
        Thing::Item(ItemKind::EmpMine) => {
            return format!(
                "GOES OFF NEAR ANY SHIP, YOURS TOO. NO DAMAGE: SHIPS WITHIN {} LOSE THEIR CONTROLS AND DRIFT FOR 3 S.",
                units::length(mines.emp.radius)
            )
            .into();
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
            "A STEADY BEAM: EATS THROUGH ROCKS AND KNOCKS BITS OF THEIR VEINS OFF, BUT BARELY SCRATCHES A SHIELD."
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
        Thing::Weapon(WeaponKind::IonCannon) => {
            "TEARS SHIELDS DOWN, HARDLY SCRATCHES A HULL. A SHIP WITHOUT A SHIELD HAS WEAK ENGINES FOR A MOMENT, AND IS NEVER BLOWN UP."
        }
        Thing::Module(Module::Bow(Bow::Basic)) => {
            "THE FRONT OF THE SHIP: CARRIES THE RETROS AND A PAIR OF JETS."
        }
        Thing::Module(Module::Bow(Bow::Ram)) => {
            "A BOW REINFORCED FOR RAMMING: HEAVIER, TAKES LESS FROM WHAT IT HITS AND DEALS MORE."
        }
        Thing::Module(Module::Bow(Bow::Scanner)) => {
            "HOLD THE TURRET ON A SHIP IN SIGHT: IT SHOWS THE RAREST THING ABOARD AND ROUGHLY WHAT THE CARGO IS WORTH. ITS PILOT NOTICES."
        }
        Thing::Module(Module::Bow(Bow::Salvage)) => "JAWS THAT OPEN HATCHES TWICE AS FAST.",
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
            "A SEGMENT WITH A HOLD: MORE ROOM FOR WHAT YOU MINE AND FIND, A LONGER SHIP."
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
            "A LARGE ENGINE WHOSE NOZZLE SWIVELS: IT ALSO TURNS AND STRAFES THE SHIP."
        }
        Thing::Module(Module::Jets(Jets::Basic)) => {
            "MANOEUVRING JETS ON THE FLANKS: THEY PUSH THE SHIP SIDEWAYS AND TURN IT."
        }
        Thing::Module(Module::Jets(Jets::Strong)) => {
            "MORE THAN TWICE THE THRUST, FOR A LITTLE MORE WEIGHT: QUICKER TURNS AND STRAFING."
        }
        Thing::Module(Module::Jets(Jets::Vectored)) => {
            "JETS ON GIMBALS: THEY PUSH FORWARDS AND BACKWARDS TOO, NOT JUST SIDEWAYS."
        }
        Thing::Valuable(Valuable::Relic) => {
            "AN ORRERY FROM WHEN SHIPS STILL HAD CREWS. COLLECTORS PAY A LOT FOR IT."
        }
        Thing::Valuable(Valuable::DataCore(_)) => {
            "A FREIGHTER'S MEMORY, STILL LOCKED. YOUR STATION DECODES IT INTO A BLUEPRINT YOU DON'T KNOW YET."
        }
        Thing::Material(MaterialKind::Scrap) => {
            "PLATING AND STRUTS OFF A DEAD HULL. FOUND IN DERELICTS, MOST OF ALL IN OLD WRECKS."
        }
        Thing::Material(MaterialKind::Electronics) => {
            "BOARDS THAT STILL WORK. FOUND IN DERELICTS, MOST OF ALL IN SATELLITES."
        }
        Thing::Material(MaterialKind::DroneCore) => {
            "WHAT A MACHINE THINKS WITH. SHOT-DOWN SEEKERS, SENTRIES, GRAPPLERS, NESTS AND SCOUTS LEAVE ONE."
        }
    };
    text.into()
}

/// The buttons that use things, on a player's device.
pub(super) struct UseButtons {
    /// Uses the ready item (tap) or opens the item menu (hold).
    pub item: ButtonCap,
    pub fire: ButtonCap,
    pub swap_weapon: ButtonCap,
}

/// What `module` does for a ship, in numbers; nothing for one that only holds others.
fn module_effects(module: Module, modules: &ModuleConfig, impact: &ImpactConfig) -> Vec<String> {
    let spec = modules.spec(module);
    let mut effects = Vec::new();
    for (newtons, direction) in [
        (spec.forward_thrust, "AHEAD"),
        (spec.reverse_thrust, "BACK"),
        (spec.lateral_thrust, "SIDEWAYS"),
    ] {
        if newtons > 0.0 {
            effects.push(format!("{} {direction}", units::force(newtons)));
        }
    }
    if spec.gyro_torque > 0.0 {
        effects.push(format!("{} TO TURN", units::torque(spec.gyro_torque)));
    }
    if spec.hold_grams > 0 {
        effects.push(format!(
            "{} OF HOLD",
            units::mass(kilograms(spec.hold_grams))
        ));
    }
    match module {
        Module::Bow(bow) => {
            let bow = impact.bow_impact(bow);
            effects.push(format!(
                "TAKES ×{}, DEALS ×{} HEAD ON",
                bow.taken, bow.dealt
            ));
        }
        Module::Core(core) => effects.push(format!("SUPPLIES {} POWER", core.power_budget())),
        Module::Frame | Module::CargoPod | Module::Stern | Module::Engine(_) | Module::Jets(_) => {}
    }
    if module.power() > 0 {
        effects.push(format!("DRAWS {} POWER", module.power()));
    }
    effects
}

/// How a thing is used in a match, and what a module changes about its ship.
pub(super) fn usage(
    thing: Thing,
    buttons: &UseButtons,
    modules: &ModuleConfig,
    impact: &ImpactConfig,
    machines: &MachineConfig,
    sentries: &SentryConfig,
) -> PromptText {
    let item = buttons.item;
    let item_use = |how: &str| {
        prompt![
            how,
            ". TAP ",
            item,
            " TO USE THE READY ITEM, HOLD IT TO PICK ONE FROM THE ITEM MENU."
        ]
    };
    match thing {
        Thing::Substance(_) => {
            prompt!["SELL THEM. IN A MATCH THEY FIT INTO CANISTERS, AND ARE LOST WITH THE SHIP."]
        }
        Thing::Item(ItemKind::ShieldCharge | ItemKind::RepairKit) => {
            item_use("TAKES A MOMENT, WHILE THE SHIP SHOWS UP")
        }
        Thing::Item(ItemKind::BasicProbe) => item_use("SHOT ALONG YOUR AIM; DRIFTS ON, SLOWING"),
        Thing::Item(ItemKind::DroneProbe) => item_use("FLIES OUT ALONG YOUR AIM"),
        Thing::Item(ItemKind::Prospector) => item_use("STARTS WITH THE ROCKS ALONG YOUR AIM"),
        Thing::Item(ItemKind::CollectorDrone) => {
            item_use("USE IT AGAIN WHILE IT IS OUT TO CALL IT BACK")
        }
        Thing::Item(ItemKind::Rocket | ItemKind::EmpRocket | ItemKind::Flare | ItemKind::Decoy) => {
            item_use("FIRED ALONG YOUR AIM")
        }
        Thing::Item(ItemKind::Mine | ItemKind::EmpMine) => item_use("DROPPED BEHIND YOU"),
        Thing::Item(ItemKind::Smoke) => item_use("DROPPED WHERE YOU ARE"),
        Thing::Item(ItemKind::WarpBeacon) => item_use(
            "TAKES 5 S, WHILE EVERYONE NEARBY SEES AND HEARS SPACE GATHER. HITS DON'T STOP IT, LOSING THE SHIP DOES",
        ),
        Thing::Item(ItemKind::MiningRig | ItemKind::CompressingRig) => item_use(&format!(
            "SET ON THE ROCK YOUR AIM POINTS AT, UP TO {} OFF. BEAM IT AND HOLD THE BUTTON TO DRILL TO PACK IT UP AGAIN",
            units::length(machines.reach)
        )),
        Thing::Item(ItemKind::CanisterDepot) => item_use(&format!(
            "SET ON THE ROCK YOUR AIM POINTS AT, UP TO {} OFF, WHERE THERE IS ROOM. BEAM IT AND HOLD THE BUTTON TO DRILL TO PACK IT UP AGAIN",
            units::length(machines.reach)
        )),
        Thing::Item(ItemKind::Synthesizer) => item_use(&format!(
            "SET ON THE ROCK YOUR AIM POINTS AT, UP TO {} OFF, OR IN FREE SPACE, WHERE THERE IS ROOM. BEAM IT TO FILL OR EMPTY IT BY HAND; ONCE IT IS EMPTY, HOLD THE BUTTON TO DRILL TO PACK IT UP",
            units::length(machines.reach)
        )),
        Thing::Item(ItemKind::SentryKit) => item_use(&format!(
            "SET ON THE ROCK YOU AIM AT, UP TO {} OFF, NOT WITHIN {} OF AN EXTRACTION ZONE",
            units::length(machines.reach),
            units::length(sentries.range)
        )),
        Thing::Weapon(_) => prompt![
            "FIT IT, OR CARRY IT AS A SPARE. ",
            buttons.fire,
            " FIRES THE FITTED WEAPON, ",
            buttons.swap_weapon,
            " SWAPS IN THE NEXT SPARE."
        ],
        Thing::Valuable(Valuable::Relic) => {
            prompt!["OF NO USE IN A MATCH. BRING IT OUT AND SELL IT."]
        }
        Thing::Valuable(Valuable::DataCore(_)) => {
            prompt![
                "OF NO USE IN A MATCH. BRING IT OUT, AND DECODE IT ON THE STATION TAB OR SELL IT."
            ]
        }
        Thing::Material(_) => {
            prompt!["OF NO USE IN A MATCH. BRING IT OUT: FABRICATORS AND WHAT THEY MAKE TAKE IT."]
        }
        Thing::DamagedPart(part) => prompt![format!(
            "{}% LEFT: IT DOES LESS AND BREAKS SOONER UNTIL IT IS REPAIRED. LOST WITH THE SHIP.",
            part.condition.percent()
        )],
        Thing::Module(module) => {
            let effects = module_effects(module, modules, impact);
            let lost = "LOST WITH THE SHIP.";
            match effects.is_empty() {
                true => prompt![lost],
                false => prompt![effects.join(", "), ". ", lost],
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use kyper_sim::ship_stats::ModuleSpec;

    use super::*;

    #[test]
    fn everything_is_listed_once_by_kind_and_then_price() {
        let things = things_by_kind_and_price();
        let count = SubstanceKind::BY_WORTH.len()
            + ItemKind::ALL.len()
            + WeaponKind::ALL.len()
            + Module::ALL.len()
            + Valuable::ALL.len()
            + MaterialKind::BY_WORTH.len();
        assert_eq!(things.len(), count);
        for pair in things.windows(2) {
            let [before, after] =
                [pair[0], pair[1]].map(|thing| (ThingKind::of(thing), price(thing)));
            assert_ne!(pair[0], pair[1]);
            assert!(before <= after, "{pair:?}");
        }
    }

    #[test]
    fn a_module_says_what_it_changes() {
        let mut modules = ModuleConfig::default();
        modules.vectored_engine = ModuleSpec {
            forward_thrust: 10_000.0,
            reverse_thrust: 2000.0,
            lateral_thrust: 6000.0,
            ..modules.vectored_engine
        };
        modules.cargo_pod.hold_grams = 50_000;
        let effects =
            |module| module_effects(module, &modules, &ImpactConfig::default()).join(", ");
        let engine = Module::Engine(Engine::Vectored);
        assert_eq!(
            effects(engine),
            format!(
                "20 KN AHEAD, 4 KN BACK, 12 KN SIDEWAYS, DRAWS {} POWER",
                engine.power()
            )
        );
        assert_eq!(effects(Module::CargoPod), "50 KG OF HOLD");
        assert_eq!(effects(Module::Frame), "");
    }

    #[test]
    fn damaged_parts_are_listed_after_whole_ones_like_them() {
        let worn = |percent| DamagedPart {
            module: Module::CargoPod,
            condition: ConditionPercent::new(percent),
        };
        let things = things_with_damaged([worn(20), worn(70)]);
        let pod = Thing::Module(Module::CargoPod);
        let at = things.iter().position(|&thing| thing == pod).unwrap();
        let after = [worn(70), worn(20)].map(Thing::DamagedPart);
        assert_eq!(things[at + 1..][..2], after);
        assert_eq!(things.len(), things_by_kind_and_price().len() + 2);
    }
}
