//! iroh transport: players connect by invite code, without port forwarding.
//!
//! iroh dials a peer by its public key (`EndpointId`), punches through NAT and falls back to
//! n0's public relays when no direct path works. `aeronet_iroh` runs iroh on a background tokio
//! runtime and moves QUIC datagrams through channels; `lightyear_aeronet` moves them between
//! its sessions and lightyear `Link`s. This module wires both to lightyear's server and client:
//!
//! - **Host:** a server entity with [`IrohHost`] opens an endpoint that accepts kyper's ALPN.
//!   Each accepted session gets a `Link` entity that is `LinkOf` the server, with the
//!   peer's [`RemoteEndpointId`].
//!   Once peers can dial it by ID alone, the host gets its [`Invite`] code.
//! - **Client:** a client entity with [`IrohClient`] opens an endpoint and dials the host; the
//!   session moves the client's own `Link`. A game joins with the same key every run
//!   ([`load_or_create_secret_key`]), so hosts know its player by it.
//!
//! The connection layer is `raw_connection`: iroh's QUIC connection is already encrypted and
//! tied to the peer's key, so netcode's token handshake would add nothing. Unlinking closes
//! the session's connection, and a closed connection unlinks (both via `lightyear_aeronet`).

use std::io;
use std::net::{Ipv6Addr, SocketAddr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use aeronet_io::connection::{DisconnectReason, Disconnected, LocalAddr, PeerAddr};
use aeronet_iroh::IrohRuntime;
use aeronet_iroh::endpoint::{EndpointClosed, IrohEndpoint};
use aeronet_iroh::iroh::endpoint::{
    Builder, ConnectError, ConnectingError, ConnectionError, IdleTimeout, QuicTransportConfig,
    TransportErrorCode, presets,
};
use aeronet_iroh::iroh::{Endpoint, EndpointAddr};
pub use aeronet_iroh::iroh::{EndpointId, SecretKey};
use aeronet_iroh::session::{self, SessionError, SessionRequest, SessionResponse};
use bevy::prelude::*;
use lightyear::prelude::*;
use lightyear_aeronet::AeronetLinkOf;
use lightyear_aeronet::endpoint::EndpointAeronetPlugin;

use crate::shared::PROTOCOL_VERSION;

/// The application protocol both sides must agree on (QUIC's ALPN): a host refuses a client that
/// asks for another one in the handshake, before any of our messages.
fn alpn(protocol_version: u64) -> Vec<u8> {
    format!("kyper/{protocol_version:016x}").into_bytes()
}

/// Packet size lightyear writes on iroh links, on both sides (lightyear requires peers to agree).
///
/// QUIC datagrams must fit `max_datagram_size()`: about 1200 bytes on a direct path, less over a
/// relay. `aeronet_iroh` closes a session whose datagram size drops below its `MIN_MTU`, so
/// every open session carries packets of this size, and a path too small fails with a clear
/// `MtuTooSmall` error instead of silently dropping packets.
const IROH_MTU: usize = session::MIN_MTU;

/// Stand-in for the socket addresses `raw_connection` expects on every link. iroh links are
/// addressed by key and may go through a relay, so there is no single peer address.
const NO_SOCKET_ADDR: SocketAddr = SocketAddr::new(std::net::IpAddr::V6(Ipv6Addr::UNSPECIFIED), 0);

/// Hosts a game over iroh: put next to `RawServer` on the server entity, then trigger `Start`.
/// Gets its [`Invite`] once the endpoint is reachable through its relay.
///
/// The endpoint takes `secret_key`, whose public half is the invite code: the same key keeps
/// the same code across restarts.
///
/// Stop the host with `Unlink`, never `Stop`: `Unlink` also ends in `Stopped` and unlinks every
/// client, while `RawServer`'s `Stop` returns an error for every client whose `RemoteId` is not
/// `PeerId::Raw` (lightyear_raw_connection 0.31), and Bevy's default error handler panics.
#[derive(Component)]
pub struct IrohHost {
    pub secret_key: SecretKey,
}

/// The code peers join an [`IrohHost`] with: its endpoint ID. Added to the host once peers
/// can dial it by ID alone.
#[derive(Component, Clone, Copy, Debug)]
pub struct Invite(pub EndpointId);

/// Joins a game over iroh: put next to `RawClient` on the client entity (spawn it with
/// [`IrohClient::bundle`]), then trigger `Connect`.
#[derive(Component)]
pub struct IrohClient {
    host: EndpointAddr,
    secret_key: SecretKey,
    protocol_version: u64,
}

impl IrohClient {
    /// The client entity's components for joining `host` with the endpoint key `secret_key`,
    /// including its `link` sized for iroh.
    pub fn bundle(host: impl Into<EndpointAddr>, secret_key: SecretKey, link: Link) -> impl Bundle {
        let host = host.into();
        (
            LocalId(peer_id(secret_key.public())),
            RemoteId(PeerId::Server),
            LocalAddr(NO_SOCKET_ADDR),
            link.with_mtu(LinkMtu::new(IROH_MTU)),
            IrohClient {
                host,
                secret_key,
                protocol_version: PROTOCOL_VERSION,
            },
        )
    }
}

/// Added to an [`IrohClient`] whose host refused it for speaking another
/// [`PROTOCOL_VERSION`], together with its `Unlinked`.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct RefusedForProtocolVersion;

/// The iroh endpoint ID of the peer on the other end of a host's link: the public key the
/// player joined with, which stays the same between runs. Its first 8 bytes are the link's
/// `RemoteId` ([`peer_id`]).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct RemoteEndpointId(pub EndpointId);

/// The lightyear peer ID of an iroh endpoint: the first 8 bytes of its public key.
///
/// 64 bits make collisions in a lobby negligible; [`RemoteEndpointId`] has the whole key.
/// `PeerId::Entity` is the plain-number variant; `PeerId::Raw` would need a socket address.
/// (Which is why [`IrohHost`] must be stopped with `Unlink`.)
pub fn peer_id(endpoint: EndpointId) -> PeerId {
    let bytes = endpoint.as_bytes();
    PeerId::Entity(u64::from_le_bytes(bytes[..8].try_into().expect("8 bytes")))
}

/// The secret key in the file at `path`, or a new one, written there, if there is no file
/// yet. A file that holds no key is an error, not replaced: it may be someone's identity.
pub fn load_or_create_secret_key(path: &Path) -> io::Result<SecretKey> {
    match std::fs::read(path) {
        Ok(bytes) => {
            let bytes: [u8; 32] = bytes.try_into().map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{} holds no 32-byte key", path.display()),
                )
            })?;
            Ok(SecretKey::from_bytes(&bytes))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let secret_key = SecretKey::generate();
            write_secret_key(path, &secret_key)?;
            Ok(secret_key)
        }
        Err(error) => Err(error),
    }
}

