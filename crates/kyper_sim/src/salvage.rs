//! Derelicts: old shipwrecks and satellites drifting through the arena, destroyed ships that
//! didn't blow up ([`crate::ship_end`]) and the ships of players who left mid-match, looted with the tractor beam: while a ship's beam holds one,
//! its hatches ([`SalvageSpot`]) open one by one, and what they hold ([`HatchContents`])
//! is there for the taking ([`crate::inventory`]).
//!
//! - A wreck is large and very heavy (a ship can only just tow it) and has 3–4 hatches; a
//!   satellite is small, easy to tow (into a shadow, say) and has one.
//! - A derelict ship ([`ShipLeftAdrift`]) keeps its hull, mass and momentum, and has a hatch for
//!   each kind of substance it carried and one for each other thing, its own parts included.
//! - All are made of solid prisms ([`DerelictPart`]) that block light and sight and cast star
//!   shadows ([`CrossSection`], [`ShadowCaster`]), can't be destroyed, and are always visible
//!   like rocks.
//! - The loot is rolled when the match starts and kept in [`DerelictLoot`], which only the
//!   authoritative instance has, so clients can't peek into a sealed hatch.
//! - Scrap and electronics lie in a hatch beside its loot, not in its place ([`Stowage`]).
//! - Salvaging ([`Salvage`]) takes a moment per hatch, during which the ship is exposed. The
//!   beam's range and line of sight are the only limits, so a ship can tow a derelict
//!   while it empties. An open hatch keeps its contents: whoever's beam holds the derelict
//!   takes what they want, and the rest stays for anyone.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use rand::{RngExt, seq::IndexedRandom};
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, ArenaPart};
use crate::asteroid::{AsteroidFieldConfig, AsteroidShape};
use crate::beam::TractorBeam;
use crate::canister::CanisterConfig;
use crate::canister_mount::{CanisterMounts, drop_mounted_canisters};
use crate::extraction_zone::ExtractionZone;
use crate::fitting::{Bow, Core, Engine, Fitting, Jets, Module};
use crate::hold::{Hold, Thing};
use crate::item::ItemKind;
use crate::light::{Exposure, LightConfig};
use crate::loadout::{Gear, Loadout};
use crate::match_loop::MatchState;
use crate::material::{MaterialKind, Materials};
use crate::megastructure::MegastructureFootprint;
use crate::mine::{Harm, Mine, hazard_spots};
use crate::part_damage::{DamagedPart, PartConditions};
use crate::pickup::{Pickup, PickupConfig};
use crate::rarity::Rarity;
use crate::rng::SimRng;
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipInactive};
use crate::ship_stats::{ModuleConfig, ShipStats};
use crate::slice::{CrossSection, ShadowCaster};
use crate::substance::SubstanceKind;
use crate::valuable::Valuable;
use crate::weapon::{WeaponKind, Weapons};
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct SalvageConfig {
    /// Derelicts placed at the start of a match. They don't come back once looted.
    pub wreck_count: usize,
    pub satellite_count: usize,
    pub wreck_density: f32,
    pub satellite_density: f32,
    /// How long (ticks) salvaging a hatch takes (64 ticks = 1 s).
    pub wreck_ticks: u32,
    pub satellite_ticks: u32,
    pub ship_ticks: u32,
    /// How many times as fast a salvage bow opens them.
    pub salvage_bow_speed: f32,
    pub wreck_loot: LootTable,
    pub satellite_loot: LootTable,
    /// What lies in each hatch beside that.
    pub wreck_materials: MaterialTable,
    pub satellite_materials: MaterialTable,
    /// A derelict ship has a hatch for each thing aboard, so many more of them than a wreck.
    pub ship_materials: MaterialTable,
}

impl Default for SalvageConfig {
    fn default() -> Self {
        Self {
            wreck_count: 4,
            satellite_count: 10,
            // About 170 t: towing it at full thrust barely gets it going.
            wreck_density: 6250.0,
            // About 630 kg, a little heavier than a ship: most of its area is thin panels.
            satellite_density: 92.5,
            // A little slower than when a ship had to hold still at the hatch: the beam
            // salvages from afar and on the move.
            wreck_ticks: 192,
            satellite_ticks: 128,
            ship_ticks: 128,
            salvage_bow_speed: 2.0,
            // One hatch in five holds a weapon, half of those a mining laser, the tool ships
            // don't start with; most weapons are to be had from rivals. About one in ten
            // holds a module, so a player who salvages a wreck per raid finds one every
            // three raids; a large core, strong jets or a double engine one hatch in 145, a
            // vectored engine, vectored jets or a fusion core one in 290. Probes, flares and
            // decoys are mostly in satellites. One hatch in 240 holds a warp beacon, one in 22
            // a relic or a data core. One in ten is empty.
            wreck_loot: LootTable {
                shield_charge: 0.21,
                repair_kit: 0.12,
                basic_probe: 0.06,
                drone_probe: 0.02,
                prospector: 0.01,
                rocket: 0.04,
                mine: 0.03,
                emp_rocket: 0.02,
                emp_mine: 0.02,
                flare: 0.03,
                smoke: 0.03,
                decoy: 0.01,
                warp_beacon: 0.006,
                substances: 0.16,
                mining_laser: 0.16,
                charge_cannon: 0.08,
                grenade_launcher: 0.05,
                ion_cannon: 0.015,
                large_engine: 0.04,
                large_core: 0.01,
                fusion_core: 0.005,
                double_engine: 0.01,
                vectored_engine: 0.005,
                strong_jets: 0.01,
                vectored_jets: 0.005,
                cargo_pod: 0.05,
                scanner_bow: 0.01,
                salvage_bow: 0.02,
                relic: 0.02,
                rare_data_core: 0.03,
                exotic_data_core: 0.012,
                legendary_data_core: 0.003,
                nothing: 0.15,
                min_substances: 6,
                max_substances: 16,
            },
            satellite_loot: LootTable {
                shield_charge: 0.3,
                repair_kit: 0.3,
                basic_probe: 0.28,
                drone_probe: 0.12,
                prospector: 0.04,
                rocket: 0.0,
                mine: 0.0,
                emp_rocket: 0.0,
                emp_mine: 0.0,
                flare: 0.14,
                smoke: 0.06,
                decoy: 0.08,
                warp_beacon: 0.0,
                substances: 0.0,
                mining_laser: 0.0,
                charge_cannon: 0.0,
                grenade_launcher: 0.0,
                ion_cannon: 0.0,
                large_engine: 0.0,
                large_core: 0.0,
                fusion_core: 0.0,
                double_engine: 0.0,
                vectored_engine: 0.0,
                strong_jets: 0.0,
                vectored_jets: 0.0,
                cargo_pod: 0.0,
                scanner_bow: 0.0,
                salvage_bow: 0.0,
                relic: 0.0,
                rare_data_core: 0.0,
                exotic_data_core: 0.0,
                legendary_data_core: 0.0,
                nothing: 0.0,
                min_substances: 0,
                max_substances: 0,
            },
            // Some five scrap and one electronics in a wreck, one electronics and half a scrap
            // in a satellite.
            wreck_materials: MaterialTable {
                scrap: MaterialOdds {
                    chance: 0.5,
                    min_units: 2,
                    max_units: 4,
                },
                electronics: MaterialOdds {
                    chance: 0.2,
                    min_units: 1,
                    max_units: 2,
                },
            },
            satellite_materials: MaterialTable {
                scrap: MaterialOdds {
                    chance: 0.3,
                    min_units: 1,
                    max_units: 2,
                },
                electronics: MaterialOdds {
                    chance: 0.6,
                    min_units: 1,
                    max_units: 3,
                },
            },
            ship_materials: MaterialTable {
                scrap: MaterialOdds {
                    chance: 0.3,
                    min_units: 1,
                    max_units: 2,
                },
                electronics: MaterialOdds {
                    chance: 0.15,
                    min_units: 1,
                    max_units: 1,
                },
            },
        }
    }
}

