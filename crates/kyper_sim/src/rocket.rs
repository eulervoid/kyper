//! Rockets (PLAN §3.4): items a ship fires along its aim. A rocket leaves slowly, speeds up
//! to its top speed and explodes where it hits, or where its motor burns out. It doesn't
//! home, and it flies straight along the turret: of the ship's velocity it keeps only the
//! part along the turret, so a ship drifting sideways doesn't throw it off course. It is a [`Projectile`] like a gun's shot (`ProjectileKind::Rocket`), so it flies,
//! hits and is predicted the same way; only its speeding up is its own.
//!
//! Launching one exposes the ship like firing.

use avian2d::prelude::*;
use bevy::prelude::*;

use crate::explosion::Blast;
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::light::{Exposure, LightConfig};
use crate::ship::{Ship, ShipInactive, Turret};
use crate::ship_stats::ShipStats;
use crate::weapon::{Payload, Projectile, ProjectileKind, spawn_projectile};
use crate::{SimSet, SimTick, TICK_HZ};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct RocketConfig {
    /// How fast (m/s) a rocket leaves the ship, on top of the ship's speed along the turret.
    pub launch_speed: f32,
    /// How fast (m/s²) it speeds up, up to `top_speed`.
    pub acceleration: f32,
    pub top_speed: f32,
    /// It explodes when its motor burns out, this many ticks after launch.
    pub lifetime_ticks: u32,
    pub blast: Blast,
}

impl Default for RocketConfig {
    fn default() -> Self {
        Self {
            launch_speed: 8.0,
            acceleration: 90.0,
            top_speed: 75.0,
            // About 150 m out (from a still ship).
            lifetime_ticks: (2.5 * TICK_HZ) as u32,
            // A grenade's (4.5 m, 75) and more: a direct hit takes a full shield and part of
            // the hull.
            blast: Blast {
                radius: 6.0,
                damage: 110.0,
                impulse: 28.0,
            },
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<RocketConfig>()
        .init_resource::<RocketConfig>()
        .add_systems(
            FixedUpdate,
            (
                launch_rockets
                    .in_set(SimSet::Control)
                    .after(crate::item::use_items)
                    .after(crate::light::update_exposure)
                    .after(crate::probe::fly_drone_probes),
                accelerate_rockets
                    .in_set(SimSet::Projectiles)
                    .before(crate::weapon::projectile_hits),
            ),
        );
}

/// On the press of `use_item` with a rocket, fires one along the turret, clear of the hull.
/// Like the gun, on every side: the shot is predicted (`kyper_net::shots`).
pub(crate) fn launch_rockets(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<RocketConfig>,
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
        if pressed_item(input, previous) != Some(ItemKind::Rocket)
            || !hold.remove_item(ItemKind::Rocket)
        {
            continue;
        }
        let direction = turret.direction();
        // The ship's speed along the turret, none of its drift across it, and nothing
        // backwards, so the rocket never leaves slower than `launch_speed`.
        let carried_speed = velocity.0.dot(direction).max(0.0);
        let projectile = Projectile {
            shooter: ship,
            fired_tick: tick.0,
            expires_tick: tick.0 + config.lifetime_ticks as u64,
            kind: ProjectileKind::Rocket,
            payload: Payload::Blast(config.blast),
        };
        spawn_projectile(
            &mut commands,
            projectile,
            position.0 + direction * (stats.hull_reach() + 0.4),
            direction * (carried_speed + config.launch_speed),
        );
        exposure.until_tick = exposure
            .until_tick
            .max(tick.0 + light.exposure_ticks as u64);
    }
}

/// Rockets speed up along their course, up to their top speed.
fn accelerate_rockets(
    time: Res<Time>,
    config: Res<RocketConfig>,
    mut rockets: Query<(&Projectile, &mut LinearVelocity)>,
) {
    let gain = config.acceleration * time.delta_secs();
    for (projectile, mut velocity) in &mut rockets {
        let ProjectileKind::Rocket = projectile.kind else {
            continue;
        };
        let speed = velocity.length();
        if speed >= config.top_speed {
            continue;
        }
        let direction = velocity.0.normalize_or(Vec2::Y);
        velocity.0 = direction * (speed + gain).min(config.top_speed);
    }
}
