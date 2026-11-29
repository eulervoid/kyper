//! Derelicts: old shipwrecks and satellites drifting through the arena, looted by holding
//! the deploy button next to one of their hatches ([`SalvageSpot`]).
//!
//! - A wreck is large and very heavy (a ship can only just tow it) and has 3–4 hatches; a
//!   satellite is small, easy to tow (into a shadow, say) and has one.
//! - Both are solid [`Occluder`]s, can't be destroyed, and are always visible like rocks.
//! - The loot is rolled when the match starts and kept in [`DerelictLoot`], which only the
//!   authoritative instance has, so clients can't peek into a sealed hatch.
//! - Salvaging ([`Salvage`]) takes a moment, during which the ship must stay close and
//!   slow, and is exposed. On completion the hatch's contents drift out towards the ship
//!   as ordinary pickups anyone can grab.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::arena::ArenaConfig;
use crate::asteroid::{AsteroidFieldConfig, AsteroidShape};
use crate::crystal::{CrystalConfig, Spill, spawn_crystal_pickups};
use crate::input::ShipInput;
use crate::item::ItemKind;
use crate::weapon::WeaponKind;
use crate::light::{Exposure, LightConfig, Occluder};
use crate::match_loop::MatchState;
use crate::mine::{Mine, hazard_spots};
use crate::pickup::{PickupConfig, Thing, spawn_thing_pickup};
use crate::rng::SimRng;
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipInactive};
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct SalvageConfig {
    /// Derelicts placed at the start of a match. They don't come back once looted.
    pub wreck_count: usize,
    pub satellite_count: usize,
    pub wreck_density: f32,
    pub satellite_density: f32,
    /// How close (m) a ship's centre must be to a hatch to salvage it.
    pub range: f32,
    /// Salvaging stops if the ship moves faster than this (m/s) relative to the hatch.
    pub max_relative_speed: f32,
    /// How long (ticks) salvaging a hatch takes (64 ticks = 1 s).
    pub wreck_ticks: u32,
    pub satellite_ticks: u32,
    pub wreck_loot: LootTable,
    pub satellite_loot: LootTable,
}

impl Default for SalvageConfig {
    fn default() -> Self {
        Self {
            wreck_count: 5,
            satellite_count: 10,
            // About 650 kg: towing it at full thrust barely gets it going.
            wreck_density: 20.0,
            // About 3 kg, a little heavier than a ship.
            satellite_density: 1.0,
            range: 3.0,
            max_relative_speed: 2.0,
            wreck_ticks: 128,
            satellite_ticks: 96,
            wreck_loot: LootTable {
                shield_charge: 0.36,
                repair_kit: 0.22,
                crystals: 0.27,
                charge_cannon: 0.10,
                nothing: 0.05,
                min_crystals: 3,
                max_crystals: 8,
            },
            satellite_loot: LootTable {
                shield_charge: 0.5,
                repair_kit: 0.5,
                crystals: 0.0,
                charge_cannon: 0.0,
                nothing: 0.0,
                min_crystals: 0,
                max_crystals: 0,
            },
        }
    }
}

impl SalvageConfig {
    pub fn density(&self, kind: DerelictKind) -> f32 {
        match kind {
            DerelictKind::Wreck => self.wreck_density,
            DerelictKind::Satellite => self.satellite_density,
        }
    }

    pub fn salvage_ticks(&self, kind: DerelictKind) -> u32 {
        match kind {
            DerelictKind::Wreck => self.wreck_ticks,
            DerelictKind::Satellite => self.satellite_ticks,
        }
    }

    pub fn loot_table(&self, kind: DerelictKind) -> &LootTable {
        match kind {
            DerelictKind::Wreck => &self.wreck_loot,
            DerelictKind::Satellite => &self.satellite_loot,
        }
    }
}

/// Relative odds of what a hatch holds. The weights don't need to add up to 1.
#[derive(Reflect, Debug, Clone)]
pub struct LootTable {
    pub shield_charge: f32,
    pub repair_kit: f32,
    pub crystals: f32,
    pub charge_cannon: f32,
    pub nothing: f32,
    /// Crystal units in a hatch that holds crystals, both inclusive.
    pub min_crystals: u32,
    pub max_crystals: u32,
}

