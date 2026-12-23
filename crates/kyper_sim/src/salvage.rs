//! Derelicts: old shipwrecks and satellites drifting through the arena, and the ships of
//! players who left mid-match, looted with the tractor beam: while a ship's beam holds one,
//! its hatches ([`SalvageSpot`]) open one by one, and what they hold ([`HatchContents`])
//! is there for the taking ([`crate::inventory`]).
//!
//! - A wreck is large and very heavy (a ship can only just tow it) and has 3–4 hatches; a
//!   satellite is small, easy to tow (into a shadow, say) and has one.
//! - A derelict ship ([`AbandonShip`]) keeps its hull and mass, and has a hatch for its cargo
//!   and one for each item and found weapon it carried.
//! - Both are solid prisms that block light and sight and cast star shadows
//!   ([`CrossSection`], [`ShadowCaster`]), can't be destroyed, and are always visible like rocks.
//! - The loot is rolled when the match starts and kept in [`DerelictLoot`], which only the
//!   authoritative instance has, so clients can't peek into a sealed hatch.
//! - Salvaging ([`Salvage`]) takes a moment per hatch, during which the ship is exposed. The
//!   beam's range and line of sight are the only limits, so a ship can tow a derelict
//!   while it empties. An open hatch keeps its contents: whoever's beam holds the derelict
//!   takes what they want, and the rest stays for anyone.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use rand::{RngExt, seq::IndexedRandom};
use serde::{Deserialize, Serialize};

use crate::arena::ArenaConfig;
use crate::asteroid::{AsteroidFieldConfig, AsteroidShape};
use crate::beam::TractorBeam;
use crate::crystal::CrystalKind;
use crate::extraction_zone::ExtractionZone;
use crate::fitting::{Core, Engine, Fitting, Jets, Module};
use crate::geometry::polygon_area;
use crate::hold::{Hold, Thing};
use crate::item::ItemKind;
use crate::light::{Exposure, LightConfig};
use crate::loadout::Loadout;
use crate::match_loop::MatchState;
use crate::megastructure::MegastructureFootprint;
use crate::mine::{Harm, Mine, hazard_spots};
use crate::part_damage::{DamagedPart, PartConditions};
use crate::pickup::Pickup;
use crate::rng::SimRng;
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipInactive};
use crate::ship_stats::{ModuleConfig, ShipStats};
use crate::slice::{CrossSection, ShadowCaster};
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
    pub wreck_loot: LootTable,
    pub satellite_loot: LootTable,
}

impl Default for SalvageConfig {
    fn default() -> Self {
        Self {
            wreck_count: 5,
            satellite_count: 10,
            // About 650 kg: towing it at full thrust barely gets it going.
            wreck_density: 25.0,
            // About 3 kg, a little heavier than a ship.
            satellite_density: 1.0,
            // A little slower than when a ship had to hold still at the hatch: the beam
            // salvages from afar and on the move.
            wreck_ticks: 192,
            satellite_ticks: 128,
            ship_ticks: 128,
            // Two hatches in five hold a weapon: one in five a mining laser, the tool ships
            // don't start with. About one in ten holds a module, so a player who
            // salvages a wreck or two per raid finds one every two or three raids; a large
            // core, strong jets or a double engine one hatch in a hundred, a vectored engine, vectored jets
            // or a fusion core one in 200. Probes, flares and decoys are mostly in
            // satellites.
            wreck_loot: LootTable {
                shield_charge: 0.21,
                repair_kit: 0.12,
                basic_probe: 0.06,
                drone_probe: 0.02,
                rocket: 0.04,
                mine: 0.03,
                emp_rocket: 0.02,
                emp_mine: 0.02,
                flare: 0.03,
                smoke: 0.03,
                decoy: 0.01,
                crystals: 0.16,
                mining_laser: 0.20,
                charge_cannon: 0.14,
                grenade_launcher: 0.07,
                large_engine: 0.04,
                large_core: 0.01,
                fusion_core: 0.005,
                double_engine: 0.01,
                vectored_engine: 0.005,
                strong_jets: 0.01,
                vectored_jets: 0.005,
                cargo_pod: 0.05,
                nothing: 0.01,
                min_crystals: 6,
                max_crystals: 16,
            },
            satellite_loot: LootTable {
                shield_charge: 0.3,
                repair_kit: 0.3,
                basic_probe: 0.28,
                drone_probe: 0.12,
                rocket: 0.0,
                mine: 0.0,
                emp_rocket: 0.0,
                emp_mine: 0.0,
                flare: 0.14,
                smoke: 0.06,
                decoy: 0.08,
                crystals: 0.0,
                mining_laser: 0.0,
                charge_cannon: 0.0,
                grenade_launcher: 0.0,
                large_engine: 0.0,
                large_core: 0.0,
                fusion_core: 0.0,
                double_engine: 0.0,
                vectored_engine: 0.0,
                strong_jets: 0.0,
                vectored_jets: 0.0,
                cargo_pod: 0.0,
                nothing: 0.0,
                min_crystals: 0,
                max_crystals: 0,
            },
        }
    }
}

