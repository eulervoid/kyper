use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::beam::{BeamConfig, TractorBeam};
use crate::canister::CanisterDeployer;
use crate::crystal::{Cargo, CrystalConfig};
use crate::health::{Destroyed, Health, Shield};
use crate::input::{PreviousShipInput, ShipInput, Steering};
use crate::item::{Inventory, ItemUse};
use crate::light::{Exposure, Observable, Sight};
use crate::loadout::{Haul, Loadout};
use crate::match_loop::{DeathRule, MatchSettings, MatchState};
use crate::radar::Radar;
use crate::rng::SimRng;
use crate::salvage::Salvage;
use crate::transport::BeaconCharge;
use crate::weapon::Weapons;
use crate::{SimSet, SimTick, arena::ArenaConfig, is_authoritative};

/// A player- or AI-controlled ship. Local forward is `+Y`.
///
/// The hull (the body's `Rotation`) turns as the [`Steering`] says; the [`Turret`] on
/// top faces the aim.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
#[require(
    ShipClass,
    ShipInput,
    PreviousShipInput,
    Propulsion,
    Brake,
    Turret,
    Weapons,
    TractorBeam,
    Cargo,
    Inventory,
    ItemUse,
    Salvage,
    Loadout,
    Haul,
    BeaconCharge,
    CanisterDeployer,
    Observable,
    Exposure,
    Sight,
    Radar
)]
pub struct Ship;

/// How big a ship is and how it flies: a prototype stand-in for fitting ships from modules
/// (`docs/PLAN.md` §11.6). Its numbers are in [`ShipConfig::class`]. Fixed for a ship's
/// life; inserting it (re)builds the ship's collider and mass.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize,
)]
#[reflect(Component)]
pub enum ShipClass {
    /// Smaller and lighter: quick to get going and to turn.
    Light,
    /// The original ship.
    #[default]
    Medium,
    /// Twice as long and much heavier: slow to turn, weak backwards and sideways.
    Heavy,
}

impl ShipClass {
    pub const ALL: [ShipClass; 3] = [ShipClass::Light, ShipClass::Medium, ShipClass::Heavy];
}

/// Size and handling of a [`ShipClass`].
#[derive(Reflect, Debug, Clone, PartialEq)]
pub struct ShipClassConfig {
    /// Scales [`SHIP_HULL`] (and the model) across (`x`) and along (`y`) the ship.
    pub hull_scale: Vec2,
    /// Thrust force (N) at full stick: in every direction with [`Steering::Absolute`],
    /// forwards with [`Steering::Relative`].
    pub thrust_force: f32,
    /// Shares of `thrust_force` the engines give backwards and sideways
    /// ([`Steering::Relative`] only).
    pub reverse_thrust: f32,
    pub strafe_thrust: f32,
    /// Fastest the hull turns (rad/s), and how quickly it gets there (rad/s²).
    pub max_turn_rate: f32,
    pub max_angular_accel: f32,
}

impl ShipClassConfig {
    /// The hull outline in local space (forward = `+Y`), convex.
    pub fn hull(&self) -> [Vec2; SHIP_HULL.len()] {
        SHIP_HULL.map(|point| point * self.hull_scale)
    }
}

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
    /// Thrust plus brake, in world space, length `<= 1` (1 is the class's `thrust_force`).
    pub linear: Vec2,
    /// Turning, in `-1..=1` (1 is the class's `max_angular_accel`, counter-clockwise).
    pub angular: f32,
}

/// Whether the ship is braking to a stop. The brake button engages it; it stays engaged
/// after the button is released, until the ship has stopped or thrust cancels it.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[reflect(Component)]
pub enum Brake {
    #[default]
    Released,
    Engaged,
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
    Extracted {
        banked: u32,
        respawn_tick: Option<u64>,
    },
}

impl ShipInactive {
    /// When the ship starts its next run; `None` while that isn't decided yet, or if it
    /// never does.
    pub fn respawn_tick(&self) -> Option<u64> {
        match *self {
            ShipInactive::Destroyed { respawn_tick, .. }
            | ShipInactive::Extracted { respawn_tick, .. } => respawn_tick,
            ShipInactive::Aboard => None,
        }
    }