impl SalvageConfig {
    /// How long (ticks) a ship with `bow` takes to open a hatch of a `kind`.
    pub fn salvage_ticks(&self, kind: &DerelictKind, bow: Bow) -> u32 {
        let ticks = match kind {
            DerelictKind::Wreck => self.wreck_ticks,
            DerelictKind::Satellite => self.satellite_ticks,
            DerelictKind::Ship(_) | DerelictKind::GuardShip(_) => self.ship_ticks,
        };
        match bow {
            Bow::Salvage => (ticks as f32 / self.salvage_bow_speed.max(1e-3)).round() as u32,
            Bow::Basic | Bow::Ram | Bow::Scanner => ticks,
        }
    }

    /// What a sealed hatch of a `kind` may hold, as far as anyone can tell from outside. A
    /// derelict ship's cargo isn't rolled; a wreck's is the best guess.
    pub fn loot_table(&self, kind: &DerelictKind) -> &LootTable {
        match kind {
            DerelictKind::Wreck | DerelictKind::Ship(_) | DerelictKind::GuardShip(_) => {
                &self.wreck_loot
            }
            DerelictKind::Satellite => &self.satellite_loot,
        }
    }

    /// What lies in each hatch of a `kind` beside its loot.
    pub fn material_table(&self, kind: &DerelictKind) -> &MaterialTable {
        match kind {
            DerelictKind::Wreck => &self.wreck_materials,
            DerelictKind::Satellite => &self.satellite_materials,
            DerelictKind::Ship(_) | DerelictKind::GuardShip(_) => &self.ship_materials,
        }
    }
}

/// Relative odds of what a hatch holds. The weights don't need to add up to 1.
#[derive(Reflect, Debug, Clone)]
pub struct LootTable {
    pub shield_charge: f32,
    pub basic_probe: f32,
    pub drone_probe: f32,
    pub prospector: f32,
    pub rocket: f32,
    pub mine: f32,
    pub emp_rocket: f32,
    pub emp_mine: f32,
    pub flare: f32,
    pub smoke: f32,
    pub decoy: f32,
    pub warp_beacon: f32,
    pub repair_kit: f32,
    pub substances: f32,
    pub mining_laser: f32,
    pub charge_cannon: f32,
    pub grenade_launcher: f32,
    pub ion_cannon: f32,
    /// Modules (`docs/PLAN.md` §11.4), until crafting makes them: a ship carries them out to
    /// the stash. They are cargo, never fitted to the wreck, so they are whole.
    pub large_engine: f32,
    pub large_core: f32,
    pub fusion_core: f32,
    pub double_engine: f32,
    pub vectored_engine: f32,
    pub strong_jets: f32,
    pub vectored_jets: f32,
    pub cargo_pod: f32,
    pub scanner_bow: f32,
    pub salvage_bow: f32,
    pub relic: f32,
    pub rare_data_core: f32,
    pub exotic_data_core: f32,
    pub legendary_data_core: f32,
    pub nothing: f32,
    /// Substance units in a hatch that holds substances, both inclusive.
    pub min_substances: u32,
    pub max_substances: u32,
}

impl LootTable {
    pub fn roll(&self, rng: &mut SimRng) -> Loot {
        // Rolled whether or not the hatch holds substances, so every loot is a plain value.
        let units =
            rng.random_range(self.min_substances..=self.max_substances.max(self.min_substances));
        // All weights zero (or broken): an empty hatch.
        self.odds(units)
            .choose_weighted(&mut **rng, |&(weight, _)| weight.max(0.0))
            .map_or(Loot::Nothing, |&(_, loot)| loot)
    }

