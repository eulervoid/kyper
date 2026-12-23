//! Decoys (PLAN §3.4): items a ship launches along its aim to draw attention away from
//! itself. A decoy flies on at a ship's cruising pace and is as loud as a ship under hard
//! thrust: listeners hear its engine ([`NoiseKind::Engine`]) and search there, and other
//! ships' probes ping it like a ship. Seen up close, it is a small drone, not a ship.
//!
//! Launching one exposes the ship like firing. A decoy is a small body others can see (it
//! is [`Observable`]), shoot down or grab with the beam. Decoys are launched and retired by
//! the authority; clients predict their flight.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::breakup::Breakable;
use crate::health::{Destroyed, Health};
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::light::{Exposure, LightConfig, Observable};
use crate::match_loop::MatchState;
use crate::noise::{NoiseKind, Noises};
use crate::ship::{Ship, ShipInactive, Turret};
use crate::ship_stats::ShipStats;
use crate::{SimSet, SimTick, TICK_HZ, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct DecoyConfig {
    pub radius: f32,
    pub density: f32,
    pub max_health: f32,
    /// How fast (m/s) a decoy flies on, on top of the ship's own velocity.
    pub launch_speed: f32,
    pub battery_ticks: u32,
}

impl Default for DecoyConfig {
    fn default() -> Self {
        Self {
            radius: 0.3,
            density: 500.0,
            max_health: 5.0,
            // About an AI ship's cruising speed.
            launch_speed: 12.0,
            battery_ticks: 15 * TICK_HZ as u32,
        }
    }
}

/// A launched decoy: whose it is, and when it was launched (its battery runs from then).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(Observable, Breakable = Breakable::Decoy, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Decoy {
    /// The ship that launched it: its own probes don't ping it.
    pub owner: Entity,
    pub launched_tick: u64,
}

/// The owner is an entity reference, which differs between server and client worlds.
impl MapEntities for Decoy {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        self.owner = mapper.get_mapped(self.owner);
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<DecoyConfig>()
        .register_type::<Decoy>()
        .init_resource::<DecoyConfig>()
        .add_systems(
            FixedUpdate,
            launch_decoys
                .run_if(is_authoritative)
                .in_set(SimSet::Control)
                .after(crate::flare::launch_flares),
        )
        .add_systems(
            FixedUpdate,
            decoy_noise
                .in_set(SimSet::Gameplay)
                .after(crate::noise::make_noises)
                .run_if(is_authoritative),
        )
        .add_systems(
            FixedUpdate,
            retire_decoys
                .in_set(SimSet::Destruction)
                .run_if(is_authoritative),
        );
}

/// Physics of a decoy: no damping, so it keeps its pace. Network clients add this to
/// replicated decoys.
pub fn decoy_physics(config: &DecoyConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::circle(config.radius),
        ColliderDensity(config.density),
    )
}

/// Pressing a decoy's use button launches one from the hold along the turret, if the ship
/// carries one.
pub(crate) fn launch_decoys(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<DecoyConfig>,
    light: Res<LightConfig>,
    mut ships: Query<
        (
            Entity,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &LinearVelocity,
            &Turret,
            &ShipStats,
            &mut Hold,
            &mut Exposure,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (ship, input, previous, position, velocity, turret, stats, mut hold, mut exposure) in
        &mut ships
    {
        if pressed_item(input, previous) != Some(ItemKind::Decoy)
            || !hold.remove_item(ItemKind::Decoy)
        {
            continue;
        }
        let direction = turret.direction();
        let start = position.0 + direction * (stats.hull_reach() + config.radius + 0.2);
        commands.spawn((
            Name::new("Decoy"),
            Decoy {
                owner: ship,
                launched_tick: tick.0,
            },
            decoy_physics(&config),
            Health::new(config.max_health),
            Position(start),
            Rotation::IDENTITY,
            LinearVelocity(velocity.0 + direction * config.launch_speed),
            Transform::from_translation(start.extend(0.0)),
        ));
        exposure.until_tick = exposure
            .until_tick
            .max(tick.0 + light.exposure_ticks as u64);
    }
}

/// Decoys sound like a ship under hard thrust, every tick.
fn decoy_noise(
    tick: Res<SimTick>,
    mut noises: ResMut<Noises>,
    decoys: Query<(Entity, &Position), With<Decoy>>,
) {
    for (decoy, position) in &decoys {
        noises.make(NoiseKind::Engine, decoy, position.0, *tick);
    }
}

/// Decoys whose battery is flat or that were shot down are gone.
fn retire_decoys(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<DecoyConfig>,
    mut destroyed: MessageReader<Destroyed>,
    decoys: Query<(Entity, &Decoy)>,
) {
    let shot: Vec<Entity> = destroyed.read().map(|event| event.entity).collect();
    for (entity, decoy) in &decoys {
        let flat = tick.0 >= decoy.launched_tick + config.battery_ticks as u64;
        if flat || shot.contains(&entity) {
            commands.entity(entity).despawn();
        }
    }
}
