//! A client: connects to the server, predicts the world, sends inputs for its own ship.

use std::net::{Ipv4Addr, SocketAddr};

use avian2d::prelude::*;
use bevy::prelude::*;
use kyper_sim::asteroid::{AsteroidFieldConfig, asteroid_physics};
use kyper_sim::canister::canister_physics;
use kyper_sim::grappler::grappler_physics;
use kyper_sim::mine::mine_physics;
use kyper_sim::pickup::pickup_physics;
use kyper_sim::prelude::*;
use kyper_sim::salvage::derelict_physics;
use kyper_sim::scavenger::{nest_physics, scavenger_physics};
use kyper_sim::seeker::seeker_physics;
use kyper_sim::sentry::sentry_physics;
use kyper_sim::transport::{Transport, transport_physics};
use lightyear::netcode::NetcodeClient;
use lightyear::netcode::client_plugin::NetcodeConfig;
use lightyear::prelude::client::*;
use lightyear::prelude::input::native::{ActionState, InputMarker, NativeBuffer};
use lightyear::prelude::*;

use crate::iroh::IrohClient;
use crate::protocol::{HostMatch, HostSettings, PlayerId};
use crate::shared::{self, ClientTransport, HostUnlinkReason};
use crate::shots;

/// Lets the app join a server: lightyear's `ClientPlugins` and the physics replicated bodies
/// don't carry. Add [`NetSharedPlugin`](crate::shared::NetSharedPlugin) after it, then
/// [`connect`].
///
/// The app writes the own ship's input to `ActionState<ShipInput>` on the entity with
/// `InputMarker<ShipInput>`.
pub struct NetClientPlugin;

impl Plugin for NetClientPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ClientPlugins {
            tick_duration: shared::tick_duration(),
        })
        .add_plugins(shots::client_plugin)
        .add_systems(Update, (follow_host_match, follow_host_settings))
        .add_observer(leave_host_match)
        .add_observer(on_controlled)
        .add_observer(drop_player_inputs)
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
    }
}

/// Spawns the client entity and connects it. Over iroh, the app needs
/// [`IrohTransportPlugin`](crate::iroh::IrohTransportPlugin) (after `NetClientPlugin`).
/// `link_conditioner` simulates a worse network for packets from the server, for tests.
pub fn connect(
    commands: &mut Commands,
    transport: ClientTransport,
    link_conditioner: Option<LinkConditionerConfig>,
) -> Result<Entity> {
    commands.insert_resource(PredictionManager::default());
    let link = Link::default().with_conditioner(link_conditioner.map(RecvLinkConditioner::new));
    let base = (Name::new("Client"), Client, ReplicationReceiver);
    // The link goes into the spawn: lightyear sizes its fragments from the link it starts with.
    let client = match transport {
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
    Ok(client)
}

/// Leaves the host: closes the link, which despawns everything the host replicated. The
/// client entity stays, disconnected, for the app to despawn ([`remove_client`]).
pub fn disconnect(commands: &mut Commands, client: Entity) {
    commands.trigger(Unlink {
        entity: client,
        reason: UnlinkReason::UserRequested(None),
    });
}

/// How a connected client's link to the host ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HostLinkEnd {
    Kicked,
    /// The host closed the connection: it stopped hosting or quit.
    HostLeft,
    /// The host stopped answering (crashed, or the network failed) or the link broke.
    Lost,
}

impl HostLinkEnd {
    /// How the link ended, or `None` while it hasn't: a client is `Disconnected` (for no
    /// reason yet) from its spawn until it connects.
    pub fn of(reason: &DisconnectedReason) -> Option<Self> {
        match reason {
            DisconnectedReason::Unknown | DisconnectedReason::LinkFailed(UnlinkReason::Initial) => {
                None
            }
            DisconnectedReason::LinkFailed(UnlinkReason::ByPeer(text))
            | DisconnectedReason::ByPeer(Some(text))
                if text == HostUnlinkReason::Kicked.text() =>
            {
                Some(Self::Kicked)
            }
            DisconnectedReason::LinkFailed(UnlinkReason::ByPeer(_))
            | DisconnectedReason::ByPeer(_) => Some(Self::HostLeft),
            DisconnectedReason::LinkFailed(_)
            | DisconnectedReason::UserRequested(_)
            | DisconnectedReason::TransportError(_) => Some(Self::Lost),
        }
    }
}

