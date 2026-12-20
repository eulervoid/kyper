//! Canisters: portable crystal buffers.
//!
//! Some float loose in the arena from the start, and each ship carries a few to deploy
//! onto the asteroid in front of it. A deployed canister is welded on ([`crate::weld`])
//! and slowly fills from the asteroid's crystal reserve. Anyone can tow one away with the
//! tractor beam: once the pull exceeds the weld strength the joint snaps and extraction
//! stops. While the beam holds a canister, the fill and empty buttons move crystals from
//! the ship's hold into it and back. A transport collects canisters that come close
//! ([`crate::transport`]), whoever filled them; shooting one open spills its contents.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use std::f32::consts::TAU;

use rand::RngExt;

use crate::arena::ArenaConfig;
use crate::asteroid::{Asteroid, AsteroidFieldConfig, AsteroidShape};
use crate::beam::TractorBeam;
use crate::crystal::{CrystalConfig, CrystalDeposit, Spill, spawn_crystal_pickups};
use crate::health::{Destroyed, Health};
use crate::hold::{Hold, HoldConfig};
use crate::input::{CanisterTransfer, PreviousShipInput, ShipInput};
use crate::match_loop::MatchState;
use crate::mine::{Harm, Mine, hazard_spots};
use crate::pickup::PickupConfig;
use crate::rng::SimRng;
use crate::salvage::Derelict;
use crate::seeker::Seeker;
use crate::ship::{Ship, ShipInactive, Turret};
use crate::weld::{Weld, WeldJoint, Welded};
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct CanisterConfig {
    /// How far (m) along its turret from its centre a ship can deploy onto an asteroid
    /// surface.
    pub deploy_range: f32,
    pub deploy_cooldown_ticks: u32,
    /// Canisters a ship carries to deploy, refilled when it respawns.
    pub stock: u32,
    /// Empty canisters floating loose at the start of a match, per ship.
    pub loose_per_ship: usize,
    /// Extraction speed (units/s), drawn from the asteroid's reserve.
    pub extraction_rate: f32,
    pub capacity: f32,
    /// One unit moves between a ship's hold and the canister on its beam every this many
    /// ticks, as fast as over a transport's tether.
    pub fill_ticks: u32,
    /// Force (N) on the weld that breaks the canister free once it lasts `break_ticks`. A
    /// steady pull (the beam) does; the jolt of a hit doesn't.
    pub break_force: f32,
    pub break_ticks: u32,
    pub half_size: Vec2,
    pub density: f32,
    pub max_health: f32,
}

impl Default for CanisterConfig {
    fn default() -> Self {
        Self {
            deploy_range: 12.0,
            deploy_cooldown_ticks: 320,
            stock: 2,
            loose_per_ship: 2,
            extraction_rate: 0.5,
            capacity: 40.0,
            fill_ticks: 4,
            break_force: 60.0,
            break_ticks: 8,
            half_size: Vec2::new(0.45, 0.7),
            density: 2.0,
            max_health: 40.0,
        }
    }
}

#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(crate::light::Observable, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Canister {
    pub units: f32,
    pub state: CanisterState,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum CanisterState {
    /// Welded onto an asteroid and filling up from it. `strain_ticks` counts the ticks
    /// in a row the weld has been pulled harder than `CanisterConfig::break_force`.
    Extracting { weld: Weld, strain_ticks: u32 },
    /// Free-floating, e.g. after being towed off.
    Loose,
}

impl Canister {
    /// Whether another whole unit fits.
    pub fn has_room(&self, config: &CanisterConfig) -> bool {
        self.units + 1.0 <= config.capacity
    }

    pub fn is_full(&self, config: &CanisterConfig) -> bool {
        !self.has_room(config)
    }
}