    /// Everything a hatch may hold with its weight, substances coming in `substance_units`.
    pub fn odds(&self, substance_units: u32) -> Vec<(f32, Loot)> {
        vec![
            (self.shield_charge, Loot::Item(ItemKind::ShieldCharge)),
            (self.basic_probe, Loot::Item(ItemKind::BasicProbe)),
            (self.drone_probe, Loot::Item(ItemKind::DroneProbe)),
            (self.prospector, Loot::Item(ItemKind::Prospector)),
            (self.rocket, Loot::Item(ItemKind::Rocket)),
            (self.mine, Loot::Item(ItemKind::Mine)),
            (self.emp_rocket, Loot::Item(ItemKind::EmpRocket)),
            (self.emp_mine, Loot::Item(ItemKind::EmpMine)),
            (self.flare, Loot::Item(ItemKind::Flare)),
            (self.smoke, Loot::Item(ItemKind::Smoke)),
            (self.decoy, Loot::Item(ItemKind::Decoy)),
            (self.warp_beacon, Loot::Item(ItemKind::WarpBeacon)),
            (self.repair_kit, Loot::Item(ItemKind::RepairKit)),
            (
                self.substances,
                Loot::Substances {
                    kind: SubstanceKind::Halcene,
                    units: substance_units,
                },
            ),
            (self.mining_laser, Loot::Weapon(WeaponKind::MiningLaser)),
            (self.charge_cannon, Loot::Weapon(WeaponKind::ChargeCannon)),
            (
                self.grenade_launcher,
                Loot::Weapon(WeaponKind::GrenadeLauncher),
            ),
            (self.ion_cannon, Loot::Weapon(WeaponKind::IonCannon)),
            (
                self.large_engine,
                Loot::Module(Module::Engine(Engine::Large)),
            ),
            (self.large_core, Loot::Module(Module::Core(Core::Large))),
            (
                self.double_engine,
                Loot::Module(Module::Engine(Engine::Double)),
            ),
            (
                self.vectored_engine,
                Loot::Module(Module::Engine(Engine::Vectored)),
            ),
            (self.strong_jets, Loot::Module(Module::Jets(Jets::Strong))),
            (self.fusion_core, Loot::Module(Module::Core(Core::Fusion))),
            (
                self.vectored_jets,
                Loot::Module(Module::Jets(Jets::Vectored)),
            ),
            (self.cargo_pod, Loot::Module(Module::CargoPod)),
            (self.scanner_bow, Loot::Module(Module::Bow(Bow::Scanner))),
            (self.salvage_bow, Loot::Module(Module::Bow(Bow::Salvage))),
            (self.relic, Loot::Valuable(Valuable::Relic)),
            (
                self.rare_data_core,
                Loot::Valuable(Valuable::DataCore(Rarity::Rare)),
            ),
            (
                self.exotic_data_core,
                Loot::Valuable(Valuable::DataCore(Rarity::Exotic)),
            ),
            (
                self.legendary_data_core,
                Loot::Valuable(Valuable::DataCore(Rarity::Legendary)),
            ),
            (self.nothing, Loot::Nothing),
        ]
    }
}

/// How much scrap and electronics a hatch holds beside its loot, each rolled on its own.
#[derive(Reflect, Debug, Clone)]
pub struct MaterialTable {
    pub scrap: MaterialOdds,
    pub electronics: MaterialOdds,
}

/// The odds of one material in a hatch.
#[derive(Reflect, Debug, Clone, Copy)]
pub struct MaterialOdds {
    /// That there is any (0..=1).
    pub chance: f32,
    /// How many there are then, both inclusive.
    pub min_units: u32,
    pub max_units: u32,
}

impl MaterialTable {
    /// The materials a hatch may hold, each with its odds.
    pub fn odds(&self) -> [(MaterialKind, MaterialOdds); 2] {
        [
            (MaterialKind::Scrap, self.scrap),
            (MaterialKind::Electronics, self.electronics),
        ]
    }

    pub fn roll(&self, rng: &mut SimRng) -> Materials {
        let mut materials = Materials::NONE;
        for (kind, odds) in self.odds() {
            if rng.random_bool(f64::from(odds.chance.clamp(0.0, 1.0))) {
                let units = rng.random_range(odds.min_units..=odds.max_units.max(odds.min_units));
                materials.add(Materials::of(kind, units));
            }
        }
        materials
    }
}

/// All a hatch holds.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stowage {
    pub loot: Loot,
    /// Beside the loot, whatever that is.
    pub materials: Materials,
}

impl Stowage {
    pub const EMPTY: Stowage = Stowage {
        loot: Loot::Nothing,
        materials: Materials::NONE,
    };

    pub fn is_empty(&self) -> bool {
        *self == Self::EMPTY
    }

    /// The rarest class of what is in it; `None` if that is nothing.
    pub fn rarity(&self) -> Option<Rarity> {
        let materials = self.materials.kinds();
        let materials = materials.map(|(kind, _)| Thing::Material(kind).rarity());
        self.loot.rarity().into_iter().chain(materials).max()
    }
}

/// Only that, without materials.
impl From<Loot> for Stowage {
    fn from(loot: Loot) -> Self {
        Self {
            loot,
            materials: Materials::NONE,
        }
    }
}

/// What a ship takes out of a hatch at a time.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum HatchPart {
    Loot,
    Material(MaterialKind),
}

/// What a hatch holds, apart from materials.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Loot {
    Nothing,
    Item(ItemKind),
    Weapon(WeaponKind),
    /// A whole one, which is all that is rolled ([`LootTable`]).
    Module(Module),
    /// Out of a derelict ship.
    DamagedPart(DamagedPart),
    Valuable(Valuable),
    Substances {
        kind: SubstanceKind,
        units: u32,
    },
}

impl Loot {
    /// The pickup it makes, if there is anything.
    pub fn pickup(self) -> Option<Pickup> {
        match self {
            Loot::Nothing => None,
            Loot::Item(kind) => Some(Pickup::Item(kind)),
            Loot::Weapon(kind) => Some(Pickup::Weapon(kind)),
            Loot::Module(module) => Some(Pickup::Module(module)),
            Loot::DamagedPart(part) => Some(Pickup::DamagedPart(part)),
            Loot::Valuable(kind) => Some(Pickup::Valuable(kind)),
            Loot::Substances { kind, units } => Some(Pickup::Substances { kind, units }),
        }
    }