    /// Out until the next match (permadeath).
    pub fn is_out_for_good(&self) -> bool {
        match *self {
            ShipInactive::Destroyed { respawn_tick, .. }
            | ShipInactive::Extracted { respawn_tick, .. } => respawn_tick.is_none(),
            ShipInactive::Aboard => false,
        }
    }
}

/// Flight tuning. Editable live in the debug inspector.
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ShipConfig {
    pub light: ShipClassConfig,
    pub medium: ShipClassConfig,
    pub heavy: ShipClassConfig,
    /// While the beam pulls a load, the engines push this much harder against the rope, as
    /// a share of its pull (below 1). Only thrust away from the anchor counts, and the boost
    /// pushes straight away from it, so it moves the load but can't spin the ship up around
    /// it. Against a load much heavier than the ship, thrust grows to about
    /// `thrust_force / (1 - towing_boost)`.
    pub towing_boost: f32,
    /// The boost fades out as the ship speeds up and is gone at this speed (m/s): it gets
    /// heavy loads going, but hurled rocks reach no higher speeds than before.
    pub towing_boost_top_speed: f32,
    /// Ship density (kg/m²); with the hull area this gives the mass of an empty ship. What
    /// it carries adds to that ([`CrystalConfig::unit_mass`]).
    pub density: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    /// Turning: the hull's spin follows a target turn rate with this gain (1/s), up to
    /// the class's `max_angular_accel`. [`Steering::Absolute`] sets the target from the
    /// angle left to the thrust direction, times `heading_gain` (1/s).
    pub turn_gain: f32,
    pub heading_gain: f32,
    /// Braking deceleration (m/s²) of an empty ship, applied against the current velocity.
    /// The brake is a force, so a loaded ship brakes more slowly.
    pub brake_accel: f32,
    /// Thrust input (stick fraction) above which thrust cancels the brake.
    pub brake_cancel_thrust: f32,
    /// Hull strength ([`Health`]): small, a broken shield means a few more hits.
    pub max_health: f32,
    pub max_shield: f32,
    pub respawn_ticks: u32,
}

impl Default for ShipConfig {
    fn default() -> Self {
        Self {
            light: ShipClassConfig {
                hull_scale: Vec2::splat(0.8),
                thrust_force: 45.0,
                reverse_thrust: 0.6,
                strafe_thrust: 0.6,
                max_turn_rate: 7.0,
                max_angular_accel: 80.0,
            },
            medium: ShipClassConfig {
                hull_scale: Vec2::ONE,
                thrust_force: 60.0,
                reverse_thrust: 0.5,
                strafe_thrust: 0.4,
                max_turn_rate: 5.0,
                max_angular_accel: 50.0,
            },
            heavy: ShipClassConfig {
                hull_scale: Vec2::new(1.1, 2.0),
                thrust_force: 100.0,
                reverse_thrust: 0.35,
                strafe_thrust: 0.25,
                max_turn_rate: 2.2,
                max_angular_accel: 8.0,
            },
            towing_boost: TOWING_BOOST,
            towing_boost_top_speed: 20.0,
            // The mass of the first, smaller hull (2.4 kg), which the handling is tuned to.
            density: 0.574,
            linear_damping: 0.05,
            angular_damping: 0.5,
            turn_gain: 36.0,
            heading_gain: 11.0,
            brake_accel: 30.0,
            brake_cancel_thrust: 0.1,
            max_health: 25.0,
            max_shield: 100.0,
            respawn_ticks: 192,
        }
    }
}

impl ShipConfig {
    pub fn class(&self, class: ShipClass) -> &ShipClassConfig {
        match class {
            ShipClass::Light => &self.light,
            ShipClass::Medium => &self.medium,
            ShipClass::Heavy => &self.heavy,
        }
    }

    /// Mass (kg) of a ship of `class` with an empty hold.
    pub fn empty_mass(&self, class: ShipClass) -> f32 {
        let hull = self.class(class).hull();
        crate::geometry::polygon_area(&crate::geometry::convex_hull(&hull)) * self.density
    }

