//! Send rate of bodies that only drift (rocks, pickups, derelicts, loose canisters): nothing in them pushes,
//! so while nothing else does either, their velocity stays the same (or decays by their
//! damping) and every client predicts them exactly. They are sent in every
//! [`NEAR_SEND_PERIOD`]th replication send until their velocity changes (a contact, a shot,
//! a beam, the arena boundary), then in every send for [`DISTURBED_TICKS`]. To a client none
//! of whose ships is within [`NEAR_RADIUS`], they are sent in every [`FAR_SEND_PERIOD`]th
//! send while they drift.
//!
//! The schedule is replicon's priority, 1 on the sends a body is due and 0 on the others.
//! Fractional priorities would add up from the last send the client *acknowledged*, so with
//! a few sends of latency a body would go out in every send until the ack arrives.
//!
//! lightyear takes a body missing from an update as unchanged, which would leave a drifting
//! one standing where it was last sent, and roll the client back on every update. So the
//! client fills in where the body drifted to ([`carry_drift_forward`]).
//!
//! A moored canister goes where what carries it does: the rock its machine stands on, or the
//! machine itself if that floats. It is sent as rarely as one that drifts, whatever pushes
//! what carries it, and the client fills in where that has taken it
//! ([`carry_moored_forward`]).

use avian2d::prelude::*;
use bevy::prelude::*;
use bevy_replicon::server::ServerSystems;
use bevy_replicon::server::server_tick::ServerTick;
use kyper_sim::TICK_HZ;
use kyper_sim::prelude::*;
use lightyear::prelude::server::ClientOf;
use lightyear::prelude::*;

/// A drifting body near a client's ships is in every this many replication sends.
pub const NEAR_SEND_PERIOD: u32 = 5;
/// The same for clients that are far away: they don't see it, and their prediction is right
/// anyway while it drifts.
pub const FAR_SEND_PERIOD: u32 = 20;
/// Beyond this distance (m) from all of a client's ships, a body is far for that client:
/// past the view and the lighting field around it (PLAN §7.4), with some margin.
pub const NEAR_RADIUS: f32 = 100.0;
/// How long (ticks) a body is sent in every send after its velocity last changed.
pub const DISTURBED_TICKS: u64 = 64;
/// Velocity changes below this (m/s, rad/s, plus the same share of the velocity) are float
/// noise or the difference between Avian's damping per substep and [`damped`], not a push.
const VELOCITY_EPSILON: f32 = 1e-4;

pub(crate) fn server_plugin(app: &mut App) {
    app.add_observer(add_drift::<Asteroid>)
        .add_observer(add_drift::<Pickup>)
        .add_observer(add_drift::<Derelict>)
        .add_observer(add_drift::<Canister>)
        .add_systems(FixedPostUpdate, detect_pushes.after(PhysicsSystems::Last))
        .add_systems(
            PostUpdate,
            schedule_sends
                .run_if(resource_changed::<ServerTick>)
                .before(ServerSystems::Send),
        );
}

pub(crate) fn client_plugin(app: &mut App) {
    app.add_systems(
        PreUpdate,
        (carry_drift_forward, carry_moored_forward)
            .chain()
            .after(ReplicationSystems::Receive)
            .before(RollbackSystems::Check)
            .run_if(resource_exists::<PredictionManager>),
    );
}

/// A drifting body's velocity at the previous tick, and until when it is disturbed.
#[derive(Component)]
struct Drift {
    linear: Vec2,
    angular: f32,
    disturbed_until: u64,
}

impl Drift {
    fn disturbed(&self, tick: SimTick) -> bool {
        tick.0 < self.disturbed_until
    }
}

fn add_drift<C: Component>(trigger: On<Add<C>>, mut commands: Commands) {
    commands.entity(trigger.entity).insert((
        Drift {
            linear: Vec2::ZERO,
            angular: 0.0,
            disturbed_until: 0,
        },
        ReplicatePriority(1.0),
    ));
}

type DriftingBody<'a> = (
    &'a mut Drift,
    &'a LinearVelocity,
    &'a AngularVelocity,
    Option<&'a LinearDamping>,
    Option<&'a AngularDamping>,
    Option<&'a Canister>,
);

fn detect_pushes(tick: Res<SimTick>, mut bodies: Query<DriftingBody>) {
    for (mut drift, linear, angular, linear_damping, angular_damping, canister) in &mut bodies {
        let expected_linear =
            drift.linear * damped(linear_damping.map_or(0.0, |damping| damping.0));
        let expected_angular =
            drift.angular * damped(angular_damping.map_or(0.0, |damping| damping.0));
        let noise = |speed: f32| VELOCITY_EPSILON * (1.0 + speed);
        let pushed = expected_linear.distance(linear.0) > noise(linear.length())
            || (expected_angular - angular.0).abs() > noise(angular.0.abs());
        let is_moored = canister.is_some_and(|canister| canister.weld().is_some());
        if pushed && !is_moored {
            drift.disturbed_until = tick.0 + DISTURBED_TICKS;
        }
        drift.linear = linear.0;
        drift.angular = angular.0;
    }
}