    /// The thing it is, unless it is substances or nothing.
    pub fn thing(self) -> Option<Thing> {
        match self {
            Loot::Nothing | Loot::Substances { .. } => None,
            Loot::Item(kind) => Some(Thing::Item(kind)),
            Loot::Weapon(kind) => Some(Thing::Weapon(kind)),
            Loot::Module(module) => Some(Thing::Module(module)),
            Loot::DamagedPart(part) => Some(Thing::DamagedPart(part)),
            Loot::Valuable(kind) => Some(Thing::Valuable(kind)),
        }
    }

    /// The class of what is in the hatch, substances too; `None` if that is nothing.
    pub fn rarity(self) -> Option<Rarity> {
        match self {
            Loot::Substances { kind, .. } => Some(Thing::Substance(kind).rarity()),
            Loot::Nothing
            | Loot::Item(_)
            | Loot::Weapon(_)
            | Loot::Module(_)
            | Loot::DamagedPart(_)
            | Loot::Valuable(_) => self.thing().map(Thing::rarity),
        }
    }
}

#[derive(Reflect, Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DerelictKind {
    Wreck,
    Satellite,
    /// A player's or an AI ship as it was fitted, destroyed or left mid-match
    /// ([`AbandonShip`]).
    Ship(Fitting),
    /// One of the Guards' ships, which have a hull of their own over the same modules.
    GuardShip(Fitting),
}

/// Hull of a wreck: an old freighter with a broken back, nose towards `+Y`.
/// Counter-clockwise.
const WRECK_OUTLINE: [Vec2; 10] = [
    Vec2::new(0.40, 5.50),
    Vec2::new(-0.40, 5.50),
    Vec2::new(-1.50, 3.50),
    Vec2::new(-1.60, -2.40),
    Vec2::new(-1.36, -3.60),
    Vec2::new(-0.85, -5.10),
    Vec2::new(-0.20, -5.10),
    Vec2::new(1.20, -2.80),
    Vec2::new(1.62, -0.20),
    Vec2::new(1.50, 3.50),
];
/// The wreck's hatches: on both sides of its cargo pod, behind the canopy and on the stern.
const WRECK_HATCHES: [Vec2; 4] = [
    Vec2::new(-0.85, 0.69),
    Vec2::new(0.85, 0.69),
    Vec2::new(0.00, 4.10),
    Vec2::new(-0.32, -3.45),
];
const SATELLITE_OUTLINE: [Vec2; 6] = [
    Vec2::new(0.0, 1.0),
    Vec2::new(-0.85, 0.5),
    Vec2::new(-0.85, -0.5),
    Vec2::new(0.0, -1.0),
    Vec2::new(0.85, -0.5),
    Vec2::new(0.85, 0.5),
];
/// The satellite's solar wings: the left one lost its rear tip, the right one snapped, and
/// what is left of its second panel hangs on, bent forward.
const SATELLITE_LEFT_WING: [Vec2; 7] = [
    Vec2::new(-0.85, 0.11),
    Vec2::new(-1.23, 0.57),
    Vec2::new(-3.39, 0.57),
    Vec2::new(-3.39, -0.06),
    Vec2::new(-2.96, -0.57),
    Vec2::new(-1.23, -0.57),
    Vec2::new(-0.85, -0.11),
];
const SATELLITE_RIGHT_WING: [Vec2; 6] = [
    Vec2::new(0.85, -0.11),
    Vec2::new(1.23, -0.57),
    Vec2::new(1.945, -0.57),
    Vec2::new(1.945, 0.57),
    Vec2::new(1.23, 0.57),
    Vec2::new(0.85, 0.11),
];
const SATELLITE_SNAPPED_WING: [Vec2; 5] = [
    Vec2::new(1.935, 0.560),
    Vec2::new(2.414, -0.446),
    Vec2::new(2.722, -0.302),
    Vec2::new(2.773, 0.582),
    Vec2::new(2.525, 0.830),
];
/// Vertical extent (m) of the wings: they lie in the plane, thin, but not quite flat.
const SATELLITE_WING_HEIGHT: f32 = 0.25;
/// The snapped panel's broken end is bent up.
const SATELLITE_SNAPPED_WING_HEIGHT: f32 = 0.34;
const SATELLITE_HATCHES: [Vec2; 1] = [Vec2::new(0.0, 0.7)];

/// A solid piece of a derelict: a vertical prism, centred on the plane.
#[derive(Debug, Clone, PartialEq)]
pub struct DerelictPart {
    /// Convex, in the derelict's local space, counter-clockwise.
    pub outline: Vec<Vec2>,
    /// Vertical extent (m).
    pub height: f32,
}

impl DerelictKind {
    /// The solid pieces it is made of: what ships hit, and what blocks light and sight.
    pub fn parts(&self, modules: &ModuleConfig) -> Vec<DerelictPart> {
        let part = |outline: &[Vec2], height| DerelictPart {
            outline: outline.to_vec(),
            height,
        };
        match self {
            DerelictKind::Wreck => vec![part(&WRECK_OUTLINE, self.height())],
            DerelictKind::Satellite => vec![
                part(&SATELLITE_OUTLINE, self.height()),
                part(&SATELLITE_LEFT_WING, SATELLITE_WING_HEIGHT),
                part(&SATELLITE_RIGHT_WING, SATELLITE_WING_HEIGHT),
                part(&SATELLITE_SNAPPED_WING, SATELLITE_SNAPPED_WING_HEIGHT),
            ],
            DerelictKind::Ship(fitting) | DerelictKind::GuardShip(fitting) => {
                ShipStats::new(fitting, modules)
                    .part_outlines(modules)
                    .map(|outline| part(&outline, self.height()))
                    .collect()
            }
        }
    }