impl LootTable {
    pub fn roll(&self, rng: &mut SimRng) -> Loot {
        let weights =
            [self.shield_charge, self.repair_kit, self.crystals, self.charge_cannon, self.nothing].map(|w| w.max(0.0));
        let total: f32 = weights.iter().sum();
        if total <= 0.0 {
            return Loot::Nothing;
        }
        let mut pick = rng.random_range(0.0..total);
        let mut chosen = weights.len() - 1;
        for (index, weight) in weights.into_iter().enumerate() {
            if pick < weight {
                chosen = index;
                break;
            }
            pick -= weight;
        }
        match chosen {
            0 => Loot::Item(ItemKind::ShieldCharge),
            1 => Loot::Item(ItemKind::RepairKit),
            2 => Loot::Crystals {
                units: rng.random_range(self.min_crystals..=self.max_crystals.max(self.min_crystals)),
            },
            3 => Loot::Weapon(WeaponKind::ChargeCannon),
            _ => Loot::Nothing,
        }
    }
}

/// What a hatch holds.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Loot {
    Nothing,
    Item(ItemKind),
    Weapon(WeaponKind),
    Crystals { units: u32 },
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DerelictKind {
    Wreck,
    Satellite,
}

/// Hull of a wreck: an old freighter, nose towards `+Y`. Counter-clockwise.
const WRECK_OUTLINE: [Vec2; 7] = [
    Vec2::new(0.0, 5.5),
    Vec2::new(-1.6, 3.5),
    Vec2::new(-2.0, -1.0),
    Vec2::new(-1.6, -5.0),
    Vec2::new(1.6, -5.0),
    Vec2::new(2.0, -1.0),
    Vec2::new(1.6, 3.5),
];
/// Hatches on the wreck's flanks, just inside the hull.
const WRECK_HATCHES: [Vec2; 4] = [
    Vec2::new(-1.75, 1.5),
    Vec2::new(1.75, 1.5),
    Vec2::new(-1.7, -3.0),
    Vec2::new(1.7, -3.0),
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
    pub fn outline(self) -> &'static [Vec2] {
        match self {
            DerelictKind::Wreck => &WRECK_OUTLINE,
            DerelictKind::Satellite => &SATELLITE_OUTLINE,
        }
    }

    /// Where the hatches can be, in local space.
    pub fn hatches(self) -> &'static [Vec2] {
        match self {
            DerelictKind::Wreck => &WRECK_HATCHES,
            DerelictKind::Satellite => &SATELLITE_HATCHES,
        }
    }

    /// Vertical extent (m), for shadows and the mesh.
    pub fn height(self) -> f32 {
        match self {
            DerelictKind::Wreck => 4.0,
            DerelictKind::Satellite => 1.2,
        }
    }

    /// Distance from the centre to the farthest point of the outline.
    pub fn bounding_radius(self) -> f32 {
        self.outline().iter().map(|vertex| vertex.length()).fold(0.0, f32::max)
    }
}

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
    /// Looted.
    Spent,
}

/// The rolled contents of a derelict's spots, by index into [`Derelict::spots`]. Only the
/// authoritative instance has this (it isn't replicated), so the loot stays hidden.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
pub struct DerelictLoot(pub Vec<Loot>);

/// Whether a ship is busy salvaging, and where.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
pub enum Salvage {
    #[default]
    Idle,
    /// Salvaging spot `spot` of the derelict `body`; it opens at `done_tick`.
    Working { body: Entity, spot: usize, done_tick: u64 },
}

impl MapEntities for Salvage {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match self {
            Salvage::Working { body, .. } => *body = mapper.get_mapped(*body),
            Salvage::Idle => {}
        }
    }
}

/// A ship finished salvaging a spot. The authoritative instance spills its loot.
#[derive(Message, Debug, Clone, Copy)]
pub(crate) struct Salvaged {
    pub body: Entity,
    pub spot: usize,
    pub ship: Entity,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<SalvageConfig>()
        .register_type::<Derelict>()
        .register_type::<DerelictLoot>()
        .register_type::<Salvage>()
        .init_resource::<SalvageConfig>()
        .add_message::<Salvaged>()
        .add_systems(
            FixedUpdate,
            (
                salvage,
                spill_salvaged_loot.run_if(is_authoritative),
            )
                .chain()
                .in_set(SimSet::Control)
                .after(crate::item::use_items),
        );
}

/// Physics and light blocking of a derelict, all derived from its kind. Network clients
/// add this to replicated derelicts.
pub fn derelict_physics(kind: DerelictKind, config: &SalvageConfig) -> impl Bundle + use<> {
    let outline = kind.outline();
    (
        RigidBody::Dynamic,
        Collider::convex_hull(outline).unwrap_or_else(|| Collider::circle(1.0)),
        ColliderDensity(config.density(kind)),
        Occluder::new(outline.to_vec(), kind.height()),
    )
}