/// Sets each drifting body's priority for this send: for all clients (`ReplicatePriority`),
/// and for the clients it is far from (their `PriorityMap`, which overrides it).
fn schedule_sends(
    tick: Res<SimTick>,
    send: Res<ServerTick>,
    mut bodies: Query<(Entity, &Drift, &Position, &mut ReplicatePriority)>,
    mut clients: Query<(Entity, &mut PriorityMap), With<ClientOf>>,
    ships: Query<(&ControlledBy, &Position), With<Ship>>,
) {
    let send = send.get();
    // Bodies take turns, so each send carries a share of them.
    let due = |body: Entity, period: u32| -> f32 {
        if send.wrapping_add(body.index_u32()).is_multiple_of(period) {
            1.0
        } else {
            0.0
        }
    };
    for (body, drift, _, mut priority) in &mut bodies {
        let near = if drift.disturbed(*tick) {
            1.0
        } else {
            due(body, NEAR_SEND_PERIOD)
        };
        if **priority != near {
            **priority = near;
        }
    }
    for (client, mut priorities) in &mut clients {
        let own_ships: Vec<Vec2> = ships
            .iter()
            .filter(|(controlled_by, _)| controlled_by.owner == client)
            .map(|(_, position)| position.0)
            .collect();
        for (body, drift, position, _) in &bodies {
            let near = own_ships
                .iter()
                .any(|ship| ship.distance(position.0) <= NEAR_RADIUS);
            if near || drift.disturbed(*tick) {
                priorities.remove(&body);
            } else {
                priorities.insert(body, due(body, FAR_SEND_PERIOD));
            }
        }
    }
}

type ConfirmedDrift<'a> = (
    &'a mut ConfirmedHistory<Position>,
    &'a mut ConfirmedHistory<Rotation>,
    &'a mut ConfirmedHistory<LinearVelocity>,
    &'a mut ConfirmedHistory<AngularVelocity>,
    Option<&'a LinearDamping>,
    Option<&'a AngularDamping>,
);

/// Client: writes the state of every drifting body the latest update didn't carry into its
/// confirmed history, as the server has it: the server leaves out only bodies that did
/// nothing but drift.
fn carry_drift_forward(
    checkpoints: Res<ReplicationCheckpointMap>,
    mut carried_to: Local<Option<Tick>>,
    mut bodies: Query<
        ConfirmedDrift,
        Or<(With<Asteroid>, With<Pickup>, With<Derelict>, With<Canister>)>,
    >,
) {
    let confirmed = checkpoints.last_confirmed_tick();
    if *carried_to == confirmed {
        return;
    }
    *carried_to = confirmed;
    let Some(confirmed) = confirmed else {
        return;
    };
    for (
        mut positions,
        mut rotations,
        mut linear_velocities,
        mut angular_velocities,
        linear_damping,
        angular_damping,
    ) in &mut bodies
    {
        let linear = Damping::of(linear_damping.map_or(0.0, |damping| damping.0));
        let angular = Damping::of(angular_damping.map_or(0.0, |damping| damping.0));
        if let (Some((sent, &position)), Some((velocity_sent, &velocity))) = (
            positions.newest_present(),
            linear_velocities.newest_present(),
        ) && confirmed - sent > 0
        {
            let at_sent = velocity.0 * linear.remaining(sent - velocity_sent);
            positions.insert_present(
                confirmed,
                Position(position.0 + at_sent * linear.travel_secs(confirmed - sent)),
            );
            if confirmed - velocity_sent > 0 {
                linear_velocities.insert_present(
                    confirmed,
                    LinearVelocity(velocity.0 * linear.remaining(confirmed - velocity_sent)),
                );
            }
        }
        if let (Some((sent, &rotation)), Some((velocity_sent, &velocity))) = (
            rotations.newest_present(),
            angular_velocities.newest_present(),
        ) && confirmed - sent > 0
        {
            let at_sent = velocity.0 * angular.remaining(sent - velocity_sent);
            rotations.insert_present(
                confirmed,
                turned_on(rotation, at_sent * angular.travel_secs(confirmed - sent)),
            );
            if confirmed - velocity_sent > 0 {
                angular_velocities.insert_present(
                    confirmed,
                    AngularVelocity(velocity.0 * angular.remaining(confirmed - velocity_sent)),
                );
            }
        }
    }
}