    /// Where the hatches can be, in local space. A derelict ship's are taken in order, as
    /// many as there are things in it: one in the middle of each spine module, then one on
    /// either side of each, and round again from the first if it carried more.
    pub fn hatches(&self, modules: &ModuleConfig) -> Vec<Vec2> {
        match self {
            DerelictKind::Wreck => WRECK_HATCHES.to_vec(),
            DerelictKind::Satellite => SATELLITE_HATCHES.to_vec(),
            DerelictKind::Ship(fitting) | DerelictKind::GuardShip(fitting) => {
                let stats = ShipStats::new(fitting, modules);
                let spine: Vec<_> = stats
                    .modules
                    .iter()
                    .filter(|placed| !matches!(placed.module, Module::Engine(_)))
                    .collect();
                let middles = spine.iter().map(|placed| placed.centre);
                let sides = spine.iter().flat_map(|placed| {
                    let across = Vec2::X * placed.size.x * SHIP_HATCH_SPREAD;
                    [placed.centre - across, placed.centre + across]
                });
                middles.chain(sides).collect()
            }
        }
    }

    /// Vertical extent (m) of its body, at the hatches.
    pub fn height(&self) -> f32 {
        match self {
            DerelictKind::Wreck => 4.0,
            DerelictKind::Satellite => 1.2,
            DerelictKind::Ship(_) | DerelictKind::GuardShip(_) => 0.6,
        }
    }

    /// Distance from the centre to the farthest point of its parts.
    pub fn bounding_radius(&self, modules: &ModuleConfig) -> f32 {
        self.parts(modules)
            .iter()
            .flat_map(|part| &part.outline)
            .map(|vertex| vertex.length())
            .fold(0.0, f32::max)
    }
}

/// How far a derelict ship's side hatches sit off its spine, as a share of each module's
/// width.
const SHIP_HATCH_SPREAD: f32 = 0.3;

/// A shipwreck or satellite with hatches to salvage. Has no `Health`: it can't be destroyed.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Derelict {
    pub kind: DerelictKind,
    pub spots: Vec<SalvageSpot>,
}

impl Derelict {
    /// World position of a spot, given the body's pose.
    pub fn spot_position(&self, spot: usize, position: &Position, rotation: &Rotation) -> Vec2 {
        position.0 + *rotation * self.spots[spot].offset
    }

    pub fn has_sealed_spots(&self) -> bool {
        self.spots
            .iter()
            .any(|spot| spot.state == SpotState::Sealed)
    }

    /// The sealed spot closest to `point`.
    pub fn nearest_sealed_spot(
        &self,
        point: Vec2,
        position: &Position,
        rotation: &Rotation,
    ) -> Option<usize> {
        (0..self.spots.len())
            .filter(|&spot| self.spots[spot].state == SpotState::Sealed)
            .min_by(|&a, &b| {
                let distance = |spot| self.spot_position(spot, position, rotation).distance(point);
                distance(a).total_cmp(&distance(b))
            })
    }
}

/// A hatch on a derelict.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SalvageSpot {
    /// Position in the body's local space.
    pub offset: Vec2,
    pub state: SpotState,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpotState {
    /// Still closed; its contents are unknown to players.
    Sealed,
    /// Opened: what it still holds is in [`HatchContents`].
    Open,
}

/// The rolled contents of a derelict's sealed spots, by index into [`Derelict::spots`].
/// Only the authoritative instance has this (it isn't replicated), so the loot stays
/// hidden; opening a spot moves its loot into [`HatchContents`].
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
pub struct DerelictLoot(pub Vec<Stowage>);

/// What a derelict's open spots still hold, by index into [`Derelict::spots`]: `None` while
/// nobody has searched one, [`Stowage::EMPTY`] once it is empty. Replicated: an open hatch's
/// contents are there for anyone to see and take. Only the authoritative instance changes
/// it.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct HatchContents(pub Vec<Option<Stowage>>);

impl HatchContents {
    /// What the open spot `spot` holds; [`Stowage::EMPTY`] if anything else.
    pub fn of(&self, spot: usize) -> Stowage {
        self.revealed(spot).unwrap_or(Stowage::EMPTY)
    }

    /// Whether anything is, or may be, left: a spot nobody has searched, or something in an
    /// open one.
    pub fn may_hold_loot(&self) -> bool {
        self.0
            .iter()
            .any(|stowage| *stowage != Some(Stowage::EMPTY))
    }

    /// What the spot `spot` holds, or `None` while that isn't known.
    pub fn revealed(&self, spot: usize) -> Option<Stowage> {
        self.0.get(spot).copied().flatten()
    }
}

/// Whether a ship's beam is salvaging a derelict, and which hatch.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
pub enum Salvage {
    #[default]
    Idle,
    /// Salvaging spot `spot` of the derelict `body`; it opens at `done_tick`.
    Working {
        body: Entity,
        spot: usize,
        done_tick: u64,
    },
}

impl Salvage {
    /// The derelict and spot being worked on.
    pub fn hatch(&self) -> Option<(Entity, usize)> {
        match *self {
            Salvage::Idle => None,
            Salvage::Working { body, spot, .. } => Some((body, spot)),
        }
    }
}

impl MapEntities for Salvage {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match self {
            Salvage::Working { body, .. } => *body = mapper.get_mapped(*body),
            Salvage::Idle => {}
        }
    }
}

/// A ship finished salvaging a spot. The authoritative instance shows what it holds.
#[derive(Message, Debug, Clone, Copy)]
pub(crate) struct Salvaged {
    pub body: Entity,
    pub spot: usize,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<SalvageConfig>()
        .register_type::<Derelict>()
        .register_type::<DerelictLoot>()
        .register_type::<HatchContents>()
        .register_type::<Salvage>()
        .init_resource::<SalvageConfig>()
        .add_message::<Salvaged>()
        .add_observer(abandon_ship.run_if(is_authoritative))
        .add_systems(
            FixedUpdate,
            (salvage, reveal_hatch_contents.run_if(is_authoritative))
                .chain()
                .in_set(SimSet::Beams)
                .after(crate::beam::mark_thrown),
        );
}

