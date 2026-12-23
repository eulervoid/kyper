//! Flares (PLAN §3.4): items a ship shoots out along its aim. A flare coasts, slowing down,
//! and burns bright until it burns out: its [`LightSource`] lights what is near it for
//! every observer (PLAN §7.3), whoever hides there, rocks still casting their shadows. It
//! is a light, not something to spot, so everyone sees it.
//!
//! Launching one exposes the ship like firing. Flares are launched and retired by the
//! authority; clients predict their flight.

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::light::{Exposure, LightConfig, LightSource};
use crate::match_loop::MatchState;
use crate::ship::{Ship, ShipInactive, Turret};
use crate::ship_stats::ShipStats;
use crate::{SimSet, SimTick, TICK_HZ, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct FlareConfig {
    pub radius: f32,
    pub density: f32,
    /// How fast (m/s) a flare leaves the ship, on top of the ship's own velocity.
    pub launch_speed: f32,
    /// How fast it slows down: its linear damping (1/s). It coasts about
    /// `launch_speed / damping` metres.
    pub damping: f32,
    pub burn_ticks: u32,
    /// The radius (m) of the pool it lights (a [`LightSource`]'s `pool_radius`).
    pub light_radius: f32,
}

impl Default for FlareConfig {
    fn default() -> Self {
        Self {
            radius: 0.2,
            density: 250.0,
            launch_speed: 30.0,
            damping: 0.8,
            burn_ticks: 10 * TICK_HZ as u32,
            // A ship's own pool is 6 m.
            light_radius: 20.0,
        }
    }
}

impl FlareConfig {
    /// How far (m) a flare coasts before it hangs still, launched from a ship that flies
    /// along its course at `carried_speed` (m/s).
    pub fn coasting_distance(&self, carried_speed: f32) -> f32 {
        (self.launch_speed + carried_speed) / self.damping.max(1e-3)
    }
}

/// A burning flare, launched at `launched_tick`.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Flare {
    pub launched_tick: u64,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<FlareConfig>()
        .register_type::<Flare>()
        .init_resource::<FlareConfig>()
        .add_systems(
            FixedUpdate,
            launch_flares
                .run_if(is_authoritative)
                .in_set(SimSet::Control)
                .after(crate::rocket::launch_rockets),
        )
        .add_systems(
            FixedUpdate,
            retire_flares
                .in_set(SimSet::Destruction)
                .run_if(is_authoritative),
        );
}

/// Physics and light of a flare. Network clients add this to replicated flares.
pub fn flare_physics(config: &FlareConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::circle(config.radius),
        ColliderDensity(config.density),
        LinearDamping(config.damping),
        LightSource {
            pool_radius: config.light_radius,
            cone_direction: Vec2::Y,
            cone_range: 0.0,
            cone_half_angle: 0.0,
        },
    )
}

/// Pressing a flare's use button shoots one from the hold along the turret, if the ship
/// carries one.
pub(crate) fn launch_flares(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<FlareConfig>,
    light: Res<LightConfig>,
    mut ships: Query<
        (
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
    for (input, previous, position, velocity, turret, stats, mut hold, mut exposure) in &mut ships {
        if pressed_item(input, previous) != Some(ItemKind::Flare)
            || !hold.remove_item(ItemKind::Flare)
        {
            continue;
        }
        let direction = turret.direction();
        let start = position.0 + direction * (stats.hull_reach() + config.radius + 0.2);
        commands.spawn((
            Name::new("Flare"),
            Flare {
                launched_tick: tick.0,
            },
            flare_physics(&config),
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

/// Flares that burnt out are gone.
fn retire_flares(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<FlareConfig>,
    flares: Query<(Entity, &Flare)>,
) {
    for (entity, flare) in &flares {
        if tick.0 >= flare.launched_tick + config.burn_ticks as u64 {
            commands.entity(entity).despawn();
        }
    }
}