    /// When a ship whose run ends at `tick` comes back, if it does.
    pub fn respawn_tick(&self, tick: u64, death_rule: DeathRule) -> Option<u64> {
        match death_rule {
            DeathRule::Respawn => Some(tick + self.respawn_ticks as u64),
            DeathRule::Permadeath => None,
        }
    }
}

/// Hull outline of a medium ship in local space (forward = +Y), convex: the hull of the ship model's
/// outline (`tools/cad/kyper_cad/player.py`) from the flat nose round the front RCS
/// quads, the outrigger pods and the main engines.
pub const SHIP_HULL: [Vec2; 10] = [
    Vec2::new(0.24, 1.42),
    Vec2::new(-0.24, 1.42),
    Vec2::new(-0.42, 1.25),
    Vec2::new(-1.18, -0.3),
    Vec2::new(-1.18, -0.6),
    Vec2::new(-0.31, -1.17),
    Vec2::new(0.31, -1.17),
    Vec2::new(1.18, -0.6),
    Vec2::new(1.18, -0.3),
    Vec2::new(0.42, 1.25),
];

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Ship>()
        .register_type::<ShipClass>()
        .register_type::<crate::fitting::Fitting>()
        .register_type::<Turret>()
        .register_type::<Propulsion>()
        .register_type::<Brake>()
        .register_type::<ShipConfig>()
        .init_resource::<ShipConfig>()
        .add_systems(
            FixedUpdate,
            (apply_damping_config, weigh_holds, fly_ships, turn_turrets)
                .chain()
                .in_set(SimSet::Control),
        )
        .add_systems(
            FixedUpdate,
            (destroy_ships, respawn_ships)
                .chain()
                .in_set(SimSet::Destruction)
                .after(crate::pickup::drop_loot_of_destroyed_ships)
                // Death and respawn are the server's call. A predicted death can't be
                // rolled back: the server never had that `ShipInactive`, so there is no
                // confirmed state to restore.
                .run_if(is_authoritative),
        )
        .add_observer(build_ship_physics)
        .add_observer(disable_destroyed_physics)
        .add_observer(enable_respawned_physics);
}

/// Spawn a medium ship; insert another [`ShipClass`] to change it. Physics comes with the
/// class ([`build_ship_physics`]). Visuals and controls are added by the client.
pub fn spawn_ship(commands: &mut Commands, config: &ShipConfig, position: Vec2) -> Entity {
    commands
        .spawn((
            Name::new("Ship"),
            Ship,
            Health::new(config.max_health),
            Shield::new(config.max_shield),
            Position(position),
            Rotation::IDENTITY,
            Transform::from_translation(position.extend(0.0)),
        ))
        .id()
}

/// Physics components of a ship of `class`. They follow from the class, so they aren't
/// networked: every side adds them when the class arrives ("blueprint" pattern).
pub fn ship_physics(config: &ShipConfig, class: ShipClass) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::convex_hull(&config.class(class).hull())
            .expect("the ship hull is a valid polygon"),
        // The density still sets the collider's rotational inertia; `Mass` overrides its
        // mass, and `weigh_holds` adds the cargo to it.
        ColliderDensity(config.density),
        Mass(config.empty_mass(class)),
        LinearDamping(config.linear_damping),
        AngularDamping(config.angular_damping),
        SleepingDisabled,
    )
}

/// A ship's collider and mass follow its class, on every side (spawned, changed, or
/// replicated).
fn build_ship_physics(
    trigger: On<Insert<ShipClass>>,
    config: Res<ShipConfig>,
    ships: Query<&ShipClass, With<Ship>>,
    mut commands: Commands,
) {
    if let Ok(&class) = ships.get(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(ship_physics(&config, class));
    }
}

fn apply_damping_config(
    config: Res<ShipConfig>,
    mut ships: Query<(&mut LinearDamping, &mut AngularDamping), With<Ship>>,
) {
    if !config.is_changed() {
        return;
    }
    for (mut lin, mut ang) in &mut ships {
        lin.0 = config.linear_damping;
        ang.0 = config.angular_damping;
    }
}