impl SalvageConfig {
    pub fn salvage_ticks(&self, kind: &DerelictKind) -> u32 {
        match kind {
            DerelictKind::Wreck => self.wreck_ticks,
            DerelictKind::Satellite => self.satellite_ticks,
            DerelictKind::Ship(_) => self.ship_ticks,
        }
    }

    /// What a sealed hatch of a `kind` may hold, as far as anyone can tell from outside. An
    /// abandoned ship's cargo isn't rolled; a wreck's is the best guess.
    pub fn loot_table(&self, kind: &DerelictKind) -> &LootTable {
        match kind {
            DerelictKind::Wreck | DerelictKind::Ship(_) => &self.wreck_loot,
            DerelictKind::Satellite => &self.satellite_loot,
        }
    }
}

/// Relative odds of what a hatch holds. The weights don't need to add up to 1.
#[derive(Reflect, Debug, Clone)]
pub struct LootTable {
    pub shield_charge: f32,
    pub basic_probe: f32,
    pub drone_probe: f32,
    pub rocket: f32,
    pub mine: f32,
    pub emp_rocket: f32,
    pub emp_mine: f32,
    pub flare: f32,
    pub smoke: f32,
    pub decoy: f32,
    pub repair_kit: f32,
    pub crystals: f32,
    pub mining_laser: f32,
    pub charge_cannon: f32,
    pub grenade_launcher: f32,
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
    pub nothing: f32,
    /// Crystal units in a hatch that holds crystals, both inclusive.
    pub min_crystals: u32,
    pub max_crystals: u32,
}

impl LootTable {
    pub fn roll(&self, rng: &mut SimRng) -> Loot {
        // Rolled whether or not the hatch holds crystals, so every loot is a plain value.
        let units = rng.random_range(self.min_crystals..=self.max_crystals.max(self.min_crystals));
        // All weights zero (or broken): an empty hatch.
        self.odds(units)
            .choose_weighted(&mut **rng, |&(weight, _)| weight.max(0.0))
            .map_or(Loot::Nothing, |&(_, loot)| loot)
    }

    /// Everything a hatch may hold with its weight, crystals coming in `crystal_units`.
    pub fn odds(&self, crystal_units: u32) -> Vec<(f32, Loot)> {
        vec![
            (self.shield_charge, Loot::Item(ItemKind::ShieldCharge)),
            (self.basic_probe, Loot::Item(ItemKind::BasicProbe)),
            (self.drone_probe, Loot::Item(ItemKind::DroneProbe)),
            (self.rocket, Loot::Item(ItemKind::Rocket)),
            (self.mine, Loot::Item(ItemKind::Mine)),
            (self.emp_rocket, Loot::Item(ItemKind::EmpRocket)),
            (self.emp_mine, Loot::Item(ItemKind::EmpMine)),
            (self.flare, Loot::Item(ItemKind::Flare)),
            (self.smoke, Loot::Item(ItemKind::Smoke)),
            (self.decoy, Loot::Item(ItemKind::Decoy)),
            (self.repair_kit, Loot::Item(ItemKind::RepairKit)),
            (
                self.crystals,
                Loot::Crystals {
                    kind: CrystalKind::Rare,
                    units: crystal_units,
                },
            ),
            (self.mining_laser, Loot::Weapon(WeaponKind::MiningLaser)),
            (self.charge_cannon, Loot::Weapon(WeaponKind::ChargeCannon)),
            (
                self.grenade_launcher,
                Loot::Weapon(WeaponKind::GrenadeLauncher),
            ),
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
            (self.nothing, Loot::Nothing),
        ]
    }
}

