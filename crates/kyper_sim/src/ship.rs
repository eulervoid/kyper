use avian2d::prelude::*;
use bevy::prelude::*;

use crate::SimSet;
use crate::input::{PreviousShipInput, ShipInput};

/// A player- or AI-controlled ship. Local forward is `+Y`.
#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
#[require(ShipInput, PreviousShipInput)]
pub struct Ship;

/// Flight tuning, shared by all ships for now. Editable live in the debug inspector.
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ShipConfig {
    /// Thrust force at full stick (N).
    pub thrust_force: f32,
    /// Ship density (kg/m²); with the hull area this gives the mass.
    pub density: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    /// Turning PD controller: stiffness (1/s²) and damping (1/s).
    pub turn_stiffness: f32,
    pub turn_damping: f32,
    pub max_angular_accel: f32,
    /// Braking deceleration (m/s²), applied against the current velocity.
    pub brake_accel: f32,
}

impl Default for ShipConfig {
    fn default() -> Self {
        Self {
            thrust_force: 60.0,
            density: 2.0,
            linear_damping: 0.05,
            angular_damping: 0.5,
            turn_stiffness: 120.0,
            turn_damping: 18.0,
            max_angular_accel: 60.0,
            brake_accel: 12.0,
        }
    }
}

/// Ship hull outline in local space (forward = +Y).
pub const SHIP_HULL: [Vec2; 3] = [
    Vec2::new(0.0, 1.0),
    Vec2::new(-0.7, -0.7),
    Vec2::new(0.7, -0.7),
];

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Ship>()
        .register_type::<ShipConfig>()
        .init_resource::<ShipConfig>()
        .add_systems(
            FixedUpdate,
            (apply_damping_config, fly_ships).chain().in_set(SimSet::Control),
        );
}

/// Spawn a ship with physics. Visuals and controls are added by the client.
pub fn spawn_ship(commands: &mut Commands, config: &ShipConfig, position: Vec2) -> Entity {
    commands
        .spawn((
            Name::new("Ship"),
            Ship,
            RigidBody::Dynamic,
            Collider::triangle(SHIP_HULL[0], SHIP_HULL[1], SHIP_HULL[2]),
            ColliderDensity(config.density),
            LinearDamping(config.linear_damping),
            AngularDamping(config.angular_damping),
            SleepingDisabled,
            Transform::from_translation(position.extend(0.0)),
        ))
        .id()
}

fn apply_damping_config(
    config: Res<ShipConfig>,
    mut ships: Query<(&mut LinearDamping, &mut AngularDamping, &mut ColliderDensity), With<Ship>>,
) {
    if !config.is_changed() {
        return;
    }
    for (mut lin, mut ang, mut density) in &mut ships {
        lin.0 = config.linear_damping;
        ang.0 = config.angular_damping;
        density.0 = config.density;
    }
}

fn fly_ships(
    config: Res<ShipConfig>,
    time: Res<Time>,
    mut ships: Query<(&ShipInput, Forces), With<Ship>>,
) {
    let dt = time.delta_secs().max(1e-6);

    for (input, mut forces) in &mut ships {
        // Thrust: omnidirectional (twin-stick), in world space.
        if input.thrust != Vec2::ZERO {
            forces.apply_force(input.thrust * config.thrust_force);
        }

        // Turn towards the aim direction with a PD controller on angular acceleration,
        // so turning feels the same regardless of ship mass.
        let omega = forces.angular_velocity();
        let mut angular_accel = if input.aim != Vec2::ZERO {
            let heading = forces.rotation() * Vec2::Y;
            let error = heading.angle_to(input.aim);
            config.turn_stiffness * error - config.turn_damping * omega
        } else {
            // No aim: just settle the spin.
            -config.turn_damping * omega
        };
        angular_accel = angular_accel.clamp(-config.max_angular_accel, config.max_angular_accel);
        forces.apply_angular_acceleration(angular_accel);

        // Brake: decelerate against the world frame without overshooting zero.
        if input.brake {
            let v = forces.linear_velocity();
            let max_dv = config.brake_accel * dt;
            let accel = if v.length() <= max_dv {
                -v / dt
            } else {
                -v.normalize() * config.brake_accel
            };
            forces.apply_linear_acceleration(accel);
        }
    }
}
