use avian2d::prelude::*;
use bevy::{
    ecs::{query::QueryData, system::SystemParam},
    prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::ai::{AiConfig, AiPilot};
use crate::beam::{BeamConfig, TractorBeam};
use crate::canister::CanisterConfig;
use crate::canister_mount::CanisterMounts;
use crate::clamp::{Clamp, ClampConfig, ClampPose, approach_thrust};
use crate::collision_assist::{
    AssistedShip, CollisionAssist, CollisionAssistConfig, assisted_acceleration,
    switch_collision_assist,
};
use crate::crystal::Crystals;
use crate::drill::UnitProgress;
use crate::fitting::Fitting;
use crate::guards::GuardShip;
use crate::health::{Destroyed, Health, Shield};
use crate::hold::{Hold, HoldConfig, kilograms};
use crate::input::{PointHeading, PreviousShipInput, ShipInput, Steering};
use crate::item::ItemUse;
use crate::light::{Exposure, Observable, Sight};
use crate::loadout::{Haul, Loadout, TakenIn};
use crate::match_loop::{DeathRule, MatchSettings, MatchState, RunningMatch};
use crate::obstacle::Obstacles;
use crate::part_damage::PartConditions;
use crate::rng::SimRng;
use crate::salvage::Salvage;
use crate::ship_color::ShipColor;
use crate::ship_stats::{DirectionalThrust, ModuleConfig, ShipOutput, ShipStats};
use crate::tally::Tally;
use crate::transport::BeaconCharge;
use crate::turn_assist::{
    EnginePush, HullTurn, TurnAssist, TurnAssistConfig, TurnController, TurningShip, check_turn,
    switch_turn_assist,
};
use crate::weapon::Weapons;
use crate::weld::Welded;
use crate::{
    SimRole, SimSet, SimTick,
    arena::{ArenaConfig, ArenaPart},
    is_authoritative,
};

/// A player- or AI-controlled ship. Local forward is `+Y`.
///
/// Built from its [`Fitting`], which gives it its [`ShipStats`]. The hull (the body's
/// `Rotation`) turns as the [`Steering`] says; the [`Turret`] on top faces the aim.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
#[require(
    Fitting,
    ShipColor,
    ShipInput,
    PreviousShipInput,
    Propulsion,
    Brake,
    ShipControls,
    CollisionAssist,
    TurnAssist,
    HullTurn,
    Turret,
    Weapons,
    TractorBeam,
    Hold,
    CanisterMounts,
    ItemUse,
    Salvage,
    Loadout,
    TakenIn,
    Haul,
    Tally,
    BeaconCharge,
    Clamp,
    UnitProgress,
    Observable,
    Exposure,
    Sight,
    PartConditions
)]
pub struct Ship;

