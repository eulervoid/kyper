//! A client: connects to the server, predicts the world, sends inputs for its own ship.

use std::net::{Ipv4Addr, SocketAddr};

use avian2d::prelude::*;
use bevy::prelude::*;
use bevy_replicon::shared::server_entity_map::ServerEntityMap;
use kyper_sim::asteroid::{AsteroidFieldConfig, asteroid_physics};
use kyper_sim::prelude::*;
use kyper_sim::canister::canister_physics;
use kyper_sim::pickup::pickup_physics;
use kyper_sim::mine::mine_physics;
use kyper_sim::salvage::derelict_physics;
use kyper_sim::seeker::seeker_physics;
use kyper_sim::grappler::grappler_physics;
use kyper_sim::scavenger::{nest_physics, scavenger_physics};
use kyper_sim::sentry::sentry_physics;
use kyper_sim::ship::ship_physics;
use kyper_sim::transport::{Transport, transport_physics};
use lightyear::netcode::NetcodeClient;
use lightyear::netcode::client_plugin::NetcodeConfig;
use lightyear::prelude::client::*;
use lightyear::prelude::input::native::InputMarker;
use lightyear::prelude::*;

use crate::protocol::{PlayerId, shot_hash};
use crate::iroh::{IrohClient, IrohTransportPlugin};
use crate::shared::{self, ClientTransport, NetSharedPlugin};

/// Runs the app as a client, which connects at `Startup`. Includes lightyear's
/// `ClientPlugins` and the sim (`NetSharedPlugin`).
///
/// The app writes the own ship's input to `ActionState<ShipInput>` on the entity with
/// `InputMarker<ShipInput>`, in `InputSystems::WriteClientInputs`.
pub struct NetClientPlugin {
    pub transport: ClientTransport,
    /// Simulates a worse network for packets from the server, for tests.
    pub link_conditioner: Option<LinkConditionerConfig>,
}

/// How to connect, kept for the `Startup` system.
#[derive(Resource, Clone)]
struct Connection {
    transport: ClientTransport,
    link_conditioner: Option<LinkConditionerConfig>,
}

impl Plugin for NetClientPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ClientPlugins {
            tick_duration: shared::tick_duration(),
        })
        .add_plugins(NetSharedPlugin { role: SimRole::Client })
        .insert_resource(Connection {
            transport: self.transport,
            link_conditioner: self.link_conditioner.clone(),
        })
        .add_systems(Startup, connect)
        .add_observer(on_controlled)
        .add_observer(prespawn_shot)
        .add_observer(end_shot)
        .add_observer(restore_shot)
        .add_observer(ship_blueprint)
        .add_observer(asteroid_blueprint)
        .add_observer(pickup_blueprint)
        .add_observer(canister_blueprint)
        .add_observer(transport_blueprint)
        .add_observer(mine_blueprint)
        .add_observer(seeker_blueprint)
        .add_observer(sentry_blueprint)
        .add_observer(grappler_blueprint)
        .add_observer(scavenger_blueprint)
        .add_observer(nest_blueprint)
        .add_observer(derelict_blueprint);
        // After the lightyear plugins, which add the link plugins it builds on.
        if let ClientTransport::Iroh { network, .. } = self.transport {
            app.add_plugins(IrohTransportPlugin { network });
        }
    }
}

fn connect(mut commands: Commands, connection: Res<Connection>) -> Result {
    commands.insert_resource(PredictionManager::default());
    let link = Link::default().with_conditioner(connection.link_conditioner.clone().map(RecvLinkConditioner::new));
    let base = (Name::new("Client"), Client, ReplicationReceiver);
    // The link goes into the spawn: lightyear sizes its fragments from the link it starts with.
    let client = match connection.transport {
        ClientTransport::Udp { port, client_id } => {
            let server_addr = shared::server_addr(port);
            let auth = Authentication::Manual {
                server_addr,
                client_id,
                private_key: shared::PRIVATE_KEY,
                protocol_id: shared::PROTOCOL_ID,
            };
            commands.spawn((
                base,
                link,
                LocalAddr(SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), 0)),
                PeerAddr(server_addr),
                NetcodeClient::new(
                    auth,
                    NetcodeConfig {
                        client_timeout_secs: 3,
                        token_expire_secs: -1,
                        ..default()
                    },
                )?,
                UdpIo::default(),
            ))
        }
        ClientTransport::Iroh { host, .. } => {
            let secret_key = aeronet_iroh::iroh::SecretKey::generate();
            commands.spawn((base, RawClient, IrohClient::bundle(host, secret_key, link)))
        }
    }
    .id();
    commands.trigger(Connect { entity: client });
    Ok(())
}

/// Our own ship arrived: start sending inputs for it.
fn on_controlled(
    trigger: On<Add<Controlled>>,
    ships: Query<(), With<PlayerId>>,
    mut commands: Commands,
) {
    if ships.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(InputMarker::<ShipInput>::default());
    }
}

