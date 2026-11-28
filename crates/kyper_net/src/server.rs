//! The authoritative server: accepts clients, gives each a ship, replicates the world.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use bevy::prelude::*;
use kyper_sim::transport::{Transport, WarpOut};
use kyper_sim::prelude::*;
use lightyear::prelude::server::*;
use lightyear::prelude::*;

use crate::protocol::{PlayerId, shot_hash};
use crate::iroh::{IrohHost, IrohNetwork, IrohTransportPlugin};
use crate::shared::{self, NetSharedPlugin, ServerTransport};

/// Runs the app as the server, which starts at `Startup`. Includes lightyear's
/// `ServerPlugins` and the sim (`NetSharedPlugin`).
pub struct NetServerPlugin {
    pub transport: ServerTransport,
}

impl Plugin for NetServerPlugin {
    fn build(&self, app: &mut App) {
        let transport = self.transport;
        app.add_plugins(ServerPlugins {
            tick_duration: shared::tick_duration(),
        })
        .add_plugins(NetSharedPlugin { role: SimRole::Server })
        // Replication send rate.
        .insert_resource(ReplicationMetadata::new(Duration::from_millis(50)))
        .add_systems(Startup, move |commands: Commands| start_server(commands, transport))
        .add_observer(on_new_link)
        .add_observer(on_client_connected)
        .add_observer(on_client_disconnected)
        .add_observer(replicate_predicted::<Asteroid>)
        .add_observer(replicate_predicted::<Pickup>)
        .add_observer(replicate_predicted::<Canister>)
        .add_observer(replicate_predicted::<Transport>)
        .add_observer(replicate_predicted::<Mine>)
        .add_observer(replicate_predicted::<Seeker>)
        .add_observer(replicate_predicted::<Sentry>)
        .add_observer(replicate_predicted::<Grappler>)
        .add_observer(replicate_predicted::<Scavenger>)
        .add_observer(replicate_predicted::<Nest>)
        .add_observer(replicate_predicted::<Derelict>)
        .add_observer(replicate_shot)
        .add_observer(replicate_explosion)
        .add_observer(replicate_warp_out);
        // After the lightyear plugins, which add the link plugins it builds on.
        if let ServerTransport::Iroh = transport {
            app.add_plugins(IrohTransportPlugin { network: IrohNetwork::Internet });
        }
    }
}

fn start_server(mut commands: Commands, transport: ServerTransport) {
    let server = match transport {
        ServerTransport::Udp { port } => {
            let addr = SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), port);
            info!("server listening on {addr}");
            commands
                .spawn((
                    Name::new("Server"),
                    NetcodeServer::new(NetcodeConfig {
                        protocol_id: shared::PROTOCOL_ID,
                        private_key: shared::PRIVATE_KEY,
                        ..default()
                    }),
                    LocalAddr(addr),
                    ServerUdpIo,
                ))
                .id()
        }
        ServerTransport::Iroh => commands.spawn((Name::new("Server"), RawServer, IrohHost)).id(),
    };
    commands.trigger(Start { entity: server });
}

/// A new link (not yet authenticated): enable replication towards it.
fn on_new_link(trigger: On<Add<LinkOf>>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(ReplicationSender);
}

/// A client finished connecting: give it a ship.
fn on_client_connected(
    trigger: On<Add<Connected>>,
    clients: Query<&RemoteId, With<ClientOf>>,
    ships: Query<(), With<PlayerId>>,
    config: Res<ShipConfig>,
    mut commands: Commands,
) {
    let Ok(remote) = clients.get(trigger.entity) else {
        return;
    };
    // Spike-only spawn points: a row of slots. Netcode clients pick their ID (1, 2, ...);
    // iroh peer IDs are random, so those take the next slot in the order they connect.
    let slot = match remote.0 {
        PeerId::Netcode(id) => id as f32,
        _ => (ships.iter().count() + 1) as f32,
    };
    let position = Vec2::new(-8.0 + slot * 6.0, 0.0);
    let ship = spawn_ship(&mut commands, &config, position);
    commands.entity(ship).insert((
        PlayerId(remote.0),
        Replicate::to_clients(NetworkTarget::All),
        // Predict all bodies on all clients so contacts and tows exist in every world
        // (lightyear's recommended setup for interacting physics bodies).
        PredictionTarget::to_clients(NetworkTarget::All),
        ControlledBy {
            owner: trigger.entity,
            lifetime: default(),
        },
    ));
    info!("client {:?} connected, ship {ship}", remote.0);
}

fn on_client_disconnected(trigger: On<Remove<Connected>>, clients: Query<&RemoteId, With<ClientOf>>) {
    if let Ok(remote) = clients.get(trigger.entity) {
        info!("client {:?} disconnected", remote.0);
    }
}

/// World bodies are replicated to everyone and predicted everywhere.
fn replicate_predicted<C: Component>(trigger: On<Add<C>>, mut commands: Commands) {
    commands.entity(trigger.entity).insert((
        Replicate::to_clients(NetworkTarget::All),
        PredictionTarget::to_clients(NetworkTarget::All),
    ));
}

/// Shots are predicted everywhere and matched with the clients' pre-spawned copies.
fn replicate_shot(trigger: On<Add<Projectile>>, shots: Query<&Projectile>, mut commands: Commands) {
    let Ok(shot) = shots.get(trigger.entity) else { return };
    commands.entity(trigger.entity).insert((
        Replicate::to_clients(NetworkTarget::All),
        PredictionTarget::to_clients(NetworkTarget::All),
        PreSpawned::new(shot_hash(shot.fired_tick, shot.shooter)),
    ));
}

/// Explosions are applied by the server; clients only show them.
fn replicate_explosion(trigger: On<Add<Explosion>>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(Replicate::to_clients(NetworkTarget::All));
}

/// Transports warp out on the server; clients only show the flash.
fn replicate_warp_out(trigger: On<Add<WarpOut>>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(Replicate::to_clients(NetworkTarget::All));
}