/// Physics and light blocking of a derelict, all derived from its kind. Network clients
/// add this to replicated derelicts.
pub fn derelict_physics(
    kind: &DerelictKind,
    config: &SalvageConfig,
    modules: &ModuleConfig,
) -> impl Bundle + use<> {
    let parts = kind.parts(modules);
    let section = CrossSection::of_convex_parts(parts.iter().map(|part| part.outline.as_slice()));
    let density = match kind {
        DerelictKind::Wreck => config.wreck_density,
        DerelictKind::Satellite => config.satellite_density,
        // As heavy as the ship was with an empty hold.
        DerelictKind::Ship(fitting) | DerelictKind::GuardShip(fitting) => {
            ShipStats::new(fitting, modules).mass / section.area().max(1e-6)
        }
    };
    (
        RigidBody::Dynamic,
        section.collider().unwrap_or_else(|| Collider::circle(1.0)),
        ColliderDensity(density),
        section,
        ShadowCaster::union(
            parts
                .iter()
                .map(|part| ShadowCaster::prism(&part.outline, part.height)),
        ),
    )
}

/// A derelict with `loot` behind its hatches, one each, in the order of
/// [`DerelictKind::hatches`].
fn derelict_bundle_with_loot(
    config: &SalvageConfig,
    modules: &ModuleConfig,
    kind: DerelictKind,
    hatches: Vec<Vec2>,
    loot: Vec<Stowage>,
    position: Vec2,
    rotation: f32,
) -> impl Bundle + use<> {
    let spots = hatches
        .into_iter()
        .map(|offset| SalvageSpot {
            offset,
            state: SpotState::Sealed,
        })
        .collect();
    let name = match kind {
        DerelictKind::Wreck => "Wreck",
        DerelictKind::Satellite => "Satellite",
        DerelictKind::Ship(_) | DerelictKind::GuardShip(_) => "DerelictShip",
    };
    let physics = derelict_physics(&kind, config, modules);
    let contents = HatchContents(vec![None; loot.len()]);
    (
        Name::new(name),
        Derelict { kind, spots },
        DerelictLoot(loot),
        contents,
        physics,
        Position(position),
        Rotation::radians(rotation),
        Transform::from_translation(position.extend(0.0))
            .with_rotation(Quat::from_rotation_z(rotation)),
    )
}

/// A derelict with freshly rolled loot behind each hatch. Wrecks get 3 or 4 of their
/// hatches. A derelict ship only holds what it carried ([`ShipLeftAdrift`]), so it gets none.
pub fn derelict_bundle(
    rng: &mut SimRng,
    config: &SalvageConfig,
    modules: &ModuleConfig,
    kind: DerelictKind,
    position: Vec2,
    rotation: f32,
) -> impl Bundle + use<> {
    let mut hatches = kind.hatches(modules);
    let materials = config.material_table(&kind);
    let table = match kind {
        DerelictKind::Wreck => {
            if rng.random_bool(0.5) {
                hatches.remove(rng.random_range(0..hatches.len()));
            }
            Some(&config.wreck_loot)
        }
        DerelictKind::Satellite => Some(&config.satellite_loot),
        DerelictKind::Ship(_) | DerelictKind::GuardShip(_) => None,
    };
    let loot = match table {
        Some(table) => hatches
            .iter()
            .map(|_| Stowage {
                loot: table.roll(rng),
                materials: materials.roll(rng),
            })
            .collect(),
        None => {
            hatches.clear();
            Vec::new()
        }
    };
    derelict_bundle_with_loot(config, modules, kind, hatches, loot, position, rotation)
}

/// A player left mid-match (they quit, dropped or were kicked): their ship becomes a
/// derelict that drifts on, and whatever it carried (cargo, items, weapons, modules) and its
/// own modules are behind its hatches for anyone to salvage. The canisters on its mounts come off
/// loose. A ship that is out (destroyed, aboard or extracted) leaves nothing behind.
/// Authoritative.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct AbandonShip {
    pub entity: Entity,
}

fn abandon_ship(
    trigger: On<AbandonShip>,
    mut rng: ResMut<SimRng>,
    config: Res<SalvageConfig>,
    modules: Res<ModuleConfig>,
    canister_config: Res<CanisterConfig>,
    pickup_config: Res<PickupConfig>,
    mut ships: Query<
        (
            (&Fitting, &ShipStats),
            &Position,
            &Rotation,
            &LinearVelocity,
            &AngularVelocity,
            (&mut Hold, &mut CanisterMounts),
            &mut Weapons,
            (&Loadout, &PartConditions),
            Has<ShipInactive>,
        ),
        With<Ship>,
    >,
    mut commands: Commands,
) {
    let ship = trigger.entity;
    let Ok((
        (fitting, stats),
        position,
        rotation,
        velocity,
        spin,
        (mut hold, mut mounts),
        mut weapons,
        (loadout, conditions),
        inactive,
    )) = ships.get_mut(ship)
    else {
        return;
    };
    commands.entity(ship).despawn();
    if inactive {
        return;
    }
    drop_mounted_canisters(
        &mut commands,
        &mut rng,
        &canister_config,
        &pickup_config,
        &mut mounts,
        stats,
        Isometry2d::new(position.0, Rot2::from(*rotation)),
        velocity.0,
    );
    // Its hold, its fitted weapon and its own modules stay aboard, for whoever salvages it,
    // but not the free ship's cannon.
    let gear = loadout.strip(&mut hold, &mut weapons, conditions);
    let ship = ShipLeftAdrift {
        kind: DerelictKind::Ship(fitting.clone()),
        gear,
        conditions: conditions.clone(),
        position: *position,
        rotation: *rotation,
        velocity: *velocity,
        spin: *spin,
    };
    spawn_derelict_ship(&mut commands, &mut rng, &config, &modules, ship);
}