/// Client: writes where the rock or machine that carries it has taken every moored canister into
/// its confirmed history, as the server has it. The carrier's own is up to date by now.
fn carry_moored_forward(
    checkpoints: Res<ReplicationCheckpointMap>,
    mut carried_to: Local<Option<Tick>>,
    carriers: Query<
        (
            &ConfirmedHistory<Position>,
            &ConfirmedHistory<Rotation>,
            &ConfirmedHistory<LinearVelocity>,
            &ConfirmedHistory<AngularVelocity>,
        ),
        (Or<(With<Asteroid>, With<Machine>)>, Without<Canister>),
    >,
    mut canisters: Query<
        (
            &ConfirmedHistory<Canister>,
            &mut ConfirmedHistory<Position>,
            &mut ConfirmedHistory<Rotation>,
            &mut ConfirmedHistory<LinearVelocity>,
            &mut ConfirmedHistory<AngularVelocity>,
        ),
        (Without<Asteroid>, Without<Machine>),
    >,
) {
    let confirmed = checkpoints.last_confirmed_tick();
    if *carried_to == confirmed {
        return;
    }
    *carried_to = confirmed;
    let Some(confirmed) = confirmed else {
        return;
    };
    for (canister, mut positions, mut rotations, mut linear_velocities, mut angular_velocities) in
        &mut canisters
    {
        let moored_to = canister
            .newest_present()
            .and_then(|(_, canister)| canister.weld());
        let Some(weld) = moored_to else {
            continue;
        };
        let Ok((carrier_positions, carrier_rotations, carrier_velocities, carrier_spins)) =
            carriers.get(weld.base)
        else {
            continue;
        };
        let (
            Some((at, carrier_position)),
            Some((_, carrier_rotation)),
            Some((_, velocity)),
            Some((_, spin)),
        ) = (
            carrier_positions.newest_present(),
            carrier_rotations.newest_present(),
            carrier_velocities.newest_present(),
            carrier_spins.newest_present(),
        )
        else {
            continue;
        };
        // An update may have brought one newer than the last whole one.
        if at != confirmed {
            continue;
        }
        let carrier_pose = Isometry2d::new(carrier_position.0, Rot2::from(*carrier_rotation));
        let pose = weld.pose_on(carrier_pose);
        let offset = pose.translation - carrier_pose.translation;
        positions.insert_present(confirmed, Position(pose.translation));
        rotations.insert_present(confirmed, Rotation::from(pose.rotation));
        linear_velocities.insert_present(
            confirmed,
            LinearVelocity(velocity.0 + spin.0 * offset.perp()),
        );
        angular_velocities.insert_present(confirmed, AngularVelocity(spin.0));
    }
}

/// `rotation` turned on by `angle` (rad). Normalized, as a body that isn't sent for long is carried
/// on from where it was carried before, and the rounding errors of many products would add up.
fn turned_on(rotation: Rotation, angle: f32) -> Rotation {
    (rotation * Rotation::radians(angle)).fast_renormalize()
}

/// How a drifting body slows down.
struct Damping {
    /// What is left of a velocity after one tick.
    per_tick: f32,
}

impl Damping {
    fn of(coefficient: f32) -> Self {
        Self {
            per_tick: damped(coefficient),
        }
    }

    /// The share of a velocity left after `ticks`.
    fn remaining(&self, ticks: i32) -> f32 {
        self.per_tick.powi(ticks)
    }

    /// How far a body gets in `ticks`, as the seconds its velocity at the start would take.
    fn travel_secs(&self, ticks: i32) -> f32 {
        let undamped_ticks = if self.per_tick < 1.0 {
            self.per_tick * (1.0 - self.remaining(ticks)) / (1.0 - self.per_tick)
        } else {
            ticks as f32
        };
        undamped_ticks / TICK_HZ as f32
    }
}

/// What damping leaves of a velocity after one tick (Avian applies it per substep; this is
/// the limit, which differs by less than [`VELOCITY_EPSILON`] at our damping).
fn damped(coefficient: f32) -> f32 {
    (-coefficient / TICK_HZ as f32).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rotation_carried_on_for_long_stays_valid() {
        let mut rotation = Rotation::radians(1.0);
        for _ in 0..50_000 {
            rotation = turned_on(rotation, 0.1 / TICK_HZ as f32);
        }
        assert!((rotation.length_squared() - 1.0).abs() < 1e-6);
    }

    /// A body that starts at 3 m/s, tick by tick for a second, against the closed form.
    #[test]
    fn drift_is_carried_like_ticks_play_out() {
        for coefficient in [0.0, 0.3] {
            let damping = Damping::of(coefficient);
            let (mut position, mut velocity) = (0.0, 3.0);
            for ticks in 1..=64 {
                velocity *= damped(coefficient);
                position += velocity / TICK_HZ as f32;
                assert!((3.0 * damping.remaining(ticks) - velocity).abs() < 1e-4);
                assert!((3.0 * damping.travel_secs(ticks) - position).abs() < 1e-3);
            }
        }
    }
}