/// A ship weighs its hull plus its cargo. Set every tick from the hold, so a rollback that
/// restores the hold restores the mass with it.
fn weigh_holds(
    config: Res<ShipConfig>,
    crystals: Res<CrystalConfig>,
    mut ships: Query<(&ShipClass, &Cargo, &mut Mass), With<Ship>>,
) {
    for (&class, cargo, mut mass) in &mut ships {
        let empty = config.empty_mass(class);
        mass.set_if_neq(Mass(empty + cargo.units as f32 * crystals.unit_mass));
    }
}

/// See [`ShipConfig::towing_boost`].
const TOWING_BOOST: f32 = 0.75;

/// Below this speed (m/s) a ship counts as stopped, which releases the brake.
const STOPPED_SPEED: f32 = 1e-3;

pub(crate) fn fly_ships(
    config: Res<ShipConfig>,
    beam_config: Res<BeamConfig>,
    time: Res<Time>,
    mut ships: Query<
        (
            &ShipClass,
            &ShipInput,
            &TractorBeam,
            &Mass,
            &mut Propulsion,
            &mut Brake,
            Forces,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    targets: Query<(&Position, &Rotation)>,
) {
    let dt = time.delta_secs().max(1e-6);

    for (&class, input, beam, mass, mut propulsion, mut brake, mut forces) in &mut ships {
        let class_config = config.class(class);
        let heading = forces.rotation() * Vec2::Y;
        // Thrust, as a share of the class's full thrust, in world space.
        let thrust = match input.steering {
            Steering::Absolute { thrust } => thrust,
            Steering::Relative { thrust, .. } => {
                let reverse = if thrust.y < 0.0 {
                    class_config.reverse_thrust
                } else {
                    1.0
                };
                let local = Vec2::new(thrust.x * class_config.strafe_thrust, thrust.y * reverse);
                forces.rotation() * local
            }
        };
        if thrust != Vec2::ZERO {
            forces.apply_force(thrust * class_config.thrust_force);
        }
        // Towing: the engines push harder against the rope's pull from the last tick.
        if let TractorBeam::Attached {
            target,
            local_anchor,
            tension,
            ..
        } = *beam
            && let Ok((target_position, target_rotation)) = targets.get(target)
        {
            let anchor = target_position.0 + *target_rotation * local_anchor;
            let away = (forces.position() - anchor).normalize_or_zero();
            let pulling = thrust.dot(away).max(0.0);
            let pull = tension * beam_config.ship_max_force;
            let fade = (1.0
                - forces.linear_velocity().length() / config.towing_boost_top_speed.max(1e-3))
            .max(0.0);
            forces.apply_force(away * config.towing_boost * fade * pull * pulling);
        }

        // Turn the hull: its spin follows a target turn rate, with an acceleration that
        // doesn't depend on the ship's mass, so each class turns as tuned.
        let omega = forces.angular_velocity();
        let max_accel = class_config.max_angular_accel;
        let target_rate = match input.steering {
            // `try_normalize` also rejects tiny (denormal) inputs, which make `angle_to` NaN.
            Steering::Absolute { thrust } => match thrust.try_normalize() {
                Some(thrust_direction) => {
                    let error = heading.angle_to(thrust_direction);
                    // No faster than it can still stop at the thrust direction.
                    let stopping_rate = (2.0 * max_accel * error.abs()).sqrt();
                    (config.heading_gain * error).clamp(-stopping_rate, stopping_rate)
                }
                // Not thrusting: keep the heading, just settle the spin.
                None => 0.0,
            },
            Steering::Relative { turn, .. } => turn * class_config.max_turn_rate,
        }
        .clamp(-class_config.max_turn_rate, class_config.max_turn_rate);
        let angular_accel = (config.turn_gain * (target_rate - omega)).clamp(-max_accel, max_accel);
        forces.apply_angular_acceleration(angular_accel);

        // Brake: decelerate against the world frame without overshooting zero. Holding
        // the button engages it every tick rather than only on the press, so a held
        // brake works as before: it holds the ship still and brakes again after thrust.
        let v = forces.linear_velocity();
        let moving = v.length() > STOPPED_SPEED;
        let thrusting = input.steering.thrust_strength() > config.brake_cancel_thrust;
        let engaged = (input.brake || *brake == Brake::Engaged) && moving && !thrusting;
        brake.set_if_neq(if engaged {
            Brake::Engaged
        } else {
            Brake::Released
        });
        let mut brake_accel = Vec2::ZERO;
        // The brake's force stops an empty ship at `brake_accel`, a loaded one slower.
        let full_brake = config.brake_accel * config.empty_mass(class) / mass.0.max(1e-6);
        if engaged {
            let max_dv = full_brake * dt;
            brake_accel = if v.length() <= max_dv {
                -v / dt
            } else {
                -v.normalize() * full_brake
            };
            forces.apply_linear_acceleration(brake_accel);
        }

        // The brake counts as thrust of the same strength.
        let brake_fraction = brake_accel / full_brake.max(1e-6);
        propulsion.set_if_neq(Propulsion {
            linear: (thrust + brake_fraction).clamp_length_max(1.0),
            angular: angular_accel / max_accel.max(1e-6),
        });
    }
}

/// Point turrets along the aim. Without aim they keep their angle.
pub(crate) fn turn_turrets(
    mut ships: Query<(&ShipInput, &mut Turret), (With<Ship>, Without<ShipInactive>)>,
) {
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
        commands
            .entity(event.entity)
            .insert(ShipInactive::Destroyed {
                at: position.0,
                respawn_tick: config.respawn_tick(tick.0, settings.death_rule),
            });
    }
}

