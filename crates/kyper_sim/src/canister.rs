//! Canisters: deployable extractors.
//!
//! A ship deploys a canister onto the asteroid in front of it. The canister is welded on
//! with a joint and slowly fills from the asteroid's crystal reserve. Anyone can tow it
//! away with the tractor beam: once the pull exceeds the weld strength the joint snaps
//! and extraction stops. Shooting a canister open spills its contents. Next to a sealed
//! salvage hatch the deploy button salvages instead (see [`crate::salvage`]).

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::match_loop::MatchState;
use crate::asteroid::Asteroid;
use crate::crystal::{CrystalConfig, CrystalDeposit, Spill, spawn_crystal_pickups};
use crate::pickup::PickupConfig;
use crate::health::{Destroyed, Health};
use crate::input::{PreviousShipInput, ShipInput};
use crate::rng::SimRng;
use crate::salvage::{Derelict, SalvageConfig, sealed_spot_in_range};
use crate::ship::{Ship, ShipInactive};
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct CanisterConfig {
    /// How far ahead (m) a ship can deploy onto an asteroid surface.
    pub deploy_range: f32,
    pub deploy_cooldown_ticks: u32,
    /// Extraction speed (units/s), drawn from the asteroid's reserve.
    pub extraction_rate: f32,
    pub capacity: f32,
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
            deploy_range: 6.0,
            deploy_cooldown_ticks: 320,
            extraction_rate: 0.5,
            capacity: 40.0,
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
    /// Welded onto an asteroid (by the `joint` entity) and filling up. `strain_ticks`
    /// counts the ticks in a row the weld has been pulled harder than
    /// `CanisterConfig::break_force`.
    Extracting { asteroid: Entity, joint: Entity, strain_ticks: u32 },
    /// Free-floating, e.g. after being towed off.
    Loose,
}

impl MapEntities for Canister {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        if let CanisterState::Extracting { asteroid, joint, .. } = &mut self.state {
            *asteroid = mapper.get_mapped(*asteroid);
            *joint = mapper.get_mapped(*joint);
        }
    }
}

/// Per-ship deploy cooldown.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct CanisterDeployer {
    pub next_deploy_tick: u64,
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
                    .after(crate::salvage::spill_salvaged_loot)
                    .run_if(is_authoritative),
                burst_destroyed_canisters
                    .in_set(SimSet::Destruction)
                    .after(crate::asteroid::split_asteroids)
                    .run_if(is_authoritative),
                (release_canisters, extract)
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

pub(crate) fn deploy_canisters(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<CanisterConfig>,
    spatial: SpatialQuery,
    mut ships: Query<
        (Entity, &ShipInput, &PreviousShipInput, &Position, &Rotation, &mut CanisterDeployer),
        (With<Ship>, Without<ShipInactive>),
    >,
    asteroids: Query<(&Position, &Rotation), With<Asteroid>>,
    salvage_config: Res<SalvageConfig>,
    derelicts: Query<(Entity, &Derelict, &Position, &Rotation)>,
) {
    for (ship, input, previous, position, rotation, mut deployer) in &mut ships {
        if !input.deploy || previous.0.deploy || tick.0 < deployer.next_deploy_tick {
            continue;
        }
        // Next to a sealed hatch the button salvages instead.
        if sealed_spot_in_range(derelicts.iter(), position.0, salvage_config.range).is_some() {
            continue;
        }
        let forward = Dir2::new_unchecked(*rotation * Vec2::Y);
        let filter = SpatialQueryFilter::from_excluded_entities([ship]);
        let Some(hit) = spatial.cast_ray(position.0, forward, config.deploy_range, true, &filter)
        else {
            continue;
        };
        let Ok((rock_position, rock_rotation)) = asteroids.get(hit.entity) else {
            continue;
        };
        deployer.next_deploy_tick = tick.0 + config.deploy_cooldown_ticks as u64;

        // Stand on the surface, bottom (-Y) towards the rock.
        let surface = position.0 + *forward * hit.distance;
        let canister_position = surface + hit.normal * (config.half_size.y + 0.05);
        let canister_rotation = Rot2::radians(Vec2::Y.angle_to(hit.normal));

        let canister = commands.spawn_empty().id();
        // Weld frame in the asteroid's space, matching the canister's current pose.
        let anchor = rock_rotation.inverse() * (canister_position - rock_position.0);
        let relative = Rot2::radians(canister_rotation.as_radians() - rock_rotation.as_radians());
        let joint = commands
            .spawn((
                Name::new("Canister weld"),
                DespawnOnExit(MatchState::Running),
                FixedJoint::new(hit.entity, canister)
                    .with_local_frame1(Isometry2d::new(anchor, relative)),
                JointForces::new(),
                JointCollisionDisabled,
            ))
            .id();
        commands.entity(canister).insert((
            Name::new("Canister"),
            Canister {
                units: 0.0,
                state: CanisterState::Extracting { asteroid: hit.entity, joint, strain_ticks: 0 },
            },
            canister_physics(&config),
            Health::new(config.max_health),
            Position(canister_position),
            Rotation::from(canister_rotation),
            Transform::from_translation(canister_position.extend(0.0))
                .with_rotation(Quat::from_rotation_z(canister_rotation.as_radians())),
        ));
    }
}

/// Snap the weld when pulled too hard for too long, or when the asteroid is gone (broken up).
fn release_canisters(
    mut commands: Commands,
    config: Res<CanisterConfig>,
    mut canisters: Query<&mut Canister>,
    asteroids: Query<(), With<Asteroid>>,
    joints: Query<&JointForces>,
) {
    for mut canister in &mut canisters {
        let CanisterState::Extracting { asteroid, joint, strain_ticks } = &mut canister.state else {
            continue;
        };
        let strained = joints
            .get(*joint)
            .is_ok_and(|forces| forces.force().length() > config.break_force);
        *strain_ticks = if strained { *strain_ticks + 1 } else { 0 };
        if *strain_ticks >= config.break_ticks || !asteroids.contains(*asteroid) {
            if let Ok(mut joint) = commands.get_entity(*joint) {
                joint.despawn();
            }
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
        let CanisterState::Extracting { asteroid, .. } = canister.state else {
            continue;
        };
        let Ok(mut deposit) = deposits.get_mut(asteroid) else {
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
        if let CanisterState::Extracting { joint, .. } = canister.state
            && let Ok(mut joint) = commands.get_entity(joint)
        {
            joint.despawn();
        }
        spawn_crystal_pickups(&mut commands, &mut rng, &pickup_config, &crystal_config, Spill {
            units: canister.units.floor() as u32,
            origin: position.0,
            velocity: velocity.0,
            direction: Vec2::ZERO,
        });
        commands.entity(event.entity).despawn();
    }
}