/// Removes a disconnected client and what [`connect`] set up for it.
pub fn remove_client(commands: &mut Commands, client: Entity) {
    commands.entity(client).try_despawn();
    commands.remove_resource::<PredictionManager>();
}

/// Follows the host's match: plays along while it runs, then keeps its results until the
/// host is back in the lobby. (Clients have no `SimRng`.)
fn follow_host_match(
    sessions: Query<&HostMatch, Changed<HostMatch>>,
    role: Res<SimRole>,
    state: Res<State<MatchState>>,
    mut next_match: ResMut<NextState<MatchState>>,
    mut commands: Commands,
) {
    // On a host the entity is its own.
    if role.is_authoritative() {
        return;
    }
    for host_match in &sessions {
        info!("the host's match: {host_match:?}");
        let match_state = match host_match {
            HostMatch::Idle => {
                commands.remove_resource::<MatchResults>();
                MatchState::Idle
            }
            HostMatch::Running(running) => {
                commands.insert_resource(*running);
                commands.remove_resource::<MatchResults>();
                MatchState::Running
            }
            HostMatch::Over(results) => {
                commands.insert_resource(results.clone());
                MatchState::Idle
            }
        };
        if *state.get() != match_state {
            next_match.set(match_state);
        }
    }
}

/// The lobby shows the host's settings.
fn follow_host_settings(
    sessions: Query<&HostSettings, Changed<HostSettings>>,
    role: Res<SimRole>,
    mut settings: ResMut<MatchSettings>,
) {
    if role.is_authoritative() {
        return;
    }
    for session in &sessions {
        settings.set_if_neq(session.0.clone());
    }
}

/// The host is gone: its match ended.
fn leave_host_match(
    _: On<Remove<HostMatch>>,
    role: Res<SimRole>,
    mut next_match: ResMut<NextState<MatchState>>,
) {
    if !role.is_authoritative() {
        info!("the host's session ended");
        next_match.set(MatchState::Idle);
    }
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

/// The host's AI took over a ship whose player left: predict it from its replicated
/// `ShipInput`, like every AI ship, instead of the player's last inputs.
fn drop_player_inputs(trigger: On<Remove<PlayerId>>, mut commands: Commands) {
    commands.entity(trigger.entity).try_remove::<(
        ActionState<ShipInput>,
        NativeBuffer<ShipInput>,
        InputMarker<ShipInput>,
    )>();
}

/// The collider follows the replicated `AsteroidShape` in the sim.
fn asteroid_blueprint(
    trigger: On<Add<Asteroid>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<AsteroidFieldConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(asteroid_physics(&config));
    }
}

fn pickup_blueprint(
    trigger: On<Add<Pickup>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<PickupConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(pickup_physics(&config));
    }
}

fn canister_blueprint(
    trigger: On<Add<Canister>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<CanisterConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(canister_physics(&config));
    }
}

fn transport_blueprint(
    trigger: On<Add<Transport>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<TransportConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(transport_physics(&config));
    }
}

fn mine_blueprint(
    trigger: On<Add<Mine>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<MineConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(mine_physics(&config));
    }
}

fn seeker_blueprint(
    trigger: On<Add<Seeker>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<SeekerConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(seeker_physics(&config));
    }
}

fn sentry_blueprint(
    trigger: On<Add<Sentry>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<SentryConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(sentry_physics(&config));
    }
}

fn grappler_blueprint(
    trigger: On<Add<Grappler>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<GrapplerConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(grappler_physics(&config));
    }
}

fn scavenger_blueprint(
    trigger: On<Add<Scavenger>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<ScavengerConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(scavenger_physics(&config));
    }
}

fn nest_blueprint(
    trigger: On<Add<Nest>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<ScavengerConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(nest_physics(&config));
    }
}

fn derelict_blueprint(
    trigger: On<Add<Derelict>>,
    derelicts: Query<&Derelict, Without<RigidBody>>,
    config: Res<SalvageConfig>,
    mut commands: Commands,
) {
    if let Ok(derelict) = derelicts.get(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(derelict_physics(derelict.kind, &config));
    }
}