/// Writes the key readable by its owner only, replacing no file that is there. The file is there
/// once it is complete, so a crash leaves no half a key.
fn write_secret_key(path: &Path, secret_key: &SecretKey) -> io::Result<()> {
    use std::io::Write;
    // On the same file system, so it can move into place. `--key server.key` has an empty parent.
    let dir = match path.parent() {
        Some(dir) if dir != Path::new("") => dir,
        _ => Path::new("."),
    };
    std::fs::create_dir_all(dir)?;
    // Only its owner can read a `NamedTempFile`.
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(&secret_key.to_bytes())?;
    file.as_file().sync_all()?;
    file.persist_noclobber(path)?;
    Ok(())
}

/// Marks the endpoint a host or client opened as its child.
#[derive(Component)]
struct EndpointOfOwner;

/// Marks the host's endpoint until its host has its [`Invite`].
#[derive(Component)]
struct InvitePending;

/// The runtime `aeronet_iroh` runs on, kept to block on at exit.
#[derive(Resource)]
struct BackgroundRuntime(Arc<tokio::runtime::Runtime>);

/// The paths iroh endpoints may take to their peers.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub enum IrohNetwork {
    /// Direct where NAT traversal succeeds, otherwise through n0's relays; peers dial by
    /// endpoint ID (n0's address lookup) from any network.
    Internet,
    /// Like `Internet`, but never direct: measures the relay fallback (`--relay-only`).
    RelayOnly,
    /// Direct paths on this machine only, dialed by address. Keeps tests off the internet.
    #[cfg(test)]
    Local,
}

impl IrohNetwork {
    fn endpoint_builder(self) -> Builder {
        let builder = match self {
            Self::Internet => Endpoint::builder(presets::N0),
            Self::RelayOnly => Endpoint::builder(presets::N0).clear_ip_transports(),
            #[cfg(test)]
            Self::Local => Endpoint::builder(presets::Minimal),
        };
        builder.transport_config(transport_config())
    }
}

