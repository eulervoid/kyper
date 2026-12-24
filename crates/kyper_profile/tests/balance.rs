//! What 15 minutes bring in, by what a player does with them (`docs/PLAN.md` §12.1), worked out
//! from the game's own rates, prices, recipes and odds. What it can't know are the [`Player`]'s
//! habits: estimates, to be corrected by playing.
//!
//! `cargo test --workspace what_a_match_pays -- --nocapture` prints the table.

use kyper_profile::{
    Cost, FabricatorKind, FabricatorLevel, Source, fabricator_cost, is_for_sale, price, sell_price,
    source,
};
use kyper_sim::ai::{StartingGearOdds, Temperament};
use kyper_sim::canister::CanisterConfig;
use kyper_sim::drill::DrillConfig;
use kyper_sim::fitting::{Bow, Module};
use kyper_sim::guards::GuardConfig;
use kyper_sim::hold::{HoldConfig, Thing};
use kyper_sim::item::ItemKind;
use kyper_sim::match_loop::MatchSettings;
use kyper_sim::material::MaterialKind;
use kyper_sim::rarity::Rarity;
use kyper_sim::rig::{RigConfig, RigKind};
use kyper_sim::rng::SimRng;
use kyper_sim::salvage::{Loot, LootTable, MaterialTable, SalvageConfig};
use kyper_sim::ship_end::ShipEndConfig;
use kyper_sim::substance::{DepositKind, SubstanceConfig, SubstanceKind};
use kyper_sim::synthesizer::SynthesizerConfig;
use kyper_sim::valuable::Valuable;
use kyper_sim::weapon::WeaponKind;

/// What a player who knows the game gets done, on the free ship: estimates.
struct Player {
    /// To the first rock or wreck, and from the last one out with a transport.
    way_there_secs: f64,
    way_out_secs: f64,
    /// Share of the time between that the drill or beam works; the rest goes to flying, looking
    /// round, hiding and fighting.
    busy: f64,
    /// Until a rig stands and drills, and until a synthesizer has its first ingredients.
    set_up_secs: f64,
    synthesizer_start_secs: f64,
    /// Share of what machines push out that the owner carries out: alone, and with a
    /// depot or a synthesizer that gathers it.
    fetched_by_hand: f64,
    fetched_from_berths: f64,
    /// Share of the wrecks and satellites it gets to before the others do.
    derelicts: f64,
    /// Drone cores taken from the seekers, sentries, grapplers and nests it shoots down on the way.
    drone_cores: f64,
    /// Rivals destroyed, and Guard squads of the Search stage.
    kills: f64,
    guard_squads: f64,
    /// Share of the ships it brings down that it leaves derelict, by finishing them carefully.
    left_derelict: f64,
    /// What is left of a derelict's modules: some are broken, the others damaged.
    modules_left: f64,
    /// Credits of substances and loot a rival has aboard.
    rivals_cargo: f64,
    /// Repair kits, shield charges and rockets a hunter uses up.
    ammunition: f64,
}

const PLAYER: Player = Player {
    way_there_secs: 45.0,
    way_out_secs: 60.0,
    busy: 0.6,
    set_up_secs: 60.0,
    synthesizer_start_secs: 150.0,
    fetched_by_hand: 0.7,
    fetched_from_berths: 0.85,
    derelicts: 0.3,
    drone_cores: 1.0,
    kills: 1.5,
    guard_squads: 0.5,
    left_derelict: 0.75,
    modules_left: 0.55,
    rivals_cargo: 70.0,
    ammunition: 60.0,
};

/// One way to spend a match.
struct Way {
    name: &'static str,
    /// What is brought out, sold: the substances, and the things the trader has and hasn't.
    substances: f64,
    things: Things,
    /// The chance to get out with it.
    out: f64,
    /// What it takes to have what it risks again: gone if the ship is.
    at_risk: f64,
    /// Used up either way.
    used_up: f64,
}

#[derive(Default, Clone, Copy)]
struct Things {
    /// The trader has them too.
    for_sale: f64,
    /// Credits alone don't buy them.
    not_for_sale: f64,
}