/// A derelict with freshly rolled loot behind each hatch. Wrecks get 3 or 4 of their
/// hatches.
pub fn derelict_bundle(
    rng: &mut SimRng,
    config: &SalvageConfig,
    kind: DerelictKind,
    position: Vec2,
    rotation: f32,
) -> impl Bundle + use<> {
    let mut hatches = kind.hatches().to_vec();
    if kind == DerelictKind::Wreck && rng.random_bool(0.5) {
        hatches.remove(rng.random_range(0..hatches.len()));
    }
    let table = config.loot_table(kind);
    let loot = hatches.iter().map(|_| table.roll(rng)).collect();
    let spots = hatches
        .into_iter()
        .map(|offset| SalvageSpot { offset, state: SpotState::Sealed })
        .collect();
    let name = match kind {
        DerelictKind::Wreck => "Wreck",
        DerelictKind::Satellite => "Satellite",
    };
    (
        Name::new(name),
        Derelict { kind, spots },
        DerelictLoot(loot),
        derelict_physics(kind, config),
        Position(position),
        Rotation::radians(rotation),
        Transform::from_translation(position.extend(0.0)).with_rotation(Quat::from_rotation_z(rotation)),
    )
}

/// Wrecks, then satellites, at random spots in the field, clear of rocks, the spawn area,
/// the hazards and each other. Authoritative; runs when a match starts, after the hazards.
pub(crate) fn scatter_derelicts(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<SalvageConfig>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    asteroids: Query<(&Position, &AsteroidShape)>,
    hazards: Query<&Position, Or<(With<Mine>, With<Seeker>)>>,
) {
    let mut taken: Vec<Vec2> = hazards.iter().map(|position| position.0).collect();
    for (kind, count) in [
        (DerelictKind::Wreck, config.wreck_count),
        (DerelictKind::Satellite, config.satellite_count),
    ] {
        let radius = kind.bounding_radius();
        let spots = hazard_spots(&mut rng, &arena, &field, &asteroids, &taken, count, radius, radius + 8.0);
        for spot in spots {
            let rotation = rng.random_range(0.0..TAU);
            let derelict = derelict_bundle(&mut rng, &config, kind, spot, rotation);
            let drift = Vec2::from_angle(rng.random_range(0.0..TAU)) * rng.random_range(0.0..0.4);
            let spin = rng.random_range(-0.05..0.05);
            commands.spawn((derelict, LinearVelocity(drift), AngularVelocity(spin)));
            taken.push(spot);
        }
    }
}

/// The sealed spot within `range` of `point` closest to it, if any.
pub fn sealed_spot_in_range<'a>(
    derelicts: impl IntoIterator<Item = (Entity, &'a Derelict, &'a Position, &'a Rotation)>,
    point: Vec2,
    range: f32,
) -> Option<(Entity, usize)> {
    derelicts
        .into_iter()
        .flat_map(|(entity, derelict, position, rotation)| {
            (0..derelict.spots.len())
                .filter(|&spot| derelict.spots[spot].state == SpotState::Sealed)
                .map(move |spot| (entity, spot, derelict.spot_position(spot, position, rotation).distance(point)))
        })
        .filter(|&(.., distance)| distance <= range)
        .min_by(|a, b| a.2.total_cmp(&b.2))
        .map(|(entity, spot, _)| (entity, spot))
}