/// What a ship's beam holds and which way crystals should move between it and the hold
/// (see [`transfer_canisters`]), while a transfer button is held. Holding the beam alone
/// moves nothing, so towing a canister off never empties the hold by accident.
pub fn canister_transfer(
    input: &ShipInput,
    beam: &TractorBeam,
) -> Option<(Entity, CanisterTransfer)> {
    match input.canister {
        CanisterTransfer::None => None,
        transfer @ (CanisterTransfer::Fill | CanisterTransfer::Empty) => {
            Some((beam.target()?, transfer))
        }
    }
}

impl MapEntities for Canister {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match &mut self.state {
            CanisterState::Extracting { weld, .. } => weld.map_entities(mapper),
            CanisterState::Loose => {}
        }
    }
}

impl Welded for Canister {
    fn weld(&self) -> Option<&Weld> {
        match &self.state {
            CanisterState::Extracting { weld, .. } => Some(weld),
            CanisterState::Loose => None,
        }
    }
}

/// The canisters a ship has left to deploy, and its deploy cooldown.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct CanisterDeployer {
    pub stock: u32,
    pub next_deploy_tick: u64,
}

impl Default for CanisterDeployer {
    fn default() -> Self {
        Self {
            stock: CanisterConfig::default().stock,
            next_deploy_tick: 0,
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<CanisterConfig>()
        .register_type::<Canister>()
        .register_type::<CanisterDeployer>()
        .init_resource::<CanisterConfig>()
        .add_systems(
            FixedUpdate,
            (
                deploy_canisters
                    .in_set(SimSet::Control)
                    .after(crate::item::use_items)
                    .run_if(is_authoritative),
                burst_destroyed_canisters
                    .in_set(SimSet::Destruction)
                    .after(crate::asteroid::split_asteroids)
                    .run_if(is_authoritative),
                (
                    release_canisters,
                    extract,
                    // Before everything else that fills or empties holds.
                    transfer_canisters
                        .run_if(is_authoritative)
                        .before(crate::pickup::collect_pickups),
                )
                    .chain()
                    .in_set(SimSet::Gameplay)
                    .after(crate::crystal::knock_off_crystals),
            ),
        );
}

/// Physics of a canister. Network clients add this to replicated canisters.
pub fn canister_physics(config: &CanisterConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::rectangle(config.half_size.x * 2.0, config.half_size.y * 2.0),
        ColliderDensity(config.density),
    )
}

/// A canister at `position`, turned by `rotation` (its bottom, -Y, towards the rock it is
/// welded to).
pub fn canister_bundle(
    config: &CanisterConfig,
    canister: Canister,
    position: Vec2,
    rotation: Rot2,
) -> impl Bundle + use<> {
    (
        Name::new("Canister"),
        canister,
        canister_physics(config),
        Health::new(config.max_health),
        Position(position),
        Rotation::from(rotation),
        Transform::from_translation(position.extend(0.0))
            .with_rotation(Quat::from_rotation_z(rotation.as_radians())),
    )
}

/// Empty canisters at random spots in the field, `loose_per_ship` for every ship there is
/// by now, clear of the hazards and derelicts. Authoritative; runs when a match starts,
/// after the ships.
pub(crate) fn scatter_canisters(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<CanisterConfig>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    asteroids: Query<(&Position, &AsteroidShape)>,
    taken: Query<&Position, Or<(With<Mine>, With<Seeker>, With<Derelict>)>>,
    ships: Query<(), With<Ship>>,
) {
    let taken: Vec<Vec2> = taken.iter().map(|position| position.0).collect();
    let count = config.loose_per_ship * ships.iter().count();
    let spots = hazard_spots(
        &mut rng,
        &arena,
        &field,
        &asteroids,
        Harm::Harmless,
        &taken,
        count,
        config.half_size.length(),
        10.0,
    );
    for spot in spots {
        let rotation = Rot2::radians(rng.random_range(0.0..TAU));
        let canister = Canister {
            units: 0.0,
            state: CanisterState::Loose,
        };
        commands.spawn(canister_bundle(&config, canister, spot, rotation));
    }
}

/// Why a ship can't deploy a canister right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeployRefusal {
    /// It has deployed all it carries.
    NoneLeft,
    /// It deployed one a moment ago.
    CoolingDown,
    /// No rock surface lies along its turret within `deploy_range`.
    NoRockInReach,
}