impl Things {
    fn of(thing: Thing, count: f64) -> Self {
        let worth = sell_price(thing) as f64 * count;
        if is_for_sale(thing) {
            Self {
                for_sale: worth,
                not_for_sale: 0.0,
            }
        } else {
            Self {
                for_sale: 0.0,
                not_for_sale: worth,
            }
        }
    }

    fn times(self, factor: f64) -> Self {
        Self {
            for_sale: self.for_sale * factor,
            not_for_sale: self.not_for_sale * factor,
        }
    }

    fn total(self) -> f64 {
        self.for_sale + self.not_for_sale
    }
}

impl std::ops::Add for Things {
    type Output = Self;

    fn add(self, other: Self) -> Self {
        Self {
            for_sale: self.for_sale + other.for_sale,
            not_for_sale: self.not_for_sale + other.not_for_sale,
        }
    }
}

impl std::iter::Sum for Things {
    fn sum<I: Iterator<Item = Self>>(things: I) -> Self {
        things.fold(Self::default(), std::ops::Add::add)
    }
}

impl Way {
    fn brought_out(&self) -> f64 {
        self.substances + self.things.total()
    }

    /// On average, lost ships included.
    fn pays(&self) -> f64 {
        self.out * self.brought_out() - (1.0 - self.out) * self.at_risk - self.used_up
    }
}

/// What it takes to have `thing` again: made, if it can be.
fn replacement(thing: Thing) -> f64 {
    match source(thing) {
        Source::Made(recipe) => cost_worth(&recipe.cost),
        Source::Bought | Source::FoundOnly => price(thing) as f64,
    }
}

fn cost_worth(cost: &Cost) -> f64 {
    let gear = cost.gear();
    let worth = |(thing, count)| sell_price(thing) * u64::from(count);
    (cost.credits + gear.entries().map(worth).sum::<u64>()) as f64
}

fn replacements(items: &[(ItemKind, u32)]) -> f64 {
    items
        .iter()
        .map(|&(kind, count)| replacement(Thing::Item(kind)) * f64::from(count))
        .sum()
}

/// From the start of the work until a careful player leaves, ahead of the Lockdown.
fn work_secs() -> f64 {
    let length = MatchSettings::default().duration.as_secs_f64();
    let lockdown = f64::from(GuardConfig::default().lockdown_from) * length;
    lockdown - PLAYER.way_there_secs - PLAYER.way_out_secs
}

/// Credits a second a ship's drill makes on an ordinary rock of `kind`.
fn drill_pay(kind: DepositKind) -> f64 {
    let fed = SubstanceConfig::default().drills_fed;
    let (poorest, richest) = (f64::from(*fed.start()), f64::from(*fed.end()));
    // The mean over the rocks of what one drill gets: a richer rock than it needs is no use.
    let steps = 1000;
    let share: f64 = (0..steps)
        .map(|step| poorest + (richest - poorest) * (f64::from(step) + 0.5) / f64::from(steps))
        .map(|fed| fed.min(1.0))
        .sum::<f64>()
        / f64::from(steps);
    share * f64::from(DrillConfig::default().rate(kind)) * f64::from(kind.credits())
}

/// Credits a second a mining rig makes on a rock of `kind` that yields enough, say a motherlode.
fn rig_pay(kind: DepositKind) -> f64 {
    let rate = RigConfig::default().rate(RigKind::Mining, kind, &DrillConfig::default());
    f64::from(rate) * f64::from(kind.credits())
}

/// 3 or 4 of them.
const HATCHES_PER_WRECK: f64 = 3.5;

/// The free ship's hold.
const HOLD_GRAMS: u32 = 480_000;

/// What a hold full of `kind` sells for.
fn full_hold(kind: DepositKind) -> f64 {
    let units = HOLD_GRAMS / HoldConfig::default().substance_grams;
    f64::from(units) * f64::from(kind.credits())
}

