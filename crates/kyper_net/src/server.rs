//! The authoritative server: accepts clients and replicates to each what it can perceive
//! (`interest`). The app gives players their ships ([`player_ship`]).

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use bevy::prelude::*;
use kyper_sim::is_authoritative;
use kyper_sim::prelude::*;
use kyper_sim::transport::{Transport, WarpOut};
use lightyear::prelude::server::*;
use lightyear::prelude::*;

use crate::iroh::IrohHost;
use crate::protocol::{HostMatch, PlayerId};
use crate::shared::{self, ServerTransport};
use crate::shots;
use crate::{drift, interest};

/// Lets the app serve: lightyear's `ServerPlugins` and the replication of the world. Add
/// [`NetSharedPlugin`](crate::shared::NetSharedPlugin) after it, then [`start_server`].
///
/// Every sim body is replicated and predicted on all clients as soon as it spawns. Without a
/// started server that costs nothing, so a local game can run on the same setup.
pub struct NetServerPlugin;

impl Plugin for NetServerPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ServerPlugins {
            tick_duration: shared::tick_duration(),
        })
        .add_plugins(interest::plugin)
        .add_plugins(drift::plugin)
        // Replication send rate.
        .insert_resource(ReplicationMetadata::new(Duration::from_millis(50)))
        .add_systems(
            Update,
            publish_match
                .run_if(resource_added::<RunningMatch>)
                .run_if(is_authoritative),
        )
        .add_observer(on_new_link)
        .add_observer(on_client_connected)
        .add_observer(on_client_disconnected)
        .add_observer(replicate_predicted::<Ship>)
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
        .add_observer(shots::replicate_shot)
        .add_observer(replicate_explosion)
        .add_observer(replicate_warp_out)
        .add_observer(replicate_projectile_hit);
    }
}

/// Spawns the server entity and starts it. Over iroh, the app needs
/// [`IrohTransportPlugin`](crate::iroh::IrohTransportPlugin) (after `NetServerPlugin`), and
/// the server gets its [`Invite`](crate::iroh::Invite) once peers can reach it.
pub fn start_server(commands: &mut Commands, transport: ServerTransport) -> Entity {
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
        ServerTransport::Iroh => commands
            .spawn((Name::new("Server"), RawServer, IrohHost))
            .id(),
    };
    commands.trigger(Start { entity: server });
    server
}

/// Clients follow the match through its `HostMatch` entity.
fn publish_match(running: Res<RunningMatch>, mut commands: Commands) {
    commands.spawn((
        Name::new("HostMatch"),
        HostMatch(*running),
        Replicate::to_clients(NetworkTarget::All),
        DespawnOnExit(MatchState::Running),
    ));
}

/// A new link (not yet authenticated): enable replication towards it.
fn on_new_link(trigger: On<Add<LinkOf>>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(ReplicationSender);
}

/// What makes `ship` the ship of the connected client `client` (its link entity on the
/// server): the client predicts it with its own inputs, the others from rebroadcast ones.
pub fn player_ship(client: Entity, peer: PeerId) -> impl Bundle {
    (
        PlayerId(peer),
        ControlledBy {
            owner: client,
            lifetime: default(),
        },
    )
}

fn on_client_connected(trigger: On<Add<Connected>>, clients: Query<&RemoteId, With<ClientOf>>) {
    if let Ok(remote) = clients.get(trigger.entity) {
        info!("client {:?} connected", remote.0);
    }
}

fn on_client_disconnected(
    trigger: On<Remove<Connected>>,
    clients: Query<&RemoteId, With<ClientOf>>,
) {
    if let Ok(remote) = clients.get(trigger.entity) {
        info!("client {:?} disconnected", remote.0);
    }
}

/// World bodies, ships included, are replicated to everyone and predicted everywhere
/// (lightyear's recommended setup for interacting physics bodies, so contacts and tows
/// exist in every world).
fn replicate_predicted<C: Component>(trigger: On<Add<C>>, mut commands: Commands) {
    commands.entity(trigger.entity).insert((
        Replicate::to_clients(NetworkTarget::All),
        PredictionTarget::to_clients(NetworkTarget::All),
    ));
}

/// Explosions are applied by the server; clients only show them.
fn replicate_explosion(trigger: On<Add<Explosion>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert(Replicate::to_clients(NetworkTarget::All));
}

/// Transports warp out on the server; clients only show the flash.
fn replicate_warp_out(trigger: On<Add<WarpOut>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert(Replicate::to_clients(NetworkTarget::All));
}

/// Shots land on the server; clients only show the hit.
fn replicate_projectile_hit(trigger: On<Add<ProjectileHit>>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert(Replicate::to_clients(NetworkTarget::All));
}
