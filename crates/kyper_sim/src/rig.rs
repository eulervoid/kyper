//! Mining rigs (`docs/PLAN.md` §6.4): the drill that works on its own.
//!
//! A rig is an item. Used with the turret on a rock with crystals within `reach` ([`rig_spot`]), it is
//! welded onto the rock there ([`crate::weld`]) and drills into its store, slower than a ship
//! ([`RigConfig::speed`], [`crate::drill`]) but for as long as it stands. Each time the store
//! holds a canister's worth, it pushes it out as a full canister ([`crate::canister`]), loose
//! beside it, for whoever comes for it. The ship that set it stays free to fly, so a rig is
//! an operation to guard: it is loud ([`crate::noise`]), it can be shot, and a beam that
//! pulls it hard enough tears it off, after which it drills nothing. While it drills, its
//! work lights are a [`LightSource`]: it lights itself and whoever comes near it for every
//! observer, so it is seen from afar.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::asteroid::Asteroid;
use crate::breakup::Breakable;
use crate::canister::{Canister, CanisterConfig, canister_bundle};
use crate::crystal::{
    CrystalConfig, CrystalDeposit, CrystalKind, Crystals, Spill, spawn_crystal_pickups,
};
use crate::drill::{DrillConfig, UnitProgress};
use crate::health::{Destroyed, Health};
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::light::LightSource;
use crate::match_loop::MatchState;
use crate::pickup::PickupConfig;
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive, Turret};
use crate::slice::CrossSection;
use crate::weld::{Weld, WeldJoint, WeldStrength, Welded, joint_load, weld_holds};
use crate::{SimSet, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct RigConfig {
    /// How far (m) along its turret from its centre a ship can set a rig.
    pub reach: f32,
    /// How fast it drills, against a ship's drill ([`DrillConfig::rate`]).
    pub speed: f32,
    /// Units of each kind it pushes out in a canister: the rarer the kind, the slower it
    /// drills and the fewer, so a canister of any kind takes it about as long.
    pub common_canister_units: u32,
    pub rare_canister_units: u32,
    pub exotic_canister_units: u32,
    pub half_size: Vec2,
    pub density: f32,
    pub max_health: f32,
    /// The radius (m) of the pool its work lights light while it drills (a
    /// [`LightSource`]'s `pool_radius`).
    pub light_radius: f32,
    /// What pull tears it off its rock: a beam can, a hit can't.
    pub strength: WeldStrength,
}

impl Default for RigConfig {
    fn default() -> Self {
        Self {
            reach: 12.0,
            speed: 0.4,
            // About 80 s each.
            common_canister_units: 40,
            rare_canister_units: 13,
            exotic_canister_units: 6,
            half_size: Vec2::new(1.2, 1.0),
            density: 750.0,
            max_health: 160.0,
            // A ship's own pool is 6 m, a flare's 20 m.
            light_radius: 12.0,
            strength: WeldStrength {
                break_force: 20_000.0,
                break_ticks: 8,
            },
        }
    }
}

impl RigConfig {
    /// Units a second it drills out of a rock with crystals of `kind` that yields enough.
    pub fn rate(&self, kind: CrystalKind, drill_config: &DrillConfig) -> f32 {
        self.speed * drill_config.rate(kind)
    }

    /// Units of `kind` it pushes out in a canister.
    pub fn canister_units(&self, kind: CrystalKind) -> u32 {
        match kind {
            CrystalKind::Common => self.common_canister_units,
            CrystalKind::Rare => self.rare_canister_units,
            CrystalKind::Exotic => self.exotic_canister_units,
        }
    }

    /// How full (0..1) a canister's worth of `store` is.
    pub fn store_fill(&self, store: &Crystals) -> f32 {
        store
            .kinds()
            .map(|(kind, units)| units as f32 / self.canister_units(kind).max(1) as f32)
            .sum()
    }
}

/// A mining rig, and the units it drilled since it last pushed out a canister.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(crate::light::Observable, UnitProgress, Breakable = Breakable::MiningRig, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct MiningRig {
    pub state: RigState,
    pub store: Crystals,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum RigState {
    /// Welded onto its rock and drilling. `strain_ticks` counts the
    /// ticks in a row the weld has been pulled harder than it holds.
    Drilling { weld: Weld, strain_ticks: u32 },
    /// Torn off its rock, or the rock broke up: it drills no more.
    Loose,
}

impl MiningRig {
    /// The rock it drills.
    pub fn rock(&self) -> Option<Entity> {
        self.weld().map(|weld| weld.asteroid)
    }
}

impl Welded for MiningRig {
    fn weld(&self) -> Option<&Weld> {
        match &self.state {
            RigState::Drilling { weld, .. } => Some(weld),
            RigState::Loose => None,
        }
    }
}

impl MapEntities for MiningRig {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match &mut self.state {
            RigState::Drilling { weld, .. } => weld.map_entities(mapper),
            RigState::Loose => {}
        }
    }
}

