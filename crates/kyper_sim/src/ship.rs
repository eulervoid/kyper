use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::health::{Damage, Destroyed, Health, Shield};
use crate::input::{PreviousShipInput, ShipInput};
use crate::rng::SimRng;
use crate::beam::TractorBeam;
use crate::transport::{BeaconCharge, Banked};
use crate::light::{Exposure, Observable, Sight};
use crate::canister::CanisterDeployer;
use crate::crystal::Cargo;
use crate::item::{Inventory, ItemUse};
use crate::salvage::Salvage;
use crate::weapon::Gun;
use crate::match_loop::{DeathRule, MatchState, MatchSettings};
use crate::{SimSet, SimTick, arena::ArenaConfig};

/// A player- or AI-controlled ship. Local forward is `+Y`.
///
/// The hull (the body's `Rotation`) turns towards the thrust input; the [`Turret`] on
/// top faces the aim.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
#[require(ShipInput, PreviousShipInput, Propulsion, Turret, Gun, TractorBeam, Cargo, Inventory, ItemUse, Salvage, Banked, BeaconCharge, CanisterDeployer, Observable, Exposure, Sight)]
pub struct Ship;

/// The ship's turret: the last aim direction, independent of the hull. It snaps to
/// `ShipInput::aim` and keeps its angle while there is no aim. Gun, beam and headlight
/// follow it.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Turret {
    /// World-space angle (rad) from `+Y`, counter-clockwise like `Rotation`, in `(-π, π]`.
    pub angle: f32,
}

impl Turret {
    pub fn direction(&self) -> Vec2 {
        Rot2::radians(self.angle) * Vec2::Y
    }
}

/// What the flight controls applied in the last tick, as fractions of their maximum, so
/// thrusters can show it. Derived from the input every tick, so it isn't networked.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct Propulsion {
    /// Thrust plus brake, in world space, length `<= 1` (1 is `thrust_force`).
    pub linear: Vec2,
    /// Turning, in `-1..=1` (1 is `max_angular_accel`, counter-clockwise).
    pub angular: f32,
}

/// Present while a ship is out of play. The entity is kept (so controllers, cameras and
/// network ids stay valid); physics is disabled meanwhile.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub enum ShipInactive {
    /// `respawn_tick` is `None` with permadeath: out until the next match.
    Destroyed { at: Vec2, respawn_tick: Option<u64> },
    /// Docked with its transport, which is on its way out of the arena. The run ends
    /// with [`ShipInactive::Extracted`] once it leaves, or [`ShipInactive::Destroyed`] if
    /// it is shot down first.
    Aboard,
    /// Ended the run by leaving on a transport, banking `banked` units.
    Extracted { banked: u32, respawn_tick: Option<u64> },
}

impl ShipInactive {
    /// When the ship starts its next run; `None` while that isn't decided yet, or if it
    /// never does.
    pub fn respawn_tick(&self) -> Option<u64> {
        match *self {
            ShipInactive::Destroyed { respawn_tick, .. } | ShipInactive::Extracted { respawn_tick, .. } => {
                respawn_tick
            }
            ShipInactive::Aboard => None,
        }
    }

    /// Out until the next match (permadeath).
    pub fn is_out_for_good(&self) -> bool {
        match *self {
            ShipInactive::Destroyed { respawn_tick, .. } | ShipInactive::Extracted { respawn_tick, .. } => {
                respawn_tick.is_none()
            }
            ShipInactive::Aboard => false,
        }
    }
}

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
    /// Hull strength ([`Health`]): small, a broken shield means a few more hits.
    pub max_health: f32,
    pub max_shield: f32,
    pub respawn_ticks: u32,
    /// Velocity change from a single impact (m/s) that a ship absorbs without damage.
    pub impact_threshold: f32,
    /// Damage per m/s of impact velocity change above the threshold.
    pub impact_damage: f32,
}

impl Default for ShipConfig {
    fn default() -> Self {
        Self {
            thrust_force: 60.0,
            density: 2.0,
            linear_damping: 0.05,
            angular_damping: 0.5,
            turn_stiffness: 400.0,
            turn_damping: 36.0,
            max_angular_accel: 200.0,
            brake_accel: 12.0,
            max_health: 25.0,
            max_shield: 100.0,
            respawn_ticks: 192,
            impact_threshold: 6.0,
            impact_damage: 1.5,
        }
    }
}

