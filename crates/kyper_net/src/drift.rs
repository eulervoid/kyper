//! Send rate of bodies that only drift (rocks, pickups, derelicts): nothing in them pushes,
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

pub(crate) fn plugin(app: &mut App) {
    app.add_observer(add_drift::<Asteroid>)
        .add_observer(add_drift::<Pickup>)
        .add_observer(add_drift::<Derelict>)
        .add_systems(FixedPostUpdate, detect_pushes.after(PhysicsSystems::Last))
        .add_systems(
            PostUpdate,
            schedule_sends
                .run_if(resource_changed::<ServerTick>)
                .before(ServerSystems::Send),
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
);

fn detect_pushes(tick: Res<SimTick>, mut bodies: Query<DriftingBody>) {
    for (mut drift, linear, angular, linear_damping, angular_damping) in &mut bodies {
        let expected_linear =
            drift.linear * damped(linear_damping.map_or(0.0, |damping| damping.0));
        let expected_angular =
            drift.angular * damped(angular_damping.map_or(0.0, |damping| damping.0));
        let noise = |speed: f32| VELOCITY_EPSILON * (1.0 + speed);
        let pushed = expected_linear.distance(linear.0) > noise(linear.length())
            || (expected_angular - angular.0).abs() > noise(angular.0.abs());
        if pushed {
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

/// What damping leaves of a velocity after one tick (Avian applies it per substep; this is
/// the limit, which differs by less than [`VELOCITY_EPSILON`] at our damping).
fn damped(coefficient: f32) -> f32 {
    (-coefficient / TICK_HZ as f32).exp()
}