/// A ship nobody flies any more, to go on as a derelict.
pub(crate) struct ShipLeftAdrift {
    /// [`DerelictKind::Ship`] or [`DerelictKind::GuardShip`].
    pub kind: DerelictKind,
    /// What is aboard.
    pub gear: Gear,
    pub conditions: PartConditions,
    pub position: Position,
    pub rotation: Rotation,
    pub velocity: LinearVelocity,
    pub spin: AngularVelocity,
}

/// The derelict that drifts on where `ship` was, all its gear behind its hatches with some scrap
/// and electronics of its own. One that carried nothing has no hatch, so none of those either:
/// the free ship is worth nothing. Its parts show the condition they are in.
pub(crate) fn spawn_derelict_ship<'a>(
    commands: &'a mut Commands,
    rng: &mut SimRng,
    config: &SalvageConfig,
    modules: &ModuleConfig,
    ship: ShipLeftAdrift,
) -> EntityCommands<'a> {
    let materials = config.material_table(&ship.kind);
    let loot: Vec<Stowage> = ship
        .gear
        .entries()
        .map(|(thing, count)| match thing {
            Thing::Item(kind) => Loot::Item(kind).into(),
            Thing::Weapon(kind) => Loot::Weapon(kind).into(),
            Thing::Module(module) => Loot::Module(module).into(),
            Thing::DamagedPart(part) => Loot::DamagedPart(part).into(),
            Thing::Valuable(kind) => Loot::Valuable(kind).into(),
            Thing::Material(kind) => Stowage {
                materials: Materials::of(kind, count),
                ..Stowage::EMPTY
            },
            Thing::Substance(kind) => Loot::Substances { kind, units: count }.into(),
        })
        .map(|mut stowage: Stowage| {
            stowage.materials.add(materials.roll(rng));
            stowage
        })
        .collect();
    // A hold full of small things has more of them than the ship has places for hatches.
    let places = ship.kind.hatches(modules);
    let hatches = places.into_iter().cycle().take(loot.len()).collect();
    let derelict = derelict_bundle_with_loot(
        config,
        modules,
        ship.kind,
        hatches,
        loot,
        ship.position.0,
        ship.rotation.as_radians(),
    );
    commands.spawn((derelict, ship.conditions, ship.velocity, ship.spin))
}

/// Wrecks, then satellites, at random spots in the arena (a few so lie in the open ring, a
/// reason to go out there), clear of rocks, the spawn area,
/// the hazards and each other. Authoritative; runs when a match starts, after the hazards.
pub(crate) fn scatter_derelicts(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<SalvageConfig>,
    modules: Res<ModuleConfig>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    asteroids: Query<(&Position, &AsteroidShape)>,
    footprint: Res<MegastructureFootprint>,
    zones: Query<&ExtractionZone>,
    hazards: Query<&Position, Or<(With<Mine>, With<Seeker>)>>,
) {
    let mut taken: Vec<Vec2> = hazards.iter().map(|position| position.0).collect();
    for (kind, count) in [
        (DerelictKind::Wreck, config.wreck_count),
        (DerelictKind::Satellite, config.satellite_count),
    ] {
        let radius = kind.bounding_radius(&modules);
        let spots = hazard_spots(
            &mut rng,
            &arena,
            ArenaPart::Whole,
            &field,
            &asteroids,
            &footprint,
            &zones,
            Harm::Harmless,
            &taken,
            count,
            radius,
            radius + 8.0,
        );
        for spot in spots {
            let rotation = rng.random_range(0.0..TAU);
            let derelict =
                derelict_bundle(&mut rng, &config, &modules, kind.clone(), spot, rotation);
            let drift = Vec2::from_angle(rng.random_range(0.0..TAU)) * rng.random_range(0.0..0.4);
            let spin = rng.random_range(-0.05..0.05);
            commands.spawn((derelict, LinearVelocity(drift), AngularVelocity(spin)));
            taken.push(spot);
        }
    }
}

/// A beam opens a derelict's sealed hatches one after the other, in the order the inventory
/// lists them.
/// Releasing the beam, a snap or a blocked line of sight stops it, and the hatch in progress
/// starts over. A hatch another ship is working on is left to it. Runs on network clients
/// too (the state is predicted); only the authoritative instance reveals what a hatch holds.
pub(crate) fn salvage(
    tick: Res<SimTick>,
    config: Res<SalvageConfig>,
    light: Res<LightConfig>,
    mut salvaged: MessageWriter<Salvaged>,
    mut ships: Query<
        (
            &TractorBeam,
            &Fitting,
            &mut Salvage,
            &mut Exposure,
            Has<ShipInactive>,
        ),
        With<Ship>,
    >,
    mut derelicts: Query<&mut Derelict>,
) {
    // Hatches being worked, so a second beam on the same derelict goes for another one.
    let mut claimed: Vec<(Entity, usize)> = ships
        .iter()
        .filter_map(|(.., salvage, _, _)| salvage.hatch())
        .collect();
    for (beam, fitting, mut salvage, mut exposure, inactive) in &mut ships {
        let attached = match *beam {
            TractorBeam::Attached { target, .. } if !inactive => Some(target),
            TractorBeam::Idle
            | TractorBeam::Searching { .. }
            | TractorBeam::Attached { .. }
            | TractorBeam::Broken => None,
        };
        let Some((body, mut derelict)) =
            attached.and_then(|target| Some((target, derelicts.get_mut(target).ok()?)))
        else {
            claimed.retain(|&hatch| Some(hatch) != salvage.hatch());
            salvage.set_if_neq(Salvage::Idle);
            continue;
        };

        let mut next = match *salvage {
            Salvage::Working {
                body: working,
                spot,
                done_tick,
            } if working == body
                && derelict
                    .spots
                    .get(spot)
                    .is_some_and(|s| s.state == SpotState::Sealed) =>
            {
                if tick.0 >= done_tick {
                    derelict.spots[spot].state = SpotState::Open;
                    salvaged.write(Salvaged { body, spot });
                    Salvage::Idle
                } else {
                    *salvage
                }
            }
            Salvage::Working { .. } | Salvage::Idle => Salvage::Idle,
        };
        claimed.retain(|&hatch| Some(hatch) != salvage.hatch());
        if next == Salvage::Idle {
            let spot = (0..derelict.spots.len()).find(|&spot| {
                derelict.spots[spot].state == SpotState::Sealed && !claimed.contains(&(body, spot))
            });
            if let Some(spot) = spot {
                next = Salvage::Working {
                    body,
                    spot,
                    done_tick: tick.0
                        + config.salvage_ticks(&derelict.kind, fitting.spine().bow) as u64,
                };
            }
        }
        claimed.extend(next.hatch());
        salvage.set_if_neq(next);
        if next.hatch().is_some() {
            // Cutting a hatch open is loud.
            exposure.until_tick = exposure
                .until_tick
                .max(tick.0 + light.exposure_ticks as u64);
        }
    }
}