/// A peer that sent nothing for this long is gone: its connection closes and its link
/// unlinks. Long enough to ride out a brief relay hiccup or Wi-Fi reconnect, short enough to
/// notice a crashed peer in seconds. (QUIC's default is 30 s; the smaller of both peers'
/// timeouts applies.)
const IDLE_TIMEOUT: Duration = Duration::from_secs(5);

/// How often an otherwise quiet connection (a lobby) sends a keep-alive, well within
/// [`IDLE_TIMEOUT`] so a few lost ones don't close it.
const KEEP_ALIVE_INTERVAL: Duration = Duration::from_secs(1);

fn transport_config() -> QuicTransportConfig {
    QuicTransportConfig::builder()
        .keep_alive_interval(KEEP_ALIVE_INTERVAL)
        .max_idle_timeout(Some(
            IdleTimeout::try_from(IDLE_TIMEOUT).expect("the idle timeout fits a QUIC varint"),
        ))
        .build()
}

pub struct IrohTransportPlugin {
    pub network: IrohNetwork,
}

impl Plugin for IrohTransportPlugin {
    fn build(&self, app: &mut App) {
        // iroh's async side gets one worker thread instead of one per core.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("iroh")
            .enable_all()
            .build()
            .expect("start the iroh runtime");
        let runtime = Arc::new(runtime);
        app.insert_resource(IrohRuntime::from(runtime.clone()))
            .insert_resource(BackgroundRuntime(runtime))
            .insert_resource(self.network)
            .add_plugins((
                aeronet_iroh::IrohPlugin,
                lightyear_aeronet::AeronetPlugin,
                EndpointAeronetPlugin,
            ))
            .add_observer(open_endpoint)
            .add_observer(on_endpoint_opened)
            .add_observer(on_endpoint_closed)
            .add_observer(on_session_request)
            .add_observer(mark_refused_for_protocol_version)
            .add_observer(unlink_host)
            .add_observer(close_endpoint)
            .add_systems(Update, publish_invite)
            .add_systems(Last, close_endpoints_on_exit.in_set(CloseEndpoints));
    }
}

/// `LinkStart` on a host or client entity opens its iroh endpoint as a child.
fn open_endpoint(
    trigger: On<LinkStart>,
    hosts: Query<&IrohHost, (Without<Linking>, Without<Linked>)>,
    clients: Query<&IrohClient, (Without<Linking>, Without<Linked>)>,
    network: Res<IrohNetwork>,
    mut commands: Commands,
) {
    let owner = trigger.entity;
    if let Ok(host) = hosts.get(owner) {
        let builder = network
            .endpoint_builder()
            .secret_key(host.secret_key.clone())
            .alpns(vec![alpn(PROTOCOL_VERSION)]);
        commands
            .spawn((
                ChildOf(owner),
                Name::new("IrohEndpoint"),
                EndpointOfOwner,
                InvitePending,
            ))
            .queue(IrohEndpoint::open(builder));
        commands.entity(owner).insert(Linking);
    } else if let Ok(client) = clients.get(owner) {
        // Accepts no ALPN: a client only dials.
        let builder = network
            .endpoint_builder()
            .secret_key(client.secret_key.clone());
        commands
            .spawn((ChildOf(owner), Name::new("IrohEndpoint"), EndpointOfOwner))
            .queue(IrohEndpoint::open(builder));
    }
}

/// The endpoint is bound: a host starts accepting, a client dials the host.
fn on_endpoint_opened(
    trigger: On<Add<IrohEndpoint>>,
    endpoints: Query<(&IrohEndpoint, &ChildOf)>,
    hosts: Query<(), With<IrohHost>>,
    clients: Query<&IrohClient>,
    mut commands: Commands,
) {
    let Ok((endpoint, child_of)) = endpoints.get(trigger.entity) else {
        return;
    };
    let owner = child_of.parent();
    if hosts.contains(owner) {
        commands.entity(owner).insert(Linked);
    } else if let Ok(client) = clients.get(owner) {
        info!(
            "dialing host {} with protocol version {:016x}",
            client.host.id, client.protocol_version
        );
        // `lightyear_aeronet` follows the session from here: `Linking`, `Linked`, datagrams.
        commands
            .spawn((AeronetLinkOf(owner), Name::new("IrohSession")))
            .queue(endpoint.connect(client.host.clone(), alpn(client.protocol_version)));
    }
}