/// What a hatch holds.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Loot {
    Nothing,
    Item(ItemKind),
    Weapon(WeaponKind),
    /// A whole one, which is all that is rolled ([`LootTable`]).
    Module(Module),
    /// Out of a derelict ship.
    DamagedPart(DamagedPart),
    Crystals {
        kind: CrystalKind,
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
            Loot::Crystals { kind, units } => Some(Pickup::Crystals { kind, units }),
        }
    }

    /// The thing it is, unless it is crystals or nothing.
    pub fn thing(self) -> Option<Thing> {
        match self {
            Loot::Nothing | Loot::Crystals { .. } => None,
            Loot::Item(kind) => Some(Thing::Item(kind)),
            Loot::Weapon(kind) => Some(Thing::Weapon(kind)),
            Loot::Module(module) => Some(Thing::Module(module)),
            Loot::DamagedPart(part) => Some(Thing::DamagedPart(part)),
        }
    }
}

#[derive(Reflect, Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DerelictKind {
    Wreck,
    Satellite,
    /// The ship of a player who left mid-match ([`AbandonShip`]), as it was fitted.
    Ship(Fitting),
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
const SATELLITE_HATCHES: [Vec2; 1] = [Vec2::new(0.0, 0.7)];
impl DerelictKind {
    /// Convex outline in local space, counter-clockwise.
    pub fn outline(&self, modules: &ModuleConfig) -> Vec<Vec2> {
        match self {
            DerelictKind::Wreck => WRECK_OUTLINE.to_vec(),
            DerelictKind::Satellite => SATELLITE_OUTLINE.to_vec(),
            DerelictKind::Ship(fitting) => ShipStats::new(fitting, modules).outline(modules),
        }
    }