/// Why using a rig sets none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RigRefusal {
    /// The hold has no rig.
    NoRig,
    /// No rock along the turret within `reach`.
    NoRockInReach,
    /// The rock there has no crystals.
    NoCrystals,
}

/// The rocks a rig can be set on: their pose and deposit, if any.
pub type RigRocks<'w, 's> = Query<
    'w,
    's,
    (
        &'static Position,
        &'static Rotation,
        Option<&'static CrystalDeposit>,
    ),
    With<Asteroid>,
>;

/// Where on a rock a rig is set: a point on its surface and the outward normal there, both
/// in world space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RigSpot {
    pub rock: Entity,
    pub surface: Vec2,
    pub normal: Vec2,
}

/// Where a ship would set a rig now, or why it can't. The authority sets it by this; a
/// client tells its player why a press did nothing.
#[allow(clippy::too_many_arguments)]
pub fn rig_spot(
    config: &RigConfig,
    spatial: &SpatialQuery,
    rocks: &RigRocks,
    ship: Entity,
    position: Vec2,
    turret: &Turret,
    hold: &Hold,
) -> Result<RigSpot, RigRefusal> {
    if hold.count(ItemKind::MiningRig) == 0 {
        return Err(RigRefusal::NoRig);
    }
    let direction = Dir2::new(turret.direction()).unwrap_or(Dir2::Y);
    let filter = SpatialQueryFilter::from_excluded_entities([ship]);
    let hit = spatial
        .cast_ray(position, direction, config.reach, true, &filter)
        .ok_or(RigRefusal::NoRockInReach)?;
    let (_, _, deposit) = rocks
        .get(hit.entity)
        .map_err(|_| RigRefusal::NoRockInReach)?;
    if deposit.is_none() {
        return Err(RigRefusal::NoCrystals);
    }
    Ok(RigSpot {
        rock: hit.entity,
        surface: position + *direction * hit.distance,
        normal: hit.normal,
    })
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<RigConfig>()
        .register_type::<MiningRig>()
        .init_resource::<RigConfig>()
        .add_systems(
            FixedUpdate,
            (
                set_rigs
                    .in_set(SimSet::Control)
                    .after(crate::smoke::drop_smoke)
                    .after(crate::mine::drop_mines)
                    .run_if(is_authoritative),
                (
                    release_rigs,
                    push_out_canisters.run_if(is_authoritative),
                    light_rigs,
                )
                    .chain()
                    .in_set(SimSet::Gameplay)
                    .before(crate::pickup::pull_crystals)
                    .before(crate::arena::soft_boundary),
                spill_destroyed_rigs
                    .in_set(SimSet::Destruction)
                    .after(crate::asteroid::split_asteroids)
                    .before(crate::canister::burst_destroyed_canisters)
                    .run_if(is_authoritative),
            ),
        );
}

/// Physics of a rig. Network clients add this to replicated rigs.
pub fn rig_physics(config: &RigConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::rectangle(config.half_size.x * 2.0, config.half_size.y * 2.0),
        ColliderDensity(config.density),
    )
}