/// Where a ship's canister would go: the rock along its turret, the point on its surface and
/// the surface normal there.
#[derive(Debug, Clone, Copy)]
pub struct DeploySpot {
    pub rock: Entity,
    pub surface: Vec2,
    pub normal: Vec2,
}

/// Where `ship` would deploy a canister now, or why it can't: along its turret, onto the
/// first thing within `deploy_range` if that is a rock. The authority deploys by it; a
/// client tells its player why a press did nothing.
#[allow(clippy::too_many_arguments)]
pub fn deploy_spot(
    config: &CanisterConfig,
    tick: u64,
    spatial: &SpatialQuery,
    ship: Entity,
    position: Vec2,
    turret: &Turret,
    deployer: &CanisterDeployer,
    is_rock: impl Fn(Entity) -> bool,
) -> Result<DeploySpot, DeployRefusal> {
    if deployer.stock == 0 {
        return Err(DeployRefusal::NoneLeft);
    }
    if tick < deployer.next_deploy_tick {
        return Err(DeployRefusal::CoolingDown);
    }
    let direction = Dir2::new(turret.direction()).unwrap_or(Dir2::Y);
    let filter = SpatialQueryFilter::from_excluded_entities([ship]);
    spatial
        .cast_ray(position, direction, config.deploy_range, true, &filter)
        .filter(|hit| is_rock(hit.entity))
        .map(|hit| DeploySpot {
            rock: hit.entity,
            surface: position + *direction * hit.distance,
            normal: hit.normal,
        })
        .ok_or(DeployRefusal::NoRockInReach)
}