/// A shot the sim fired here is pre-spawned, so the server's copy takes it over; one that
/// arrived from the server, which this client didn't predict, gets its body.
///
/// A rollback despawns the pre-spawned shots fired after the tick it rewinds to, and replays
/// fire them again. If the server's copy of a shot is already here (its fire was predicted
/// late, e.g. a rival's input arrived after the shot), the replayed one is dropped.
fn prespawn_shot(
    trigger: On<Add<Projectile>>,
    shots: Query<(Entity, &Projectile, Has<Remote>)>,
    // Taken out of the world while replicon applies replication, so missing for shots
    // from the server.
    entity_map: Option<Res<ServerEntityMap>>,
    mut commands: Commands,
) {
    let Ok((entity, shot, remote)) = shots.get(trigger.entity) else { return };
    let Some(entity_map) = entity_map.filter(|_| !remote) else {
        commands.entity(entity).insert(RigidBody::Kinematic);
        return;
    };
    let already_here = shots.iter().any(|(other, other_shot, _)| {
        other != entity && other_shot.shooter == shot.shooter && other_shot.fired_tick == shot.fired_tick
    });
    let shooter_on_server = entity_map.to_server().get(&shot.shooter);
    match shooter_on_server {
        Some(&shooter_on_server) if !already_here => {
            commands.entity(entity).insert(PreSpawned::new(shot_hash(shot.fired_tick, shooter_on_server)));
        }
        // A shooter the server doesn't know can't have a server copy to match.
        _ => commands.entity(entity).despawn(),
    }
}

/// Hidden, not despawned: a rollback brings the shot back, and the replay decides again
/// whether it hit. The server's despawn, or lightyear's cleanup of an unmatched pre-spawned
/// entity, removes it for good.
///
/// Avian doesn't know lightyear's `PredictionDisable` and would lose track of the body's
/// solver slot when the hidden shot is despawned, so the body is disabled for avian too.
fn end_shot(ended: On<ShotEnded>, mut commands: Commands) {
    commands.entity(ended.entity).insert(RigidBodyDisabled).prediction_despawn();
}

/// A rollback lifts every `PredictionDisable`. A shot that ended after the tick the replay
/// starts from flies again until the replay decides; one that ended before stays hidden (the
/// replay won't end it again).
fn restore_shot(
    trigger: On<Remove<PredictionDisable>>,
    shots: Query<&PredictionDisable, (With<Projectile>, Allow<PredictionDisable>)>,
    prediction: Res<PredictionManager>,
    mut commands: Commands,
) {
    let Ok(&PredictionDisable { tick: ended }) = shots.get(trigger.entity) else { return };
    match prediction.get_rollback_start_tick() {
        Some(start) if ended - start <= 0 => {
            commands.entity(trigger.entity).insert(PredictionDisable { tick: ended });
        }
        _ => {
            commands.entity(trigger.entity).try_remove::<RigidBodyDisabled>();
        }
    }
}

/// Replicated ships only carry state; add the constant physics components locally.
fn ship_blueprint(
    trigger: On<Add<Ship>>,
    ships: Query<(), Without<RigidBody>>,
    config: Res<ShipConfig>,
    mut commands: Commands,
) {
    if ships.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(ship_physics(&config));
    }
}

/// The collider follows the replicated `AsteroidShape` in the sim.
fn asteroid_blueprint(
    trigger: On<Add<Asteroid>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<AsteroidFieldConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(asteroid_physics(&config));
    }
}

fn pickup_blueprint(
    trigger: On<Add<Pickup>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<PickupConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(pickup_physics(&config));
    }
}

fn canister_blueprint(
    trigger: On<Add<Canister>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<CanisterConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(canister_physics(&config));
    }
}

fn transport_blueprint(
    trigger: On<Add<Transport>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<TransportConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(transport_physics(&config));
    }
}

fn mine_blueprint(
    trigger: On<Add<Mine>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<MineConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(mine_physics(&config));
    }
}

fn seeker_blueprint(
    trigger: On<Add<Seeker>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<SeekerConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(seeker_physics(&config));
    }
}

fn sentry_blueprint(
    trigger: On<Add<Sentry>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<SentryConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(sentry_physics(&config));
    }
}

fn grappler_blueprint(
    trigger: On<Add<Grappler>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<GrapplerConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(grappler_physics(&config));
    }
}

fn scavenger_blueprint(
    trigger: On<Add<Scavenger>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<ScavengerConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(scavenger_physics(&config));
    }
}

fn nest_blueprint(
    trigger: On<Add<Nest>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<ScavengerConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(nest_physics(&config));
    }
}

fn derelict_blueprint(
    trigger: On<Add<Derelict>>,
    derelicts: Query<&Derelict, Without<RigidBody>>,
    config: Res<SalvageConfig>,
    mut commands: Commands,
) {
    if let Ok(derelict) = derelicts.get(trigger.entity) {
        commands.entity(trigger.entity).insert(derelict_physics(derelict.kind, &config));
    }
}