fn hatch(loot: &LootTable, materials: &MaterialTable) -> Things {
    let units = (loot.min_substances + loot.max_substances) / 2;
    let odds = loot.odds(units);
    let all: f64 = odds.iter().map(|(weight, _)| f64::from(*weight)).sum();
    let loot = odds.into_iter().map(|(weight, loot)| {
        let share = f64::from(weight) / all;
        match loot {
            Loot::Nothing => Things::default(),
            Loot::Item(kind) => Things::of(Thing::Item(kind), share),
            Loot::Weapon(kind) => Things::of(Thing::Weapon(kind), share),
            Loot::Module(module) => Things::of(Thing::Module(module), share),
            Loot::DamagedPart(part) => Things::of(Thing::DamagedPart(part), share),
            Loot::Valuable(kind) => Things::of(Thing::Valuable(kind), share),
            Loot::Substances { kind, units } => {
                Things::of(Thing::Substance(kind), share * f64::from(units))
            }
        }
    });
    let materials = materials.odds().into_iter().map(|(kind, odds)| {
        let units = f64::from(odds.min_units + odds.max_units) / 2.0;
        Things::of(Thing::Material(kind), f64::from(odds.chance) * units)
    });
    loot.chain(materials).sum()
}

/// What an AI ship on its first run has with it: modules, and weapons and items.
fn rivals_gear() -> (Things, Things) {
    const TEMPERAMENTS: [Temperament; 4] = [
        Temperament::Miner,
        Temperament::Scavenger,
        Temperament::Hunter,
        Temperament::Ghost,
    ];
    const ROLLS: u32 = 1000;
    let mut rng = SimRng::from_seed(1);
    let (mut modules, mut rest) = (Things::default(), Things::default());
    let share = 1.0 / f64::from(ROLLS * TEMPERAMENTS.len() as u32);
    for temperament in TEMPERAMENTS {
        let odds = StartingGearOdds::default().suited_to(temperament);
        for _ in 0..ROLLS {
            for module in odds.roll_fitting(&mut rng).spine().modules() {
                modules = modules + Things::of(Thing::Module(module), share);
            }
            let weapon = odds.roll_weapon(&mut rng);
            rest = rest + Things::of(Thing::Weapon(weapon), share);
            if weapon != WeaponKind::Cannon {
                rest = rest + Things::of(Thing::Weapon(WeaponKind::Cannon), share);
            }
            for item in odds.roll_items(temperament, &mut rng) {
                rest = rest + Things::of(Thing::Item(item), share);
            }
        }
    }
    (modules, rest)
}

fn guard_squad() -> Things {
    let config = GuardConfig::default();
    let stage = &config.search;
    let ships = (stage.squad_size.start() + stage.squad_size.end()) as f64 / 2.0;
    let cores = [
        (stage.data_core.rare, Rarity::Rare),
        (stage.data_core.exotic, Rarity::Exotic),
        (stage.data_core.legendary, Rarity::Legendary),
    ]
    .into_iter()
    .map(|(chance, class)| {
        Things::of(
            Thing::Valuable(Valuable::DataCore(class)),
            f64::from(chance),
        )
    })
    .sum::<Things>();
    let scrap = Thing::Material(MaterialKind::Scrap);
    let substances = Thing::Substance(SubstanceKind::Brack);
    (cores
        + Things::of(scrap, f64::from(config.drop_scrap))
        + Things::of(substances, f64::from(config.drop_substances)))
    .times(ships)
}

/// Credits of at most `substances` of `kind` that the free ship gets out with these machines packed
/// up in its hold: what fits beside them, in the canisters on its two mounts and in one in tow.
fn carried(substances: f64, kind: DepositKind, machines: &[(ItemKind, u32)]) -> f64 {
    const CANISTERS: u32 = 3;
    let config = HoldConfig::default();
    let packed: u32 = machines
        .iter()
        .map(|&(item, count)| config.grams(Thing::Item(item)) * count)
        .sum();
    let hold = HOLD_GRAMS.saturating_sub(packed) / config.substance_grams;
    let units = hold + CANISTERS * CanisterConfig::default().capacity;
    substances.min(f64::from(units) * f64::from(kind.credits()))
}