/// On the press of deploy, welds a canister onto the rock along the turret
/// ([`deploy_spot`]). Authoritative.
pub(crate) fn deploy_canisters(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<CanisterConfig>,
    spatial: SpatialQuery,
    mut ships: Query<
        (
            Entity,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &Turret,
            &mut CanisterDeployer,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    asteroids: Query<(&Position, &Rotation), With<Asteroid>>,
) {
    for (ship, input, previous, position, turret, mut deployer) in &mut ships {
        if !input.deploy || previous.0.deploy {
            continue;
        }
        let Ok(spot) = deploy_spot(
            &config,
            tick.0,
            &spatial,
            ship,
            position.0,
            turret,
            &deployer,
            |entity| asteroids.contains(entity),
        ) else {
            continue;
        };
        let Ok((rock_position, rock_rotation)) = asteroids.get(spot.rock) else {
            continue;
        };
        deployer.stock -= 1;
        deployer.next_deploy_tick = tick.0 + config.deploy_cooldown_ticks as u64;

        // Stand on the surface, bottom (-Y) towards the rock.
        let canister_position = spot.surface + spot.normal * (config.half_size.y + 0.05);
        let canister_rotation = Rot2::radians(Vec2::Y.angle_to(spot.normal));

        let weld = Weld::new(
            spot.rock,
            Isometry2d::new(rock_position.0, Rot2::from(*rock_rotation)),
            Isometry2d::new(canister_position, canister_rotation),
        );
        let canister = Canister {
            units: 0.0,
            state: CanisterState::Extracting {
                weld,
                strain_ticks: 0,
            },
        };
        commands.spawn(canister_bundle(
            &config,
            canister,
            canister_position,
            canister_rotation,
        ));
    }
}

/// Snap the weld when pulled too hard for too long, when the asteroid is gone (broken
/// up) or when a chip took the rock under the canister. The joint goes with it
/// ([`crate::weld`]).
fn release_canisters(
    config: Res<CanisterConfig>,
    mut canisters: Query<(&mut Canister, Option<&WeldJoint>)>,
    asteroids: Query<&AsteroidShape, With<Asteroid>>,
    joints: Query<&JointForces>,
) {
    for (mut canister, joint) in &mut canisters {
        let CanisterState::Extracting { weld, strain_ticks } = &mut canister.state else {
            continue;
        };
        let strained = joint
            .and_then(|joint| joints.get(joint.joint()).ok())
            .is_some_and(|forces| forces.force().length() > config.break_force);
        *strain_ticks = if strained { *strain_ticks + 1 } else { 0 };
        let held = asteroids
            .get(weld.asteroid)
            .is_ok_and(|shape| weld.is_held_by(&shape.vertices, config.half_size.y));
        if *strain_ticks >= config.break_ticks || !held {
            canister.state = CanisterState::Loose;
        }
    }
}

pub(crate) fn extract(
    tick: Res<SimTick>,
    config: Res<CanisterConfig>,
    crystal_config: Res<CrystalConfig>,
    mut canisters: Query<&mut Canister>,
    mut deposits: Query<&mut CrystalDeposit>,
) {
    if !crystal_config.is_step(*tick) {
        return;
    }
    let rate = config.extraction_rate * crystal_config.step_secs();
    for mut canister in &mut canisters {
        let CanisterState::Extracting { weld, .. } = canister.state else {
            continue;
        };
        let Ok(mut deposit) = deposits.get_mut(weld.asteroid) else {
            continue;
        };
        let amount = rate
            .min(deposit.reserve)
            .min(config.capacity - canister.units)
            .max(0.0);
        if amount > 0.0 {
            deposit.reserve -= amount;
            canister.units += amount;
        }
    }
}

/// Crystals move between the hold of a ship and the canister on its beam (see
/// [`canister_transfer`]), one every `fill_ticks`: filling, until the hold is empty or the
/// canister full; emptying, until the canister is empty or the hold full. A filled
/// canister makes the ship lighter (`weigh_holds`) and keeps the crystals safe if it dies,
/// unless someone takes the canister; emptying takes back a buffer, or loots a rival's
/// canister without shooting it open.
pub(crate) fn transfer_canisters(
    tick: Res<SimTick>,
    config: Res<CanisterConfig>,
    hold_config: Res<HoldConfig>,
    mut ships: Query<(&ShipInput, &TractorBeam, &mut Hold), (With<Ship>, Without<ShipInactive>)>,
    mut canisters: Query<&mut Canister>,
) {
    if !tick.0.is_multiple_of(config.fill_ticks.max(1) as u64) {
        return;
    }
    for (input, beam, mut hold) in &mut ships {
        let Some((target, transfer)) = canister_transfer(input, beam) else {
            continue;
        };
        let Ok(mut canister) = canisters.get_mut(target) else {
            continue;
        };
        match transfer {
            CanisterTransfer::Fill if hold.crystals() > 0 && canister.has_room(&config) => {
                hold.take_crystals(1);
                canister.units += 1.0;
            }
            CanisterTransfer::Empty
                if canister.units >= 1.0 && hold.add_crystals(1, &hold_config) == 1 =>
            {
                canister.units -= 1.0;
            }
            CanisterTransfer::None | CanisterTransfer::Fill | CanisterTransfer::Empty => {}
        }
    }
}

pub(crate) fn burst_destroyed_canisters(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    crystal_config: Res<CrystalConfig>,
    mut destroyed: MessageReader<Destroyed>,
    canisters: Query<(&Canister, &Position, &LinearVelocity)>,
) {
    for event in destroyed.read() {
        let Ok((canister, position, velocity)) = canisters.get(event.entity) else {
            continue;
        };
        spawn_crystal_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &crystal_config,
            Spill {
                units: canister.units.floor() as u32,
                origin: position.0,
                velocity: velocity.0,
                direction: Vec2::ZERO,
            },
        );
        commands.entity(event.entity).despawn();
    }
}