/// An opened spot's loot comes out of hiding: it moves into [`HatchContents`], where it
/// stays until someone takes it.
pub(crate) fn reveal_hatch_contents(
    mut salvaged: MessageReader<Salvaged>,
    mut derelicts: Query<(&mut DerelictLoot, &mut HatchContents)>,
) {
    for event in salvaged.read() {
        let Ok((mut loot, mut contents)) = derelicts.get_mut(event.body) else {
            continue;
        };
        let Some(sealed) = loot.0.get_mut(event.spot) else {
            continue;
        };
        let revealed = std::mem::replace(sealed, Stowage::EMPTY);
        if let Some(open) = contents.0.get_mut(event.spot) {
            *open = Some(revealed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The satellite is as solid as it looks: its wings hide and stop things, the gaps
    /// between them and the body don't.
    #[test]
    fn satellite_wings_are_solid_and_the_gaps_beside_them_open() {
        let modules = ModuleConfig::default();
        let parts = DerelictKind::Satellite.parts(&modules);
        let section =
            CrossSection::of_convex_parts(parts.iter().map(|part| part.outline.as_slice()));
        let collider = section.collider().unwrap();
        for (point, solid) in [
            (Vec2::ZERO, true),
            (Vec2::new(-3.0, 0.3), true),
            (Vec2::new(1.5, 0.0), true),
            (Vec2::new(2.5, 0.3), true),
            (Vec2::new(-1.0, 0.7), false),
            (Vec2::new(1.0, -0.6), false),
            (Vec2::new(2.1, -0.4), false),
            (Vec2::new(-3.3, -0.5), false),
        ] {
            assert_eq!(section.contains(point), solid, "section at {point}");
            assert_eq!(
                collider.contains_point(Vec2::ZERO, 0.0, point),
                solid,
                "collider at {point}"
            );
        }
        // The low star shades far behind the body, but only a little way behind a thin wing.
        let caster = ShadowCaster::union(
            parts
                .iter()
                .map(|part| ShadowCaster::prism(&part.outline, part.height)),
        );
        let star = (Vec2::Y * 0.12f32.cos()).extend(0.12f32.sin());
        for (point, shaded) in [
            (Vec2::new(0.0, -4.0), true),
            (Vec2::new(-2.0, -1.0), true),
            (Vec2::new(-2.0, -4.0), false),
        ] {
            assert_eq!(caster.shades(point, star), shaded, "shadow at {point}");
        }
    }

    #[test]
    fn hatches_hold_loot_at_its_odds() {
        let config = SalvageConfig::default();
        let mut rng = SimRng::from_seed(7);
        let rolls = 20_000;
        for table in [&config.wreck_loot, &config.satellite_loot] {
            let odds = table.odds(1);
            let total: f32 = odds.iter().map(|(weight, _)| weight).sum();
            let rolled: Vec<Loot> = (0..rolls)
                .map(|_| match table.roll(&mut rng) {
                    Loot::Substances { kind, .. } => Loot::Substances { kind, units: 1 },
                    loot => loot,
                })
                .collect();
            for (weight, loot) in odds {
                let count = rolled.iter().filter(|&&other| other == loot).count();
                let (share, expected) = (count as f32 / rolls as f32, weight / total);
                assert!(
                    (share - expected).abs() < 0.015 && (count == 0 || weight > 0.0),
                    "{loot:?}: {share} of {expected}"
                );
            }
        }
    }

    /// Satellites never hold a weapon or a module, and no wreck holds the free ship's cannon
    /// or a damaged part.
    #[test]
    fn hatches_hold_only_loot_that_belongs_there() {
        let config = SalvageConfig::default();
        let possible = |table: &LootTable| {
            let odds = table.odds(1).into_iter();
            odds.filter(|(weight, _)| *weight > 0.0)
                .map(|(_, loot)| loot)
                .collect::<Vec<_>>()
        };
        for loot in possible(&config.satellite_loot) {
            assert!(
                matches!(
                    loot,
                    Loot::Item(_) | Loot::Substances { .. } | Loot::Nothing
                ),
                "{loot:?}"
            );
        }
        for loot in possible(&config.wreck_loot) {
            assert!(
                !matches!(
                    loot,
                    Loot::Weapon(Loadout::FREE_WEAPON) | Loot::DamagedPart(_)
                ),
                "{loot:?}"
            );
        }
    }

    /// Balance (`docs/PLAN.md` §6.7): a player opens some five wreck hatches a match (one or
    /// two wrecks of 3–4), so finds a relic or a data core in every fifth match.
    #[test]
    fn a_valuable_turns_up_in_every_fifth_match() {
        let odds = SalvageConfig::default().wreck_loot.odds(1);
        let total: f32 = odds.iter().map(|(weight, _)| weight).sum();
        let valuables = odds
            .iter()
            .filter(|(_, loot)| matches!(loot, Loot::Valuable(_)));
        let share = valuables.map(|(weight, _)| weight).sum::<f32>() / total;
        let matches_per_valuable = 1.0 / (1.0 - (1.0 - share).powi(5));
        assert!(
            (4.0..=6.0).contains(&matches_per_valuable),
            "a valuable in {matches_per_valuable} matches"
        );
    }
}