    /// Where the hatches can be, in local space. A derelict ship's are taken in order, as
    /// many as there are things in it: one in the middle of each spine module, then one on
    /// either side of each.
    pub fn hatches(&self, modules: &ModuleConfig) -> Vec<Vec2> {
        match self {
            DerelictKind::Wreck => WRECK_HATCHES.to_vec(),
            DerelictKind::Satellite => SATELLITE_HATCHES.to_vec(),
            DerelictKind::Ship(fitting) => {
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

    /// Vertical extent (m), for shadows and the mesh.
    pub fn height(&self) -> f32 {
        match self {
            DerelictKind::Wreck => 4.0,
            DerelictKind::Satellite => 1.2,
            DerelictKind::Ship(_) => 0.6,
        }
    }

    /// Distance from the centre to the farthest point of the outline.
    pub fn bounding_radius(&self, modules: &ModuleConfig) -> f32 {
        self.outline(modules)
            .iter()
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
pub struct DerelictLoot(pub Vec<Loot>);

/// What a derelict's open spots still hold, by index into [`Derelict::spots`]: `None` while
/// nobody has searched one, [`Loot::Nothing`] once it is empty. Replicated: an open hatch's
/// contents are there for anyone to see and take. Only the authoritative instance changes
/// it.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct HatchContents(pub Vec<Option<Loot>>);

impl HatchContents {
    /// What the open spot `spot` holds; [`Loot::Nothing`] if anything else.
    pub fn of(&self, spot: usize) -> Loot {
        self.revealed(spot).unwrap_or(Loot::Nothing)
    }

    /// Whether anything is, or may be, left: a spot nobody has searched, or something in an
    /// open one.
    pub fn may_hold_loot(&self) -> bool {
        self.0.iter().any(|loot| *loot != Some(Loot::Nothing))
    }

    /// What the spot `spot` holds, or `None` while that isn't known.
    pub fn revealed(&self, spot: usize) -> Option<Loot> {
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
    let outline = kind.outline(modules);
    let hull = || Collider::convex_hull(&outline).unwrap_or_else(|| Collider::circle(1.0));
    let (collider, density) = match kind {
        DerelictKind::Wreck => (hull(), config.wreck_density),
        DerelictKind::Satellite => (hull(), config.satellite_density),
        // Its modules, as heavy as the ship was with an empty hold.
        DerelictKind::Ship(fitting) => {
            let stats = ShipStats::new(fitting, modules);
            let area: f32 = stats
                .part_outlines(modules)
                .map(|outline| polygon_area(&outline))
                .sum();
            (stats.collider(modules), stats.mass / area.max(1e-6))
        }
    };
    (
        RigidBody::Dynamic,
        collider,
        ColliderDensity(density),
        CrossSection::convex(&outline),
        ShadowCaster::prism(&outline, kind.height()),
    )
}

/// A derelict with `loot` behind its hatches, one each, in the order of
/// [`DerelictKind::hatches`].
fn derelict_bundle_with_loot(
    config: &SalvageConfig,
    modules: &ModuleConfig,
    kind: DerelictKind,
    hatches: Vec<Vec2>,
    loot: Vec<Loot>,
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
        DerelictKind::Ship(_) => "DerelictShip",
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
/// hatches. A derelict ship only holds what it carried ([`AbandonShip`]), so it gets none.
pub fn derelict_bundle(
    rng: &mut SimRng,
    config: &SalvageConfig,
    modules: &ModuleConfig,
    kind: DerelictKind,
    position: Vec2,
    rotation: f32,
) -> impl Bundle + use<> {
    let mut hatches = kind.hatches(modules);
    let table = match kind {
        DerelictKind::Wreck => {
            if rng.random_bool(0.5) {
                hatches.remove(rng.random_range(0..hatches.len()));
            }
            Some(&config.wreck_loot)
        }
        DerelictKind::Satellite => Some(&config.satellite_loot),
        DerelictKind::Ship(_) => None,
    };
    let loot = match table {
        Some(table) => hatches.iter().map(|_| table.roll(rng)).collect(),
        None => {
            hatches.clear();
            Vec::new()
        }
    };
    derelict_bundle_with_loot(config, modules, kind, hatches, loot, position, rotation)
}

/// A player left mid-match (they quit, dropped or were kicked): their ship becomes a
/// derelict that drifts on, and whatever it carried (cargo, items, weapons, modules) and its
/// own modules are behind its hatches for anyone to salvage. A ship that is out (destroyed, aboard or extracted)
/// leaves nothing behind. Authoritative.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct AbandonShip {
    pub entity: Entity,
}

fn abandon_ship(
    trigger: On<AbandonShip>,
    config: Res<SalvageConfig>,
    modules: Res<ModuleConfig>,
    ships: Query<
        (
            &Fitting,
            &Position,
            &Rotation,
            &LinearVelocity,
            &AngularVelocity,
            &Hold,
            &Weapons,
            (&Loadout, &PartConditions),
            Has<ShipInactive>,
        ),
        With<Ship>,
    >,
    mut commands: Commands,
) {
    let ship = trigger.entity;
    let Ok((
        fitting,
        position,
        rotation,
        velocity,
        spin,
        hold,
        weapons,
        (loadout, conditions),
        inactive,
    )) = ships.get(ship)
    else {
        return;
    };
    commands.entity(ship).despawn();
    if inactive {
        return;
    }
    // Its hold, its fitted weapon and its own modules stay aboard, for whoever salvages it,
    // but not the free ship's cannon.
    let mut gear = hold.gear();
    gear.weapons.insert(0, weapons.fitted());
    gear.append(loadout.fitting.gear_left(conditions));
    loadout.leave_out_free_cannon(&mut gear);
    let loot: Vec<Loot> = gear
        .entries()
        .map(|(thing, count)| match thing {
            Thing::Item(kind) => Loot::Item(kind),
            Thing::Weapon(kind) => Loot::Weapon(kind),
            Thing::Module(module) => Loot::Module(module),
            Thing::DamagedPart(part) => Loot::DamagedPart(part),
            Thing::Crystal(kind) => Loot::Crystals { kind, units: count },
        })
        .collect();
    let kind = DerelictKind::Ship(fitting.clone());
    let mut hatches = kind.hatches(&modules);
    hatches.truncate(loot.len());
    let derelict = derelict_bundle_with_loot(
        &config,
        &modules,
        kind,
        hatches,
        loot,
        position.0,
        rotation.as_radians(),
    );
    commands.spawn((derelict, *velocity, *spin));
}

/// Wrecks, then satellites, at random spots in the field, clear of rocks, the spawn area,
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
    mut ships: Query<(&TractorBeam, &mut Salvage, &mut Exposure, Has<ShipInactive>), With<Ship>>,
    mut derelicts: Query<&mut Derelict>,
) {
    // Hatches being worked, so a second beam on the same derelict goes for another one.
    let mut claimed: Vec<(Entity, usize)> = ships
        .iter()
        .filter_map(|(.., salvage, _, _)| salvage.hatch())
        .collect();
    for (beam, mut salvage, mut exposure, inactive) in &mut ships {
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
                    done_tick: tick.0 + config.salvage_ticks(&derelict.kind) as u64,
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
        let revealed = std::mem::replace(sealed, Loot::Nothing);
        if let Some(open) = contents.0.get_mut(event.spot) {
            *open = Some(revealed);
        }
    }
}