/// Credits a second a synthesizer makes with `rigs` mining rigs to feed it, shared between Brack
/// and Halcene rocks as the recipe needs them.
fn synthesizer_pay(rigs: f64) -> f64 {
    let config = SynthesizerConfig::default();
    let recipe = config.recipes[0];
    let rig_secs: f64 = [DepositKind::Brack, DepositKind::Halcene]
        .into_iter()
        .map(|kind| {
            let rate = RigConfig::default().rate(RigKind::Mining, kind, &DrillConfig::default());
            f64::from(recipe.ingredients.units_of(kind.substance())) / f64::from(rate)
        })
        .sum();
    let secs = (rig_secs / rigs).max(f64::from(recipe.ticks) / 64.0);
    f64::from(recipe.product.credits()) / secs
}

fn ways() -> [Way; 7] {
    let work = work_secs();
    let kind = DepositKind::Halcene;
    let own_drill = (work * PLAYER.busy * drill_pay(kind)).min(full_hold(kind));
    let one_rig = (work - PLAYER.set_up_secs) * rig_pay(kind);

    let salvage = SalvageConfig::default();
    let wreck = hatch(&salvage.wreck_loot, &salvage.wreck_materials).times(HATCHES_PER_WRECK);
    let satellite = hatch(&salvage.satellite_loot, &salvage.satellite_materials);

    let fused = (work - PLAYER.synthesizer_start_secs) * synthesizer_pay(3.0);
    let depot_operation = [(ItemKind::MiningRig, 2), (ItemKind::CanisterDepot, 1)];
    let synthesizer_operation = [
        (ItemKind::MiningRig, 3),
        (ItemKind::CanisterDepot, 1),
        (ItemKind::Synthesizer, 1),
    ];

    // A blown-up ship leaves a share of everything.
    let survival = f64::from(ShipEndConfig::default().survival_chance);
    let left = PLAYER.left_derelict + (1.0 - PLAYER.left_derelict) * survival;
    let (modules, rest) = rivals_gear();
    let kill = (modules.times(PLAYER.modules_left) + rest).times(left);
    let hunters_gear = replacement(Thing::Weapon(WeaponKind::ChargeCannon))
        + replacement(Thing::Module(Module::Bow(Bow::Ram)));

    [
        Way {
            name: "drilling, a hold of Brack and out",
            substances: full_hold(DepositKind::Brack),
            things: Things::default(),
            out: 0.85,
            at_risk: 0.0,
            used_up: 0.0,
        },
        Way {
            name: "drilling Halcene until the Lockdown",
            substances: own_drill,
            things: Things::default(),
            out: 0.75,
            at_risk: 0.0,
            used_up: 0.0,
        },
        Way {
            name: "and a mining rig",
            substances: own_drill + PLAYER.fetched_by_hand * one_rig,
            things: Things::default(),
            out: 0.7,
            at_risk: replacements(&[(ItemKind::MiningRig, 1)]),
            used_up: 0.0,
        },
        Way {
            name: "operation: 2 rigs, depot",
            substances: carried(
                own_drill + PLAYER.fetched_from_berths * 2.0 * one_rig,
                kind,
                &depot_operation,
            ),
            things: Things::default(),
            out: 0.65,
            at_risk: replacements(&depot_operation),
            used_up: 0.0,
        },
        Way {
            name: "operation: 3 rigs, depot, synthesizer",
            substances: own_drill + PLAYER.fetched_from_berths * fused,
            things: Things::default(),
            out: 0.65,
            at_risk: replacements(&synthesizer_operation),
            used_up: 0.0,
        },
        Way {
            name: "hunting",
            substances: PLAYER.kills * PLAYER.rivals_cargo * left,
            things: kill.times(PLAYER.kills) + guard_squad().times(PLAYER.guard_squads * left),
            out: 0.65,
            at_risk: hunters_gear,
            used_up: PLAYER.ammunition,
        },
        Way {
            name: "salvaging",
            substances: 0.0,
            things: (wreck.times(salvage.wreck_count as f64)
                + satellite.times(salvage.satellite_count as f64))
            .times(PLAYER.derelicts),
            out: 0.75,
            at_risk: 0.0,
            used_up: 0.0,
        },
    ]
}