pub(crate) fn respawn_ships(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut rng: ResMut<SimRng>,
    arena: Res<ArenaConfig>,
    canister_config: Res<crate::canister::CanisterConfig>,
    spatial: SpatialQuery,
    mut ships: Query<(
        Entity,
        &ShipInactive,
        &mut Health,
        &mut Shield,
        &mut Turret,
        &mut CanisterDeployer,
        &mut LinearVelocity,
        &mut AngularVelocity,
    )>,
) {
    for (entity, inactive, mut health, mut shield, mut turret, mut deployer, mut lin, mut ang) in
        &mut ships
    {
        if inactive
            .respawn_tick()
            .is_none_or(|respawn_tick| tick.0 < respawn_tick)
        {
            continue;
        }
        lin.0 = Vec2::ZERO;
        ang.0 = 0.0;
        let spawn = find_free_spot(&mut rng, &spatial, arena.radius * 0.8, 4.0);
        health.current = health.max;
        shield.charge = shield.max;
        *turret = Turret::default();
        deployer.stock = canister_config.stock;
        // Position/Rotation are written via commands: SpatialQuery already reads them.
        commands.entity(entity).remove::<ShipInactive>().insert((
            Position(spawn),
            Rotation::IDENTITY,
            Transform::from_translation(spawn.extend(0.0)),
        ));
    }
}

/// Random point within `radius` of the origin with no collider within `clearance`.
pub fn find_free_spot(
    rng: &mut SimRng,
    spatial: &SpatialQuery,
    radius: f32,
    clearance: f32,
) -> Vec2 {
    use rand::RngExt;
    let probe = Collider::circle(clearance);
    let filter = SpatialQueryFilter::default();
    let mut candidate = Vec2::ZERO;
    for _ in 0..32 {
        candidate = Vec2::from_angle(rng.random_range(0.0..std::f32::consts::TAU))
            * rng.random_range(0.0..1.0f32).sqrt()
            * radius;
        if spatial
            .shape_intersections(&probe, candidate, 0.0, &filter)
            .is_empty()
        {
            break;
        }
    }
    candidate
}

/// Physics follows the `ShipInactive` marker (also when the netcode adds or removes it
/// during replication or rollback).
fn disable_destroyed_physics(trigger: On<Add<ShipInactive>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert((RigidBodyDisabled, ColliderDisabled));
}

/// `Remove` also fires when the ship is despawned, and the command then runs after the
/// despawn, so it must tolerate a missing entity.
fn enable_respawned_physics(trigger: On<Remove<ShipInactive>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .try_remove::<(RigidBodyDisabled, ColliderDisabled)>();
}