impl ShipConfig {
    /// When a ship whose run ends at `tick` comes back, if it does.
    pub fn respawn_tick(&self, tick: u64, death_rule: DeathRule) -> Option<u64> {
        match death_rule {
            DeathRule::Respawn => Some(tick + self.respawn_ticks as u64),
            DeathRule::Permadeath => None,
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
        .register_type::<Turret>()
        .register_type::<Propulsion>()
        .register_type::<ShipConfig>()
        .init_resource::<ShipConfig>()
        .add_systems(
            FixedUpdate,
            (apply_damping_config, fly_ships, turn_turrets).chain().in_set(SimSet::Control),
        )
        .add_systems(FixedPostUpdate, record_pre_step_velocity.in_set(PhysicsSystems::First))
        .add_systems(FixedPostUpdate, impact_damage.in_set(PhysicsSystems::Last))
        .add_systems(
            FixedUpdate,
            (destroy_ships, respawn_ships).chain().in_set(SimSet::Destruction),
        )
        .add_observer(disable_destroyed_physics)
        .add_observer(enable_respawned_physics);
}

/// Spawn a ship with physics. Visuals and controls are added by the client.
pub fn spawn_ship(commands: &mut Commands, config: &ShipConfig, position: Vec2) -> Entity {
    commands
        .spawn((
            Name::new("Ship"),
            Ship,
            ship_physics(config),
            Health::new(config.max_health),
            Shield::new(config.max_shield),
            Position(position),
            Rotation::IDENTITY,
            Transform::from_translation(position.extend(0.0)),
        ))
        .id()
}

/// Physics components of a ship that are constant and therefore not networked. Network
/// clients add these to replicated ships ("blueprint" pattern).
pub fn ship_physics(config: &ShipConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::triangle(SHIP_HULL[0], SHIP_HULL[1], SHIP_HULL[2]),
        ColliderDensity(config.density),
        LinearDamping(config.linear_damping),
        AngularDamping(config.angular_damping),
        SleepingDisabled,
        PreStepVelocity::default(),
    )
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
    mut ships: Query<(&ShipInput, &mut Propulsion, Forces), (With<Ship>, Without<ShipInactive>)>,
) {
    let dt = time.delta_secs().max(1e-6);

    for (input, mut propulsion, mut forces) in &mut ships {
        // Thrust: omnidirectional (twin-stick), in world space.
        if input.thrust != Vec2::ZERO {
            forces.apply_force(input.thrust * config.thrust_force);
        }

        // Turn the hull towards the thrust input with a PD controller on angular
        // acceleration, so turning feels the same regardless of ship mass.
        let omega = forces.angular_velocity();
        // `try_normalize` also rejects tiny (denormal) inputs, which make `angle_to` NaN.
        let mut angular_accel = if let Some(thrust_direction) = input.thrust.try_normalize() {
            let heading = forces.rotation() * Vec2::Y;
            let error = heading.angle_to(thrust_direction);
            config.turn_stiffness * error - config.turn_damping * omega
        } else {
            // Not thrusting: keep the heading, just settle the spin.
            -config.turn_damping * omega
        };
        angular_accel = angular_accel.clamp(-config.max_angular_accel, config.max_angular_accel);
        forces.apply_angular_acceleration(angular_accel);

        // Brake: decelerate against the world frame without overshooting zero.
        let mut brake_accel = Vec2::ZERO;
        if input.brake {
            let v = forces.linear_velocity();
            let max_dv = config.brake_accel * dt;
            brake_accel = if v.length() <= max_dv {
                -v / dt
            } else {
                -v.normalize() * config.brake_accel
            };
            forces.apply_linear_acceleration(brake_accel);
        }

        // The brake counts as thrust of the same strength.
        let brake_fraction = brake_accel / config.brake_accel.max(1e-6);
        propulsion.set_if_neq(Propulsion {
            linear: (input.thrust + brake_fraction).clamp_length_max(1.0),
            angular: angular_accel / config.max_angular_accel.max(1e-6),
        });
    }
}

/// Point turrets along the aim. Without aim they keep their angle.
pub(crate) fn turn_turrets(mut ships: Query<(&ShipInput, &mut Turret), (With<Ship>, Without<ShipInactive>)>) {
    for (input, mut turret) in &mut ships {
        let Some(aim) = input.aim.try_normalize() else {
            continue;
        };
        let angle = Vec2::Y.angle_to(aim);
        turret.set_if_neq(Turret { angle });
    }
}

fn destroy_ships(
    mut commands: Commands,
    mut destroyed: MessageReader<Destroyed>,
    tick: Res<SimTick>,
    config: Res<ShipConfig>,
    settings: Res<MatchSettings>,
    mut ships: Query<(&Position, &mut LinearVelocity, &mut AngularVelocity), With<Ship>>,
) {
    for event in destroyed.read() {
        let Ok((position, mut lin, mut ang)) = ships.get_mut(event.entity) else {
            continue;
        };
        lin.0 = Vec2::ZERO;
        ang.0 = 0.0;
        commands.entity(event.entity).insert(ShipInactive::Destroyed {
            at: position.0,
            respawn_tick: config.respawn_tick(tick.0, settings.death_rule),
        });
    }
}

fn respawn_ships(
    mut commands: Commands,
    tick: Res<SimTick>,
    role: Res<crate::SimRole>,
    mut rng: ResMut<SimRng>,
    arena: Res<ArenaConfig>,
    spatial: SpatialQuery,
    mut ships: Query<(
        Entity,
        &ShipInactive,
        &mut Health,
        &mut Shield,
        &mut Turret,
        &mut LinearVelocity,
        &mut AngularVelocity,
    )>,
) {
    // Respawning is authoritative: network clients wait for the server's decision.
    if !role.is_authoritative() {
        return;
    }
    for (entity, inactive, mut health, mut shield, mut turret, mut lin, mut ang) in &mut ships {
        if inactive.respawn_tick().is_none_or(|respawn_tick| tick.0 < respawn_tick) {
            continue;
        }
        lin.0 = Vec2::ZERO;
        ang.0 = 0.0;
        let spawn = find_free_spot(&mut rng, &spatial, arena.radius * 0.8, 4.0);
        health.current = health.max;
        shield.charge = shield.max;
        *turret = Turret::default();
        // Position/Rotation are written via commands: SpatialQuery already reads them.
        commands
            .entity(entity)
            .remove::<ShipInactive>()
            .insert((
                Position(spawn),
                Rotation::IDENTITY,
                Transform::from_translation(spawn.extend(0.0)),
            ));
    }
}

/// Random point within `radius` of the origin with no collider within `clearance`.
pub fn find_free_spot(rng: &mut SimRng, spatial: &SpatialQuery, radius: f32, clearance: f32) -> Vec2 {
    use rand::RngExt;
    let probe = Collider::circle(clearance);
    let filter = SpatialQueryFilter::default();
    let mut candidate = Vec2::ZERO;
    for _ in 0..32 {
        candidate = Vec2::from_angle(rng.random_range(0.0..std::f32::consts::TAU))
            * rng.random_range(0.0..1.0f32).sqrt()
            * radius;
        if spatial.shape_intersections(&probe, candidate, 0.0, &filter).is_empty() {
            break;
        }
    }
    candidate
}

/// The ship's velocity right before the current physics step, for [`impact_damage`].
/// Only valid within the tick (written and read around the step), so it is neither
/// networked nor rolled back.
#[derive(Component, Debug, Default)]
pub struct PreStepVelocity(Vec2);

fn record_pre_step_velocity(mut ships: Query<(&LinearVelocity, &mut PreStepVelocity)>) {
    for (velocity, mut before) in &mut ships {
        before.0 = velocity.0;
    }
}

/// Hard impacts hurt. Damage comes from the velocity change a contact caused in the
/// physics step that just ran, so hitting heavy things fast hurts, pebbles and resting
/// contact don't.
///
/// The change is measured, not derived from the contact impulse: Avian's
/// `ContactPoint::normal_impulse` adds up the accumulated impulse after every solver
/// pass, which overstates the real impulse about twofold.
fn impact_damage(
    config: Res<ShipConfig>,
    collisions: Collisions,
    ships: Query<(Entity, &Position, &LinearVelocity, &PreStepVelocity), (With<Ship>, Without<ShipInactive>)>,
    mut damage: MessageWriter<Damage>,
) {
    for (ship, position, velocity, before) in &ships {
        let velocity_change = velocity.0 - before.0;
        for pair in collisions.collisions_with(ship) {
            // Contact normals point from the first collider to the second.
            let (push, other) = if pair.collider1 == ship {
                (-pair.total_normal_impulse(), pair.collider2)
            } else {
                (pair.total_normal_impulse(), pair.collider1)
            };
            let delta_v = velocity_change.dot(push.normalize_or_zero());
            if delta_v <= config.impact_threshold {
                continue;
            }
            damage.write(Damage {
                target: ship,
                amount: (delta_v - config.impact_threshold) * config.impact_damage,
                point: position.0,
                direction: Vec2::ZERO,
                source: Some(other),
            });
        }
    }
}

/// Physics follows the `ShipInactive` marker (also when the netcode adds or removes it
/// during replication or rollback).
fn disable_destroyed_physics(trigger: On<Add<ShipInactive>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert((RigidBodyDisabled, ColliderDisabled));
}

fn enable_respawned_physics(trigger: On<Remove<ShipInactive>>, mut commands: Commands) {
    if let Ok(mut entity) = commands.get_entity(trigger.entity) {
        entity.remove::<(RigidBodyDisabled, ColliderDisabled)>();
    }
}