/// Whether a ship answers its pilot.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[reflect(Component)]
pub enum ShipControls {
    #[default]
    Online,
    /// Hit by an EMP ([`crate::explosion::EmpPulse`]): the ship drifts and spins on as it
    /// was, and does nothing its pilot asks, until `until_tick`.
    Disabled { until_tick: u64 },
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
    /// Thrust plus brake (the collision assist's too), in world space, length `<= 1` (1 is
    /// the ship's forward thrust).
    pub linear: Vec2,
    /// Turning by the gyros and manoeuvring jets, in `-1..=1` (1 is the ship's turning
    /// torque, counter-clockwise).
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
    /// `respawn_tick` is `None` if it is out until the next match: with permadeath, but for
    /// AI ships with time for another run ([`AiConfig::next_run`]).
    Destroyed { at: Vec2, respawn_tick: Option<u64> },
    /// In the arms of its transport, which is on its way out of the arena. The run ends
    /// with [`ShipInactive::Extracted`] once it leaves, or [`ShipInactive::Destroyed`] if
    /// it is shot down first.
    Aboard,
    /// Ended the run by leaving on a transport, banking `banked`.
    Extracted {
        banked: Crystals,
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
    /// While the beam pulls a load, the engines push this much harder against the rope, as
    /// a share of its pull (below 1). Only thrust away from the anchor counts, and the boost
    /// pushes straight away from it, so it moves the load but can't spin the ship up around
    /// it. Against a load much heavier than the ship, thrust grows to about
    /// `forward thrust / (1 - towing_boost)`.
    pub towing_boost: f32,
    /// The boost fades out as the ship speeds up and is gone at this speed (m/s): it gets
    /// heavy loads going, but hurled rocks reach no higher speeds than before.
    pub towing_boost_top_speed: f32,
    pub linear_damping: f32,
    pub angular_damping: f32,
    /// Turning: the hull's spin follows a target turn rate with this gain (1/s), as fast
    /// as the ship's turning torque allows ([`ShipOutput::turn_torque`]).
    /// [`Steering::Absolute`] and [`Steering::Point`] set the target from the angle left to
    /// the thrust direction,
    /// times `heading_gain` (1/s).
    pub turn_gain: f32,
    pub heading_gain: f32,
    /// The fastest a ship turns is the rate it reaches after turning this far (rad) at its
    /// full angular acceleration, so a ship that is slow to start turning also turns
    /// slowly: `√(2 · turn_spin_up · acceleration)`.
    pub turn_spin_up: f32,
    /// Braking deceleration (m/s²) of an empty ship, applied against the current velocity.
    /// The brake is a force, so a loaded ship brakes more slowly.
    pub brake_accel: f32,
    /// Thrust input (stick fraction) above which thrust cancels the brake.
    pub brake_cancel_thrust: f32,
    pub max_shield: f32,
    pub respawn_ticks: u32,
}

impl Default for ShipConfig {
    fn default() -> Self {
        Self {
            towing_boost: TOWING_BOOST,
            towing_boost_top_speed: 20.0,
            linear_damping: 0.05,
            angular_damping: 0.5,
            turn_gain: 36.0,
            heading_gain: 11.0,
            turn_spin_up: 0.25,
            brake_accel: 30.0,
            brake_cancel_thrust: 0.1,
            max_shield: 100.0,
            respawn_ticks: 192,
        }
    }
}

impl ShipConfig {
    /// The fastest a ship turns (rad/s) that starts turning with `angular_acceleration`
    /// (rad/s²): see [`ShipConfig::turn_spin_up`].
    pub fn top_turn_rate(&self, angular_acceleration: f32) -> f32 {
        (2.0 * self.turn_spin_up * angular_acceleration).sqrt()
    }
}

/// Tells when ships whose run ends come back.
#[derive(SystemParam)]
pub(crate) struct NextRuns<'w, 's> {
    tick: Res<'w, SimTick>,
    config: Res<'w, ShipConfig>,
    ai_config: Res<'w, AiConfig>,
    settings: Res<'w, MatchSettings>,
    running: Res<'w, RunningMatch>,
    guards: Query<'w, 's, (), With<GuardShip>>,
    pilots: Query<'w, 's, (), With<AiPilot>>,
}

impl NextRuns<'_, '_> {
    /// When `ship`, whose run ends now, comes back, if it does: every ship in a respawn match,
    /// and in a permadeath match an AI pilot's while there is time for another run
    /// ([`AiConfig::next_run`]). The Guards send new ships instead (PLAN §9.4).
    pub(crate) fn respawn_tick(&self, ship: Entity) -> Option<u64> {
        if self.guards.contains(ship) {
            return None;
        }
        match self.settings.death_rule {
            DeathRule::Respawn => Some(self.tick.0 + self.config.respawn_ticks as u64),
            DeathRule::Permadeath => {
                let next_run = self.ai_config.next_run?;
                let starts_at = self.tick.0 + next_run.after_ticks as u64;
                let in_time =
                    starts_at + next_run.least_left_ticks as u64 <= self.running.end_tick();
                (self.pilots.contains(ship) && in_time).then_some(starts_at)
            }
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Ship>()
        .register_type::<Fitting>()
        .register_type::<ShipStats>()
        .register_type::<Turret>()
        .register_type::<Propulsion>()
        .register_type::<Brake>()
        .register_type::<ShipControls>()
        .register_type::<ShipConfig>()
        .register_type::<CollisionAssist>()
        .register_type::<CollisionAssistConfig>()
        .register_type::<TurnAssist>()
        .register_type::<TurnAssistConfig>()
        .register_type::<HullTurn>()
        .register_type::<ModuleConfig>()
        .init_resource::<ShipConfig>()
        .init_resource::<CollisionAssistConfig>()
        .init_resource::<TurnAssistConfig>()
        .init_resource::<ModuleConfig>()
        .add_systems(
            FixedUpdate,
            cut_disabled_controls
                .in_set(SimSet::Input)
                .after(crate::input::sanitize_inputs),
        )
        .add_systems(
            FixedUpdate,
            (
                apply_damping_config,
                rebuild_ships.run_if(resource_changed::<ModuleConfig>),
                weigh_holds,
                (switch_collision_assist, switch_turn_assist).run_if(is_authoritative),
                fly_ships,
                turn_turrets,
            )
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
        .add_observer(build_ship)
        .add_observer(disable_destroyed_physics)
        .add_observer(enable_respawned_physics);
}

/// Spawn a ship with the medium stock fitting; insert another [`Fitting`] to change it.
/// Physics comes with the fitting ([`build_ship`]). Visuals and controls are added by the
/// client.
pub fn spawn_ship(commands: &mut Commands, config: &ShipConfig, position: Vec2) -> Entity {
    commands
        .spawn((
            Name::new("Ship"),
            Ship,
            Shield::new(config.max_shield),
            Position(position),
            Rotation::IDENTITY,
            Transform::from_translation(position.extend(0.0)),
        ))
        .id()
}

/// The stats and physics of a ship built from `fitting`. They follow from the fitting, so
/// they aren't networked: every side adds them when the fitting arrives ("blueprint"
/// pattern).
pub fn ship_physics(
    stats: ShipStats,
    config: &ShipConfig,
    modules: &ModuleConfig,
) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        stats.collider(modules),
        // The modules' numbers, not the collider's shape: `weigh_holds` adds the cargo.
        Mass(stats.mass),
        NoAutoMass,
        AngularInertia(stats.angular_inertia),
        NoAutoAngularInertia,
        CenterOfMass(stats.center_of_mass),
        NoAutoCenterOfMass,
        LinearDamping(config.linear_damping),
        AngularDamping(config.angular_damping),
        SleepingDisabled,
        stats,
    )
}

/// A ship's stats, collider and mass follow its fitting, on every side (spawned, changed,
/// or replicated), and so does the size of its hold. The authority puts its parts into the
/// condition its loadout has them in; a client takes over what the server says.
#[allow(clippy::type_complexity)]
fn build_ship(
    trigger: On<Insert<Fitting>>,
    role: Res<SimRole>,
    config: Res<ShipConfig>,
    modules: Res<ModuleConfig>,
    mut ships: Query<
        (
            &Fitting,
            &Loadout,
            &mut PartConditions,
            &mut Hold,
            &mut CanisterMounts,
        ),
        With<Ship>,
    >,
    mut commands: Commands,
) {
    if let Ok((fitting, loadout, mut conditions, mut hold, mut mounts)) =
        ships.get_mut(trigger.entity)
    {
        let stats = ShipStats::new(fitting, &modules);
        if role.is_authoritative() {
            *conditions = PartConditions::of_fitted(&stats, &loadout.fitting.conditions());
            commands
                .entity(trigger.entity)
                .insert(Health::new(stats.main_strength));
        }
        let output = stats.output(&conditions, &modules);
        hold.set_capacity(output.hold_capacity_grams);
        mounts.set_count(stats.canister_mounts.len());
        commands
            .entity(trigger.entity)
            .insert((ship_physics(stats, &config, &modules), output));
    }
}

/// Module numbers edited live: every ship is rebuilt with them.
pub(crate) fn rebuild_ships(
    config: Res<ShipConfig>,
    modules: Res<ModuleConfig>,
    mut ships: Query<
        (
            Entity,
            &Fitting,
            &PartConditions,
            &mut Hold,
            &mut CanisterMounts,
        ),
        With<Ship>,
    >,
    mut commands: Commands,
) {
    if modules.is_added() {
        return;
    }
    for (ship, fitting, conditions, mut hold, mut mounts) in &mut ships {
        let stats = ShipStats::new(fitting, &modules);
        let output = stats.output(conditions, &modules);
        hold.set_capacity(output.hold_capacity_grams);
        mounts.set_count(stats.canister_mounts.len());
        commands
            .entity(ship)
            .insert((ship_physics(stats, &config, &modules), output));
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

/// A ship weighs its modules plus its hold's load, spread over the ship like its modules,
/// plus the canisters on its mounts, where they hang. Set every tick from the hold and the
/// mounts, so a rollback that restores them restores the mass with them.
pub(crate) fn weigh_holds(
    config: Res<HoldConfig>,
    canister_config: Res<CanisterConfig>,
    mut ships: Query<
        (
            &ShipStats,
            &Hold,
            &CanisterMounts,
            &mut Mass,
            &mut AngularInertia,
        ),
        With<Ship>,
    >,
) {
    for (stats, hold, mounts, mut mass, mut inertia) in &mut ships {
        let loaded = stats.mass + kilograms(hold.load_grams(&config));
        let (mounted_mass, mounted_inertia) =
            mounts.mass_and_inertia(stats, &canister_config, &config);
        mass.set_if_neq(Mass(loaded + mounted_mass));
        inertia.set_if_neq(AngularInertia(
            stats.angular_inertia * loaded / stats.mass + mounted_inertia,
        ));
    }
}

/// Disabled ships get no input: everything the pilot holds is let go, the lights included.
fn cut_disabled_controls(
    tick: Res<SimTick>,
    mut ships: Query<(&mut ShipControls, &mut ShipInput)>,
) {
    for (mut controls, mut input) in &mut ships {
        match *controls {
            ShipControls::Online => {}
            ShipControls::Disabled { until_tick } if tick.0 >= until_tick => {
                *controls = ShipControls::Online;
            }
            ShipControls::Disabled { .. } => {
                input.set_if_neq(ShipInput::default());
            }
        }
    }
}

/// See [`ShipConfig::towing_boost`].
const TOWING_BOOST: f32 = 0.75;

/// Below this speed (m/s) a ship counts as stopped, which releases the brake.
const STOPPED_SPEED: f32 = 1e-3;
/// Below this spin (rad/s) so does the rock it is clamped to.
const STOPPED_SPIN: f32 = 1e-3;

/// A rock a ship may be clamped to, with what its engines have to push. Rocks are never ships,
/// which `fly_ships` writes to.
#[derive(QueryData)]
pub(crate) struct ClampedRock {
    position: &'static Position,
    rotation: &'static Rotation,
    linear_velocity: &'static LinearVelocity,
    angular_velocity: &'static AngularVelocity,
    mass: &'static ComputedMass,
    inertia: &'static ComputedAngularInertia,
    center_of_mass: &'static ComputedCenterOfMass,
}

/// What a ship's engines move: the ship alone, or as one with the rock it is clamped to.
struct PushedBody {
    /// kg.
    mass: f32,
    /// kg·m², about the common centre of mass.
    inertia: f32,
    /// From the common centre of mass to the ship's, where its thrust pushes.
    lever: Vec2,
}

impl PushedBody {
    fn ship(mass: f32, inertia: f32) -> Self {
        Self {
            mass,
            inertia,
            lever: Vec2::ZERO,
        }
    }

    /// `ship`, its centre of mass at `ship_center`, welded to `rock`.
    fn with_rock(ship: Self, ship_center: Vec2, rock: &ClampedRockItem) -> Self {
        let rock_center = rock.position.0 + *rock.rotation * rock.center_of_mass.0;
        let rock_mass = rock.mass.value();
        let mass = ship.mass + rock_mass;
        let center = (ship_center * ship.mass + rock_center * rock_mass) / mass;
        Self {
            mass,
            inertia: ship.inertia
                + rock.inertia.value()
                + ship.mass * ship_center.distance_squared(center)
                + rock_mass * rock_center.distance_squared(center),
            lever: ship_center - center,
        }
    }

    /// The mass (kg) a force along the unit vector `direction` at the ship finds itself up
    /// against: less than all of it if it pushes past the centre, which gives way by turning.
    fn mass_along(&self, direction: Vec2) -> f32 {
        let arm = self.lever.perp_dot(direction);
        self.mass / (1.0 + self.mass * arm * arm / self.inertia.max(1e-6))
    }
}

/// Fly every ship as its pilot steers.
///
/// Clamped to a rock, the engines push ship and rock as one. The hull can't turn by itself
/// there, so steering means something else than in free flight:
/// - **Thrust** pushes where it does in free flight: with [`Steering::Absolute`] and
///   [`Steering::Point`] in the stick's direction, with [`Steering::Relative`] along the hull.
///   A force moves the common centre of mass its own way wherever it acts, so the rock goes
///   where the stick points, whichever side of it the ship sits on.
/// - **The gyros** hold the rock's heading instead of turning the hull into the thrust. That
///   would swing a heavy rock round for nothing: it is no faster for facing its course. Only
///   [`Steering::Relative`]'s turn, which the pilot asks for by itself, turns the rock.
/// - **The brake** stops ship and rock, their spin too.
/// - **Hands off,** engines and gyros are idle, also when the rock spins: the ship is quiet
///   and dark while it drills or hides.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn fly_ships(
    config: Res<ShipConfig>,
    beam_config: Res<BeamConfig>,
    clamp_config: Res<ClampConfig>,
    assist_config: Res<CollisionAssistConfig>,
    turn_assist_config: Res<TurnAssistConfig>,
    obstacles: Obstacles,
    time: Res<Time>,
    mut ships: Query<
        (
            (&ShipStats, &ShipOutput),
            &ShipInput,
            &TractorBeam,
            &Mass,
            &AngularInertia,
            &mut Propulsion,
            &mut Brake,
            &Clamp,
            &ShipControls,
            (&CollisionAssist, &TurnAssist, &mut HullTurn, &Collider),
            Forces,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    targets: Query<(&Position, &Rotation)>,
    rocks: Query<ClampedRock, Without<Ship>>,
) {
    let dt = time.delta_secs().max(1e-6);

    for (
        (stats, output),
        input,
        beam,
        mass,
        inertia,
        mut propulsion,
        mut brake,
        clamp,
        controls,
        (assist, turn_assist, mut hull_turn, collider),
        mut forces,
    ) in &mut ships
    {
        // No engines, no gyros, no brake: it drifts and spins on.
        if let ShipControls::Disabled { .. } = controls {
            propulsion.set_if_neq(Propulsion::default());
            hull_turn.set_if_neq(HullTurn::Free);
            brake.set_if_neq(Brake::Released);
            continue;
        }
        // Its transport reels it in (`crate::docking`): the engines rest.
        if beam.docks_with().is_some() {
            propulsion.set_if_neq(Propulsion::default());
            hull_turn.set_if_neq(HullTurn::Free);
            brake.set_if_neq(Brake::Released);
            continue;
        }
        let heading = forces.rotation() * Vec2::Y;
        // Thrust in world space, as a share of the undamaged ship's forward thrust, and the
        // torque it turns the ship with where its nozzles sit off the centre of mass.
        let full_thrust = stats.whole.forward.force.max(1e-6);
        // With what it carries (`weigh_holds`).
        let inertia = inertia.0;
        let max_accel = output.turn_torque / inertia.max(1e-6);
        let max_turn_rate = config.top_turn_rate(max_accel);
        let turn_controller = TurnController {
            turn_gain: config.turn_gain,
            heading_gain: config.heading_gain,
            max_acceleration: max_accel,
            max_rate: max_turn_rate,
        };
        let turn_towards = |direction: Vec2| match direction.try_normalize() {
            // `try_normalize` also rejects tiny (denormal) inputs, which make `angle_to` NaN.
            Some(direction) => turn_controller.rate_towards(heading.angle_to(direction)),
            // No direction: keep the heading, just settle the spin.
            None => 0.0,
        };
        // Approaching a rock to clamp onto, the ship flies itself (the player's thrust and
        // brake do nothing), nose to the rock.
        let approach = match *clamp {
            Clamp::Approaching {
                rock, spot, normal, ..
            } => rocks.get(rock).ok().map(|rock| {
                let pose = ClampPose::new(
                    spot,
                    normal,
                    clamp_config.standoff(stats),
                    Isometry2d::new(rock.position.0, Rot2::from(*rock.rotation)),
                );
                let pose_velocity = rock.linear_velocity.0
                    + rock.angular_velocity.0 * (pose.position - rock.position.0).perp();
                let thrust = approach_thrust(
                    &clamp_config,
                    forces.position(),
                    forces.linear_velocity(),
                    pose,
                    pose_velocity,
                    mass.0,
                    output.forward.force,
                );
                ShipInput {
                    steering: Steering::Relative {
                        thrust: forces.rotation().inverse() * thrust,
                        turn: turn_towards(pose.facing) / max_turn_rate.max(1e-6),
                    },
                    brake: false,
                    ..*input
                }
            }),
            Clamp::Open
            | Clamp::Gripping { .. }
            | Clamp::Clamped { .. }
            | Clamp::Releasing { .. } => None,
        };
        // A brake left on would brake the rock once clamped.
        if approach.is_some() {
            brake.set_if_neq(Brake::Released);
        }
        let input = approach.as_ref().unwrap_or(input);
        // Thrust in the hull's frame, pushed by the engines that point that way: the main
        // engine forwards, the retros backwards, the side jets sideways.
        let hull_thrust = |local: Vec2, rotation: Rot2| {
            let along = if local.y < 0.0 {
                output.reverse
            } else {
                output.forward
            };
            let force = Vec2::new(local.x * output.strafe.force, local.y * along.force);
            let torque = local.x * output.strafe.torque + local.y.abs() * along.torque;
            (rotation * force / full_thrust, torque)
        };
        let engine_thrust = |rotation: Rot2| {
            let (thrust, torque) = match input.steering {
                // The engines push wherever the stick says while the hull turns that way, as
                // far as they and the jets still can.
                Steering::Absolute { thrust } => {
                    let local = rotation.inverse() * thrust;
                    let force = local * any_way_force(local, output, &stats.whole);
                    (
                        rotation * force / full_thrust,
                        thrust.length() * output.forward.torque,
                    )
                }
                Steering::Relative { thrust, .. } => hull_thrust(thrust, rotation),
                Steering::Point { thrust, .. } => {
                    hull_thrust(rotation.inverse() * thrust, rotation)
                }
            };
            // With an engine gone on one side, the others may turn the ship harder than it can
            // counter: then they push only as hard as it can hold its heading against.
            let holdable = HOLDABLE_TORQUE * output.turn_torque;
            let throttle = (holdable / torque.abs().max(1e-6)).min(1.0);
            (thrust * throttle, torque * throttle)
        };
        let (thrust, thrust_torque) = engine_thrust(forces.rotation());
        if thrust != Vec2::ZERO {
            forces.apply_force(thrust * full_thrust);
        }
        let mut boost_accel = Vec2::ZERO;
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
            let boost = away * config.towing_boost * fade * pull * pulling;
            forces.apply_force(boost);
            boost_accel = boost / mass.0.max(1e-6);
        }

        // Braking takes thrusters: what is left of them, nothing without any.
        let thrust_left = output.thrust_left(&stats.whole);
        let full_accel = full_thrust / mass.0.max(1e-6);
        let omega = forces.angular_velocity();
        // Turning towards the thrust by itself, the hull waits while an obstacle is in the
        // way. Like for the collision assist, what the beam holds is none.
        let follow_thrust = |thrust: Vec2| {
            let (TurnAssist::On, Ok(direction)) = (turn_assist, Dir2::new(thrust)) else {
                return (turn_towards(thrust), HullTurn::Free);
            };
            let ship = TurningShip {
                collider,
                position: forces.position(),
                rotation: forces.rotation(),
                velocity: forces.linear_velocity(),
                spin: omega,
                center_of_mass: stats.center_of_mass,
                hull_reach: stats.hull_reach(),
                controller: turn_controller,
                direction,
                hull_turn: *hull_turn,
                stopping_gap: match assist {
                    CollisionAssist::On if thrust_left > 0.0 => assist_config.gap,
                    CollisionAssist::On | CollisionAssist::Off => 0.0,
                },
            };
            let engines = |rotation: Rot2| {
                let (thrust, torque) = engine_thrust(rotation);
                EnginePush {
                    acceleration: thrust * full_accel,
                    spin_acceleration: torque / inertia.max(1e-6),
                }
            };
            let ignored = beam.target();
            match check_turn(&turn_assist_config, &obstacles, &ship, engines, ignored, dt) {
                HullTurn::Free => (turn_towards(thrust), HullTurn::Free),
                HullTurn::Blocked => (0.0, HullTurn::Blocked),
            }
        };
        // Clamped on, the engines move the rock with the ship.
        let ship_alone = PushedBody::ship(mass.0, inertia);
        let clamped_to = clamp.weld().and_then(|weld| rocks.get(weld.asteroid).ok());
        let pushed = match &clamped_to {
            None => ship_alone,
            Some(rock) => {
                let center = forces.position() + forces.rotation() * stats.center_of_mass;
                PushedBody::with_rock(ship_alone, center, rock)
            }
        };

        // Brake: decelerate against the world frame without overshooting zero. Holding
        // the button engages it every tick rather than only on the press, so a held
        // brake works as before: it holds the ship still and brakes again after thrust.
        let v = forces.linear_velocity();
        // Only a rock needs its spin braked: a free hull settles its own.
        let spinning_rock = clamped_to.is_some() && omega.abs() > STOPPED_SPIN;
        // Without thrusters nothing slows the ship, but the gyros still stop a rock's spin.
        let moving = (v.length() > STOPPED_SPEED && thrust_left > 0.0) || spinning_rock;
        let thrusting = input.steering.thrust_strength() > config.brake_cancel_thrust;
        let engaged = (input.brake || *brake == Brake::Engaged) && moving && !thrusting;
        brake.set_if_neq(if engaged {
            Brake::Engaged
        } else {
            Brake::Released
        });

        // Turn the hull; clamped on, turn the rock with it, or steady it: see above.
        let inertia_share = inertia / pushed.inertia;
        let turn_controller = match &clamped_to {
            None => turn_controller,
            Some(_) => {
                let max_acceleration = turn_controller.max_acceleration * inertia_share;
                TurnController {
                    max_acceleration,
                    max_rate: config.top_turn_rate(max_acceleration),
                    ..turn_controller
                }
            }
        };
        let (target_rate, turn_outcome) = match input.steering {
            Steering::Absolute { .. } | Steering::Point { .. } if clamped_to.is_some() => {
                (0.0, HullTurn::Free)
            }
            Steering::Absolute { thrust }
            | Steering::Point {
                thrust,
                heading: PointHeading::FollowThrust,
            } => follow_thrust(thrust),
            Steering::Point {
                heading: PointHeading::Hold,
                ..
            } => (0.0, HullTurn::Free),
            Steering::Relative { turn, .. } => (turn * turn_controller.max_rate, HullTurn::Free),
        };
        hull_turn.set_if_neq(turn_outcome);
        let gyros_work =
            clamped_to.is_none() || engaged || thrust != Vec2::ZERO || target_rate != 0.0;
        // Off-centre thrust turns the ship too; the gyros and jets make up the difference.
        let thrust_accel = thrust_torque / inertia.max(1e-6);
        let turning = if gyros_work {
            let swing = thrust_accel * inertia_share
                + pushed.lever.perp_dot(thrust * full_thrust) / pushed.inertia.max(1e-6);
            turn_controller.acceleration(target_rate, omega, swing)
        } else {
            0.0
        };
        forces.apply_angular_acceleration(thrust_accel + turning / inertia_share);

        let mut brake_accel = Vec2::ZERO;
        // The brake's force stops an empty ship at `brake_accel`, a loaded one slower, and one
        // clamped to a rock slower still.
        let braked_mass = pushed.mass_along(v.normalize_or_zero());
        let full_brake = config.brake_accel * stats.mass / braked_mass.max(1e-6);
        if engaged && v != Vec2::ZERO {
            let braking = full_brake * thrust_left;
            let max_dv = braking * dt;
            brake_accel = if v.length() <= max_dv {
                -v / dt
            } else {
                -v.normalize() * braking
            };
            forces.apply_linear_acceleration(brake_accel * (braked_mass / mass.0));
        }

        // The brake counts as thrust of the same strength.
        let brake_fraction = brake_accel / full_brake.max(1e-6);
        let mut linear = thrust + brake_fraction;

        // The assist takes over from the pilot's thrust and brake where they lead into an
        // obstacle. What the beam holds is no obstacle. An approach to clamp on flies in
        // closer than it allows; clamped on, the ship pushes its rock wherever it likes. It
        // brakes with the thrusters that are left, like the pilot.
        let assisted = match (assist, clamp) {
            (CollisionAssist::On, Clamp::Open) if thrust_left > 0.0 => {
                let ship = AssistedShip {
                    collider,
                    position: forces.position(),
                    rotation: forces.rotation(),
                    velocity: v,
                    acceleration: thrust * full_accel + boost_accel + brake_accel,
                    full_brake: full_brake * thrust_left,
                };
                assisted_acceleration(&assist_config, &obstacles, &ship, beam.target(), dt)
                    .map(|acceleration| (acceleration, ship.acceleration))
            }
            (CollisionAssist::Off, _)
            | (
                CollisionAssist::On,
                Clamp::Open
                | Clamp::Approaching { .. }
                | Clamp::Gripping { .. }
                | Clamp::Clamped { .. }
                | Clamp::Releasing { .. },
            ) => None,
        };
        if let Some((acceleration, asked)) = assisted {
            forces.apply_linear_acceleration(acceleration - asked);
            linear = acceleration / full_accel.max(1e-6);
        }
        propulsion.set_if_neq(Propulsion {
            linear: linear.clamp_length_max(1.0),
            angular: turning / turn_controller.max_acceleration.max(1e-6),
        });
    }
}

/// The share of its turning torque a ship lets off-centre thrust use up, so it keeps some to
/// turn with.
const HOLDABLE_TORQUE: f32 = 0.8;

/// The force (N) along each of the ship's axes that [`Steering::Absolute`] pushes with
/// towards ship-local `local`. A whole ship pushes any way as hard as forwards, a liberty of
/// that steering: its main engines and the thrusters that way do it together, so what either
/// lost is missing. Without the engines, only the thrusters that way push, with what they
/// have.
fn any_way_force(local: Vec2, output: &ShipOutput, whole: &ShipOutput) -> Vec2 {
    let left = |now: DirectionalThrust, whole: DirectionalThrust| {
        (now.force / whole.force.max(1e-6)).min(1.0)
    };
    let engines_left = left(output.forward, whole.forward);
    let force = |now: DirectionalThrust, undamaged: DirectionalThrust| {
        let together = whole.forward.force * left(now, undamaged);
        now.force.lerp(together, engines_left)
    };
    let along = if local.y < 0.0 {
        force(output.reverse, whole.reverse)
    } else {
        output.forward.force
    };
    Vec2::new(force(output.strafe, whole.strafe), along)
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

pub(crate) fn destroy_ships(
    mut commands: Commands,
    mut destroyed: MessageReader<Destroyed>,
    next_runs: NextRuns,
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
                respawn_tick: next_runs.respawn_tick(event.entity),
            });
    }
}

pub(crate) fn respawn_ships(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut rng: ResMut<SimRng>,
    arena: Res<ArenaConfig>,
    field: Res<crate::asteroid::AsteroidFieldConfig>,
    spatial: SpatialQuery,
    hazards: Query<
        &Position,
        Or<(
            With<crate::mine::Mine>,
            With<crate::seeker::Seeker>,
            With<crate::grappler::Grappler>,
        )>,
    >,
    in_play: Query<&Position, (With<Ship>, Without<ShipInactive>)>,
    mut ships: Query<(
        Entity,
        &ShipInactive,
        (&mut Health, &mut PartConditions),
        &mut Shield,
        (&mut Turret, &mut ShipControls),
        &mut LinearVelocity,
        &mut AngularVelocity,
        &mut CanisterMounts,
        &Fitting,
        &Loadout,
    )>,
) {
    for (
        entity,
        inactive,
        (mut health, mut conditions),
        mut shield,
        (mut turret, mut controls),
        mut lin,
        mut ang,
        mut mounts,
        fitting,
        loadout,
    ) in &mut ships
    {
        if inactive
            .respawn_tick()
            .is_none_or(|respawn_tick| tick.0 < respawn_tick)
        {
            continue;
        }
        lin.0 = Vec2::ZERO;
        ang.0 = 0.0;
        // Clear of the other ships like of the hazards, so nobody appears next to one.
        let hazards: Vec<Vec2> = hazards
            .iter()
            .chain(&in_play)
            .map(|position| position.0)
            .collect();
        let spawn = find_free_spot(
            &mut rng,
            &spatial,
            &arena,
            4.0,
            &hazards,
            field.hazard_clearance,
        );
        health.current = health.max;
        conditions.restore_all();
        shield.charge = shield.max;
        *turret = Turret::default();
        *controls = ShipControls::default();
        // A run ends with the mounts emptied (destroyed or docked); this only makes sure.
        mounts.release_all();
        // Position/Rotation are written via commands: SpatialQuery already reads them.
        commands.entity(entity).remove::<ShipInactive>().insert((
            Position(spawn),
            Rotation::IDENTITY,
            Transform::from_translation(spawn.extend(0.0)),
        ));
        // The run that ended took its own modules (out, or lost): back to the free fitting.
        let comes_back_with = loadout.fitting.fitting();
        if *fitting != comes_back_with {
            commands.entity(entity).insert(comes_back_with);
        }
    }
}

/// Random point in the asteroid field with no collider within `clearance` and no
/// hazard within `hazard_clearance`. If none turns up, the free point farthest from the
/// hazards.
pub fn find_free_spot(
    rng: &mut SimRng,
    spatial: &SpatialQuery,
    arena: &ArenaConfig,
    clearance: f32,
    hazards: &[Vec2],
    hazard_clearance: f32,
) -> Vec2 {
    let probe = Collider::circle(clearance);
    let filter = SpatialQueryFilter::default();
    let mut best: Option<(Vec2, f32)> = None;
    let mut candidate = Vec2::ZERO;
    for _ in 0..32 {
        candidate = arena.random_point(ArenaPart::Field, clearance, rng);
        if !spatial
            .shape_intersections(&probe, candidate, 0.0, &filter)
            .is_empty()
        {
            continue;
        }
        let hazard_distance = nearest_distance(candidate, hazards);
        if hazard_distance > hazard_clearance {
            return candidate;
        }
        if best.is_none_or(|(_, distance)| hazard_distance > distance) {
            best = Some((candidate, hazard_distance));
        }
    }
    best.map_or(candidate, |(spot, _)| spot)
}

/// How far `point` is from the nearest of `others` (infinitely far from none).
pub(crate) fn nearest_distance(point: Vec2, others: &[Vec2]) -> f32 {
    others
        .iter()
        .map(|other| other.distance(point))
        .fold(f32::INFINITY, f32::min)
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