/// A press of the item button with a rig sets it where the turret points, if there is a
/// rock with crystals there; the rig leaves the hold.
#[allow(clippy::type_complexity)]
fn set_rigs(
    mut commands: Commands,
    config: Res<RigConfig>,
    spatial: SpatialQuery,
    rocks: RigRocks,
    mut ships: Query<
        (
            Entity,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &Turret,
            &mut Hold,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (ship, input, previous, position, turret, mut hold) in &mut ships {
        if pressed_item(input, previous) != Some(ItemKind::MiningRig) {
            continue;
        }
        let Ok(spot) = rig_spot(&config, &spatial, &rocks, ship, position.0, turret, &hold) else {
            continue;
        };
        let Ok((rock_position, rock_rotation, _)) = rocks.get(spot.rock) else {
            continue;
        };
        hold.remove_item(ItemKind::MiningRig);
        spawn_rig(
            &mut commands,
            &config,
            spot,
            Isometry2d::new(rock_position.0, Rot2::from(*rock_rotation)),
        );
    }
}

/// How a rig stands on `spot`: on the surface, bottom (-Y) towards the rock.
pub(crate) fn standing_pose(config: &RigConfig, spot: &RigSpot) -> Isometry2d {
    Isometry2d::new(
        spot.surface + spot.normal * (config.half_size.y + 0.05),
        Rot2::radians(Vec2::Y.angle_to(spot.normal)),
    )
}

/// Sets a drilling rig on `spot`, welded to its rock, which stands at `rock_pose`.
pub fn spawn_rig(
    commands: &mut Commands,
    config: &RigConfig,
    spot: RigSpot,
    rock_pose: Isometry2d,
) -> Entity {
    let rig_pose = standing_pose(config, &spot);
    let (rig_position, rig_rotation) = (rig_pose.translation, rig_pose.rotation);
    let weld = Weld::new(spot.rock, rock_pose, rig_pose);
    commands
        .spawn((
            Name::new("Mining rig"),
            MiningRig {
                state: RigState::Drilling {
                    weld,
                    strain_ticks: 0,
                },
                store: Crystals::NONE,
            },
            rig_physics(config),
            Health::new(config.max_health),
            Position(rig_position),
            Rotation::from(rig_rotation),
            Transform::from_translation(rig_position.extend(0.0))
                .with_rotation(Quat::from_rotation_z(rig_rotation.as_radians())),
        ))
        .id()
}

/// A rig pulled too hard for too long, or whose rock is gone or chipped away under it,
/// comes loose.
fn release_rigs(
    config: Res<RigConfig>,
    joints: Query<&JointForces>,
    rocks: Query<&CrossSection, With<Asteroid>>,
    mut rigs: Query<(&mut MiningRig, Option<&WeldJoint>)>,
) {
    for (mut rig, joint) in &mut rigs {
        let RigState::Drilling { weld, strain_ticks } = &mut rig.state else {
            continue;
        };
        if !weld_holds(
            weld,
            strain_ticks,
            config.strength,
            config.half_size.y,
            joint_load(joint, &joints),
            &rocks,
        ) {
            rig.state = RigState::Loose;
        }
    }
}

/// A drilling rig with a full store pushes it out as a canister beside it.
fn push_out_canisters(
    mut commands: Commands,
    config: Res<RigConfig>,
    canister_config: Res<CanisterConfig>,
    mut rigs: Query<(&mut MiningRig, &Position, &Rotation, &LinearVelocity)>,
) {
    for (mut rig, position, rotation, velocity) in &mut rigs {
        if rig.rock().is_none() || config.store_fill(&rig.store) < 1.0 {
            continue;
        }
        // Out of its side, away from the rock, drifting off slowly.
        let side = *rotation * Vec2::X;
        let offset = config.half_size.x + canister_config.half_size.x + 0.3;
        let canister_position = position.0 + side * offset;
        commands.spawn((
            canister_bundle(
                &canister_config,
                Canister {
                    crystals: std::mem::take(&mut rig.store),
                },
                canister_position,
                Rot2::from(*rotation),
            ),
            LinearVelocity(velocity.0 + side * 0.8),
        ));
    }
}

/// Drilling rigs carry their work lights as a [`LightSource`]; loose ones are dark.
fn light_rigs(
    mut commands: Commands,
    config: Res<RigConfig>,
    rigs: Query<(Entity, &MiningRig, Has<LightSource>)>,
) {
    for (entity, rig, lit) in &rigs {
        match (rig.state, lit) {
            (RigState::Drilling { .. }, false) => {
                commands.entity(entity).insert(LightSource {
                    pool_radius: config.light_radius,
                    cone_direction: Vec2::Y,
                    cone_range: 0.0,
                    cone_half_angle: 0.0,
                });
            }
            (RigState::Loose, true) => {
                commands.entity(entity).remove::<LightSource>();
            }
            (RigState::Drilling { .. }, true) | (RigState::Loose, false) => {}
        }
    }
}

/// A rig shot apart spills what it drilled.
fn spill_destroyed_rigs(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    crystal_config: Res<CrystalConfig>,
    mut destroyed: MessageReader<Destroyed>,
    rigs: Query<(&MiningRig, &Position, &LinearVelocity)>,
) {
    for event in destroyed.read() {
        let Ok((rig, position, velocity)) = rigs.get(event.entity) else {
            continue;
        };
        spawn_crystal_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &crystal_config,
            Spill {
                crystals: rig.store,
                origin: position.0,
                velocity: velocity.0,
                direction: Vec2::ZERO,
            },
        );
        commands.entity(event.entity).despawn();
    }
}