/// A derelict's pose and motion, as the salvage systems need it.
type DerelictBodies<'w, 's> = Query<
    'w,
    's,
    (Entity, &'static mut Derelict, &'static Position, &'static Rotation, &'static LinearVelocity, &'static AngularVelocity),
>;

/// World position and velocity of a derelict's spot.
fn spot_motion(
    derelict: &Derelict,
    spot: usize,
    position: &Position,
    rotation: &Rotation,
    velocity: &LinearVelocity,
    spin: &AngularVelocity,
) -> (Vec2, Vec2) {
    let lever = *rotation * derelict.spots[spot].offset;
    (position.0 + lever, velocity.0 + lever.perp() * spin.0)
}

/// Whether a ship at `position` moving at `velocity` can (keep) salvaging a spot: it is
/// still sealed, in range, and the ship is slow relative to it.
fn workable(config: &SalvageConfig, derelicts: &DerelictBodies, body: Entity, spot: usize, position: Vec2, velocity: Vec2) -> bool {
    let Ok((_, derelict, body_position, rotation, body_velocity, spin)) = derelicts.get(body) else {
        return false;
    };
    if derelict.spots.get(spot).is_none_or(|s| s.state != SpotState::Sealed) {
        return false;
    }
    let (spot_position, spot_velocity) = spot_motion(derelict, spot, body_position, rotation, body_velocity, spin);
    spot_position.distance(position) <= config.range
        && (velocity - spot_velocity).length() <= config.max_relative_speed
}

/// Holding deploy next to a sealed spot salvages it. Leaving the spot's range, moving too
/// fast relative to it or releasing the button cancels; progress starts over. Holding on
/// after a spot opens moves on to the next one in range. Runs on network clients too (the
/// state is predicted); only the authoritative instance spills the loot.
fn salvage(
    tick: Res<SimTick>,
    config: Res<SalvageConfig>,
    light: Res<LightConfig>,
    mut salvaged: MessageWriter<Salvaged>,
    mut ships: Query<
        (Entity, &ShipInput, &Position, &LinearVelocity, &mut Salvage, &mut Exposure, Has<ShipInactive>),
        With<Ship>,
    >,
    mut derelicts: DerelictBodies,
) {
    for (ship, input, position, velocity, mut salvage, mut exposure, inactive) in &mut ships {
        if inactive || !input.deploy {
            salvage.set_if_neq(Salvage::Idle);
            continue;
        }
        match *salvage {
            Salvage::Idle => {
                let nearest = sealed_spot_in_range(
                    derelicts.iter().map(|(entity, derelict, position, rotation, ..)| (entity, derelict, position, rotation)),
                    position.0,
                    config.range,
                );
                let Some((body, spot)) =
                    nearest.filter(|&(body, spot)| workable(&config, &derelicts, body, spot, position.0, velocity.0))
                else {
                    continue;
                };
                let (_, derelict, ..) = derelicts.get(body).expect("found above");
                *salvage = Salvage::Working {
                    body,
                    spot,
                    done_tick: tick.0 + config.salvage_ticks(derelict.kind) as u64,
                };
            }
            Salvage::Working { body, spot, done_tick } => {
                if !workable(&config, &derelicts, body, spot, position.0, velocity.0) {
                    *salvage = Salvage::Idle;
                    continue;
                }
                if tick.0 >= done_tick {
                    *salvage = Salvage::Idle;
                    let (_, mut derelict, ..) = derelicts.get_mut(body).expect("workable");
                    derelict.spots[spot].state = SpotState::Spent;
                    salvaged.write(Salvaged { body, spot, ship });
                    continue;
                }
            }
        }
        // Cutting a hatch open is loud.
        exposure.until_tick = exposure.until_tick.max(tick.0 + light.exposure_ticks as u64);
    }
}

/// An opened spot's loot drifts out towards the ship that opened it.
pub(crate) fn spill_salvaged_loot(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    crystal_config: Res<CrystalConfig>,
    mut salvaged: MessageReader<Salvaged>,
    derelicts: Query<(&Derelict, &DerelictLoot, &Position, &Rotation, &LinearVelocity, &AngularVelocity)>,
    ships: Query<&Position, With<Ship>>,
) {
    for event in salvaged.read() {
        let Ok((derelict, loot, position, rotation, velocity, spin)) = derelicts.get(event.body) else {
            continue;
        };
        let Some(&contents) = loot.0.get(event.spot) else {
            continue;
        };
        let (origin, velocity) = spot_motion(derelict, event.spot, position, rotation, velocity, spin);
        let towards_ship = ships
            .get(event.ship)
            .map(|ship| (ship.0 - origin).normalize_or_zero())
            .unwrap_or_default();
        // Start a little out of the hull, so the pickups don't spawn inside it.
        let origin = origin + towards_ship * 0.5;
        match contents {
            Loot::Nothing => {}
            Loot::Item(kind) => {
                spawn_thing_pickup(&mut commands, &mut rng, &pickup_config, Thing::Item(kind), origin, velocity, towards_ship);
            }
            Loot::Weapon(kind) => {
                spawn_thing_pickup(&mut commands, &mut rng, &pickup_config, Thing::Weapon(kind), origin, velocity, towards_ship);
            }
            Loot::Crystals { units } => {
                spawn_crystal_pickups(&mut commands, &mut rng, &pickup_config, &crystal_config, Spill {
                    units,
                    origin,
                    velocity,
                    direction: towards_ship,
                });
            }
        }
    }
}