/// The endpoint failed to bind or closed: its host or client unlinks.
fn on_endpoint_closed(
    trigger: On<EndpointClosed>,
    endpoints: Query<&ChildOf>,
    mut commands: Commands,
) {
    error!("iroh endpoint closed: {}", trigger.error);
    if let Ok(child_of) = endpoints.get(trigger.entity) {
        commands.entity(child_of.parent()).try_insert(Unlinked {
            reason: UnlinkReason::TransportError(trigger.error.to_string()),
        });
    }
}

/// A client's session ended because its host speaks another protocol version. lightyear only
/// passes the error on as text (`Unlinked`), so this reads it at the session.
fn mark_refused_for_protocol_version(
    trigger: On<Disconnected>,
    sessions: Query<&AeronetLinkOf>,
    clients: Query<(), With<IrohClient>>,
    mut commands: Commands,
) {
    let DisconnectReason::ByError(error) = &trigger.reason else {
        return;
    };
    if let Some(SessionError::Connect(error)) = error.downcast_ref()
        && is_alpn_refusal(error)
        && let Ok(link) = sessions.get(trigger.entity)
        && clients.contains(link.0)
    {
        commands.entity(link.0).insert(RefusedForProtocolVersion);
    }
}

/// Whether the host closed the handshake for not knowing our [`alpn`].
fn is_alpn_refusal(error: &ConnectError) -> bool {
    /// TLS's `no_application_protocol` alert (RFC 7301).
    const NO_APPLICATION_PROTOCOL: u8 = 120;
    let source = match error {
        ConnectError::Connection { source, .. }
        | ConnectError::Connecting {
            source: ConnectingError::ConnectionError { source, .. },
            ..
        } => source,
        // Not our enum, and open to new variants.
        _ => return false,
    };
    matches!(
        source,
        ConnectionError::ConnectionClosed(close)
            if close.error_code == TransportErrorCode::crypto(NO_APPLICATION_PROTOCOL)
    )
}

/// Unlinking the host unlinks it right away; its links follow (lightyear unlinks the links of
/// an unlinked endpoint, closing their sessions).
fn unlink_host(
    trigger: On<Unlink>,
    hosts: Query<(), (With<IrohHost>, Without<Unlinked>)>,
    mut commands: Commands,
) {
    if hosts.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(Unlinked {
            reason: trigger.reason.clone(),
        });
    }
}

/// An unlinked host or client drops its endpoint and invite; `LinkStart` opens a new one.
fn close_endpoint(
    trigger: On<Add<Unlinked>>,
    owners: Query<&Children, Or<(With<IrohHost>, With<IrohClient>)>>,
    endpoints: Query<(), With<EndpointOfOwner>>,
    mut commands: Commands,
) {
    let Ok(children) = owners.get(trigger.entity) else {
        return;
    };
    for child in children.iter().filter(|child| endpoints.contains(*child)) {
        commands.entity(child).try_despawn();
    }
    commands.entity(trigger.entity).remove::<Invite>();
}

/// A host accepts every peer and gives the session a `Link` entity of its own.
fn on_session_request(
    mut request: On<SessionRequest>,
    endpoints: Query<&ChildOf>,
    hosts: Query<(), With<IrohHost>>,
    mut commands: Commands,
) {
    let host = endpoints
        .get(request.endpoint_entity)
        .map(ChildOf::parent)
        .ok()
        .filter(|owner| hosts.contains(*owner));
    let Some(host) = host else {
        request.respond(SessionResponse::rejected("not hosting"));
        return;
    };
    let link = commands
        .spawn((
            LinkOf { endpoint: host },
            Link::default().with_mtu(LinkMtu::new(IROH_MTU)),
            RemoteId(peer_id(request.peer_id)),
            RemoteEndpointId(request.peer_id),
            PeerAddr(NO_SOCKET_ADDR),
            Name::new("IrohLinkOf"),
        ))
        .id();
    commands
        .entity(request.session_entity)
        .insert(AeronetLinkOf(link));
    info!("peer {} joined", request.peer_id);
    request.respond(SessionResponse::Accepted);
}

/// In `Last`, as the app exits: the connections close.
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct CloseEndpoints;