#[test]
fn what_a_match_pays() {
    let ways = ways();
    println!(
        "{:<40}{:>8}{:>8}{:>10}{:>7}{:>8}{:>8}{:>8}",
        "", "substances", "things", "not sold", "out", "at risk", "used up", "pays"
    );
    for way in &ways {
        println!(
            "{:<40}{:>8.0}{:>8.0}{:>10.0}{:>6.0}%{:>8.0}{:>8.0}{:>8.0}",
            way.name,
            way.substances,
            way.things.total(),
            way.things.not_for_sale,
            way.out * 100.0,
            way.at_risk,
            way.used_up,
            way.pays()
        );
    }
    let [brack, drilling, rig, depot, synthesizer, hunting, salvaging] =
        ways.each_ref().map(Way::pays);

    // Steady progress for a simple miner: the more is set up, the more it pays.
    assert!(brack > 100.0);
    assert!(drilling > 2.0 * brack && rig > drilling);
    for operation in [depot, synthesizer] {
        assert!(operation > rig);
        let ahead = operation / hunting;
        assert!(
            (1.0..1.3).contains(&ahead),
            "{ahead} times what hunting pays"
        );
    }
    assert!(hunting > salvaging && hunting > drilling);
    // It pays in what credits alone don't buy.
    let loot = &ways[5];
    assert!(loot.things.not_for_sale > 0.5 * loot.brought_out());
}

/// A new player owns nothing but the free ship: how soon that changes, and how far a lost ship
/// throws them back.
#[test]
fn a_new_player_gets_somewhere() {
    let ways = ways();
    let [brack, drilling, ..] = &ways;

    // The first match pays for a part or weapon of their own, even a short one.
    let laser = Thing::Weapon(WeaponKind::MiningLaser);
    assert!(is_for_sale(laser) && brack.substances >= price(laser) as f64);

    // Three good ones, spent half at the drill and half on a wreck and a satellite, pay for
    // any of the fabricators as the first one, fewer than two don't.
    let salvage = SalvageConfig::default();
    let salvaged = |kind: MaterialKind| {
        let of = |table: &MaterialTable| -> f64 {
            let odds = table.odds().into_iter().filter(|(other, _)| *other == kind);
            odds.map(|(_, odds)| {
                f64::from(odds.chance) * f64::from(odds.min_units + odds.max_units) / 2.0
            })
            .sum()
        };
        HATCHES_PER_WRECK * of(&salvage.wreck_materials) + of(&salvage.satellite_materials)
    };
    let units = |kind: MaterialKind| match kind {
        MaterialKind::Scrap | MaterialKind::Electronics => salvaged(kind),
        MaterialKind::DroneCore => PLAYER.drone_cores,
    };
    for kind in FabricatorKind::ALL {
        let cost = fabricator_cost(kind, FabricatorLevel::One);
        // Drilling brings the credits and the substance, each kind about as much worth a second.
        let drilled = cost.credits as f64 + f64::from(cost.substances.credits());
        let matches = cost
            .materials
            .kinds()
            .map(|(material, needed)| f64::from(needed) / units(material))
            .chain([drilled / (drilling.substances / 2.0)])
            .fold(0.0, f64::max);
        println!("{kind:?} as the first fabricator takes {matches:.1} good matches");
        assert!((2.0..=3.2).contains(&matches), "{kind:?}: {matches}");
    }

    // Losing the ship with all that was aboard costs less than a match brings in, but for an
    // operation, which costs a few.
    for way in &ways {
        println!(
            "{}: a loss costs {:.1} matches at the drill",
            way.name,
            way.at_risk / drilling.pays()
        );
    }
    let [_, _, rig, depot, synthesizer, hunting, _] = &ways;
    assert!(rig.at_risk < drilling.pays() && hunting.at_risk < drilling.pays());
    assert!(depot.at_risk < 2.0 * drilling.pays());
    assert!(synthesizer.at_risk < 4.0 * drilling.pays());
}