/// Closes the endpoints before the app exits, so peers see the connections close right away
/// instead of after QUIC's idle timeout.
fn close_endpoints_on_exit(
    mut exit: MessageReader<AppExit>,
    endpoints: Query<&IrohEndpoint>,
    runtime: Res<BackgroundRuntime>,
) {
    if exit.read().last().is_none() {
        return;
    }
    let endpoints: Vec<Endpoint> = endpoints
        .iter()
        .map(|endpoint| endpoint.raw().clone())
        .collect();
    let close_all = async {
        for endpoint in &endpoints {
            endpoint.close().await;
        }
    };
    runtime
        .0
        .block_on(async { _ = tokio::time::timeout(Duration::from_millis(500), close_all).await });
}

/// Gives the host its invite code once it has a relay, so peers can dial it by ID alone.
fn publish_invite(
    endpoints: Query<(Entity, &IrohEndpoint, &ChildOf), With<InvitePending>>,
    network: Res<IrohNetwork>,
    mut commands: Commands,
) {
    for (entity, endpoint, child_of) in &endpoints {
        let reachable = match *network {
            IrohNetwork::Internet | IrohNetwork::RelayOnly => {
                endpoint.addr().relay_urls().next().is_some()
            }
            #[cfg(test)]
            IrohNetwork::Local => true,
        };
        if !reachable {
            continue;
        }
        commands
            .entity(child_of.parent())
            .insert(Invite(endpoint.id()));
        commands.entity(entity).remove::<InvitePending>();
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use bytes::Bytes;
    use lightyear::prelude::server::*;

    use super::*;

    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((
            IrohTransportPlugin {
                network: IrohNetwork::Local,
            },
            lightyear_raw_connection::server::RawConnectionPlugin,
        ));
        app
    }

    fn update_until(app: &mut App, what: &str, mut done: impl FnMut(&mut World) -> bool) {
        let start = Instant::now();
        while !done(app.world_mut()) {
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "timed out waiting for {what}"
            );
            app.update();
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    fn linked_links(world: &mut World) -> Vec<Entity> {
        world
            .query_filtered::<Entity, (With<LinkOf>, With<Linked>)>()
            .iter(world)
            .collect()
    }

    /// A host and a client in one app, dialing each other directly on this machine; the host is
    /// a `RawServer`, as in `server.rs`.
    /// Returns the host, the client and the host's link to the client.
    fn linked_pair(app: &mut App) -> (Entity, Entity, Entity) {
        linked_pair_with(app, SecretKey::generate())
    }

    /// An open host, and the address to dial it at.
    fn open_host(app: &mut App) -> (Entity, EndpointAddr) {
        let host = app
            .world_mut()
            .spawn((
                IrohHost {
                    secret_key: SecretKey::generate(),
                },
                RawServer,
            ))
            .id();
        app.world_mut().trigger(LinkStart { entity: host });
        update_until(app, "the host to open", |world| {
            world.get::<Linked>(host).is_some()
        });
        update_until(app, "the invite", |world| {
            world.get::<Invite>(host).is_some()
        });
        let world = app.world_mut();
        let host_addr = world.query::<&IrohEndpoint>().single(world).unwrap().addr();
        (host, host_addr)
    }

    /// [`linked_pair`], the client joining with `secret_key`.
    fn linked_pair_with(app: &mut App, secret_key: SecretKey) -> (Entity, Entity, Entity) {
        let (host, host_addr) = open_host(app);
        let world = app.world_mut();
        let client = world
            .spawn(IrohClient::bundle(host_addr, secret_key, Link::default()))
            .id();
        world.trigger(LinkStart { entity: client });
        update_until(app, "the client to link", |world| {
            world.get::<Linked>(client).is_some() && !linked_links(world).is_empty()
        });
        let link = linked_links(app.world_mut())[0];
        (host, client, link)
    }

    fn unlinked_or_gone(world: &World, entity: Entity) -> bool {
        world.get_entity(entity).is_err() || world.get::<Unlinked>(entity).is_some()
    }

    #[test]
    fn the_hosts_link_knows_the_clients_endpoint() {
        let mut app = app();
        let secret_key = SecretKey::generate();
        let endpoint_id = secret_key.public();
        let (_, _, link) = linked_pair_with(&mut app, secret_key);
        let world = app.world();
        assert_eq!(
            world.get::<RemoteEndpointId>(link),
            Some(&RemoteEndpointId(endpoint_id))
        );
        assert_eq!(
            world.get::<RemoteId>(link).map(|remote| remote.0),
            Some(peer_id(endpoint_id))
        );
    }

    #[test]
    fn a_host_refuses_a_client_of_another_version() {
        let mut app = app();
        let (_, host_addr) = open_host(&mut app);
        let world = app.world_mut();
        let client = world
            .spawn(IrohClient::bundle(
                host_addr,
                SecretKey::generate(),
                Link::default(),
            ))
            .id();
        world
            .get_mut::<IrohClient>(client)
            .unwrap()
            .protocol_version ^= 1;
        world.trigger(LinkStart { entity: client });
        update_until(&mut app, "the refusal", |world| {
            world
                .get::<Unlinked>(client)
                .is_some_and(|unlinked| unlinked.reason != UnlinkReason::Initial)
        });
        let world = app.world_mut();
        assert!(world.get::<RefusedForProtocolVersion>(client).is_some());
        assert_eq!(world.query::<&LinkOf>().iter(world).count(), 0);
    }

    #[test]
    fn a_secret_key_file_keeps_its_key() {
        let dir = std::env::temp_dir().join(format!("kyper-key-{}", std::process::id()));
        let path = dir.join("identity.key");
        let created = load_or_create_secret_key(&path).unwrap();
        let loaded = load_or_create_secret_key(&path).unwrap();
        assert_eq!(loaded.public(), created.public());
        let other = SecretKey::generate();
        assert!(write_secret_key(&path, &other).is_err(), "never replaced");
        let files = std::fs::read_dir(&dir).unwrap().count();
        assert_eq!(files, 1, "nothing temporary stays");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }

        std::fs::write(&path, b"not a key").unwrap();
        assert!(load_or_create_secret_key(&path).is_err());
        assert_eq!(std::fs::read(&path).unwrap(), b"not a key", "left alone");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn datagrams_go_both_ways() {
        let mut app = app();
        let (_, client, link) = linked_pair(&mut app);
        let world = app.world_mut();
        assert_eq!(world.get::<Link>(link).unwrap().mtu(), IROH_MTU);
        world
            .get_mut::<Link>(client)
            .unwrap()
            .send
            .push(Bytes::from_static(b"ping"));
        update_until(&mut app, "the ping", |world| {
            world.get::<Link>(link).unwrap().recv.len() > 0
        });
        let world = app.world_mut();
        assert_eq!(
            &world.get_mut::<Link>(link).unwrap().recv.pop().unwrap()[..],
            b"ping"
        );

        world
            .get_mut::<Link>(link)
            .unwrap()
            .send
            .push(Bytes::from(vec![7; IROH_MTU]));
        update_until(&mut app, "the pong", |world| {
            world.get::<Link>(client).unwrap().recv.len() > 0
        });
        let world = app.world_mut();
        assert_eq!(
            world
                .get_mut::<Link>(client)
                .unwrap()
                .recv
                .pop()
                .unwrap()
                .len(),
            IROH_MTU
        );
    }

    #[test]
    fn client_unlink_closes_the_hosts_link() {
        let mut app = app();
        let (_, client, link) = linked_pair(&mut app);
        app.world_mut().trigger(Unlink {
            entity: client,
            reason: UnlinkReason::UserRequested(None),
        });
        update_until(&mut app, "the host's link to close", |world| {
            unlinked_or_gone(world, link)
        });
        assert!(app.world().get::<Unlinked>(client).is_some());
    }

    #[test]
    fn host_unlink_closes_the_clients_link() {
        let mut app = app();
        let (_, client, link) = linked_pair(&mut app);
        app.world_mut().trigger(Unlink {
            entity: link,
            reason: UnlinkReason::UserRequested(None),
        });
        update_until(&mut app, "the client to unlink", |world| {
            world.get::<Unlinked>(client).is_some()
        });
    }

    /// `Unlink` instead of `Stop`: `Stop` on an iroh host panics (see [`IrohHost`]).
    #[test]
    fn unlinking_a_raw_server_host_stops_it_and_unlinks_its_clients() {
        let mut app = app();
        let (host, client, link) = linked_pair(&mut app);
        assert!(app.world().get::<Started>(host).is_some());
        assert!(app.world().get::<Connected>(link).is_some());
        app.world_mut().trigger(Unlink {
            entity: host,
            reason: UnlinkReason::UserRequested(None),
        });
        update_until(&mut app, "the client to unlink", |world| {
            world.get::<Unlinked>(client).is_some()
        });
        assert!(app.world().get::<Stopped>(host).is_some());
    }
}
