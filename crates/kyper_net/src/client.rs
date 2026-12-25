//! A client: connects to the server, predicts the world, sends inputs for its own ship.

use std::net::{Ipv4Addr, SocketAddr};

use avian2d::prelude::*;
use bevy::prelude::*;
use kyper_sim::asteroid::asteroid_physics;
use kyper_sim::canister::canister_physics;
use kyper_sim::grappler::grappler_physics;
use kyper_sim::guards::guard_probe_body;
use kyper_sim::guards::guard_scout_physics;
use kyper_sim::machine::machine_physics;
use kyper_sim::mine::mine_physics;
use kyper_sim::pickup::pickup_physics;
use kyper_sim::prelude::*;
use kyper_sim::probe::probe_physics;
use kyper_sim::salvage::derelict_physics;
use kyper_sim::scavenger::nest_physics;
use kyper_sim::seeker::seeker_physics;
use kyper_sim::transport::{Transport, transport_physics};
use kyper_sim::tug::tug_physics;
use kyper_sim::{decoy::decoy_physics, flare::flare_physics};
use lightyear::netcode::NetcodeClient;
use lightyear::netcode::client_plugin::NetcodeConfig;
use lightyear::prelude::client::*;
use lightyear::prelude::input::native::InputMarker;
use lightyear::prelude::*;

use crate::correction;
use crate::drift;
use crate::iroh::IrohClient;
use crate::protocol::{PlayerId, ServerMatch};
use crate::shared::{self, ClientTransport, ServerUnlinkReason};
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
        .add_plugins(correction::plugin)
        .add_plugins(drift::client_plugin)
        .add_plugins(crate::finds::client_plugin)
        .add_systems(Update, (follow_server_match, receive_machine_alarms))
        .add_observer(leave_server_match)
        .add_observer(on_controlled)
        // The collider follows the replicated `AsteroidShape` in the sim.
        .add_observer(blueprint::<Asteroid, _, _>(asteroid_physics))
        .add_observer(blueprint::<Pickup, _, _>(pickup_physics))
        .add_observer(blueprint::<Canister, _, _>(canister_physics))
        .add_observer(machine_blueprint)
        .add_observer(blueprint::<Transport, _, _>(transport_physics))
        .add_observer(blueprint::<Mine, _, _>(mine_physics))
        .add_observer(blueprint::<Seeker, _, _>(seeker_physics))
        .add_observer(blueprint::<Probe, _, _>(probe_physics))
        .add_observer(blueprint::<GuardProbe, _, _>(guard_probe_body))
        .add_observer(blueprint::<Flare, _, _>(flare_physics))
        .add_observer(blueprint::<Decoy, _, _>(decoy_physics))
        .add_observer(blueprint::<Grappler, _, _>(grappler_physics))
        .add_observer(blueprint::<GuardScout, _, _>(|config: &GuardConfig| {
            guard_scout_physics(&config.scout)
        }))
        .add_observer(blueprint::<Tug, _, _>(tug_physics))
        .add_observer(blueprint::<Nest, _, _>(nest_physics))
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
                protocol_id: shared::PROTOCOL_VERSION,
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
        ClientTransport::Iroh {
            host, secret_key, ..
        } => commands.spawn((base, RawClient, IrohClient::bundle(host, secret_key, link))),
    }
    .id();
    commands.trigger(Connect { entity: client });
    Ok(client)
}

/// Leaves the server: closes the link, which despawns everything the server replicated. The
/// client entity stays, disconnected, for the app to despawn ([`remove_client`]).
pub fn disconnect(commands: &mut Commands, client: Entity) {
    commands.trigger(Unlink {
        entity: client,
        reason: UnlinkReason::UserRequested(None),
    });
}

/// How a client's link to the server ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerLinkEnd {
    /// The server closed it.
    Closed(ServerUnlinkReason),
    /// The server didn't answer or stopped answering (crashed, or the network failed), or the
    /// link broke.
    Lost,
}

impl ServerLinkEnd {
    /// How the link ended, or `None` if it never started.
    pub fn of(reason: &UnlinkReason) -> Option<Self> {
        match reason {
            UnlinkReason::Initial => None,
            // A server that quit gives no reason.
            UnlinkReason::ByPeer(text) => Some(Self::Closed(
                ServerUnlinkReason::from_close_text(text)
                    .unwrap_or(ServerUnlinkReason::ServerStopped),
            )),
            UnlinkReason::ServerStopped => Some(Self::Closed(ServerUnlinkReason::ServerStopped)),
            UnlinkReason::UserRequested(_) | UnlinkReason::TransportError(_) => Some(Self::Lost),
        }
    }
}

/// Removes a disconnected client and what [`connect`] set up for it.
pub fn remove_client(commands: &mut Commands, client: Entity) {
    commands.entity(client).try_despawn();
    commands.remove_resource::<PredictionManager>();
}

/// Follows the server's match: plays along while it runs, then keeps its results until the
/// server is back in the lobby. (Clients have no `SimRng`.)
fn follow_server_match(
    sessions: Query<&ServerMatch, Changed<ServerMatch>>,
    role: Res<SimRole>,
    state: Res<State<MatchState>>,
    mut next_match: ResMut<NextState<MatchState>>,
    mut commands: Commands,
) {
    // On the server the entity is its own.
    if role.is_authoritative() {
        return;
    }
    for server_match in &sessions {
        info!("the server's match: {server_match:?}");
        let match_state = match server_match {
            ServerMatch::Idle | ServerMatch::Countdown { .. } => {
                commands.remove_resource::<MatchResults>();
                MatchState::Idle
            }
            ServerMatch::Running(running) => {
                commands.insert_resource(*running);
                commands.remove_resource::<MatchResults>();
                MatchState::Running
            }
            ServerMatch::Over(results) => {
                commands.insert_resource(results.clone());
                MatchState::Idle
            }
        };
        if *state.get() != match_state {
            next_match.set(match_state);
        }
    }
}

/// The server's alarms about the own machines become the sim's, as in a local match.
fn receive_machine_alarms(
    mut clients: Query<&mut MessageReceiver<MachineAlarm>, With<Client>>,
    mut alarms: MessageWriter<MachineAlarm>,
) {
    for mut receiver in &mut clients {
        alarms.write_batch(receiver.receive());
    }
}

/// The server is gone: its match ended.
fn leave_server_match(
    _: On<Remove<ServerMatch>>,
    role: Res<SimRole>,
    mut next_match: ResMut<NextState<MatchState>>,
) {
    if !role.is_authoritative() {
        info!("the server's session ended");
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

/// Gives each replicated `T` the physics it has in the sim, made from the config `C`, unless it
/// has them already.
fn blueprint<T: Component, C: Resource, B: Bundle>(
    physics: impl Fn(&C) -> B + Send + Sync + 'static,
) -> impl Fn(On<Add<T>>, Query<(), Without<RigidBody>>, Res<C>, Commands) + Send + Sync + 'static {
    move |trigger, without_body, config, mut commands| {
        if without_body.contains(trigger.entity) {
            commands.entity(trigger.entity).insert(physics(&config));
        }
    }
}

/// Unlike with [`blueprint`], the physics depend on the kind of machine.
fn machine_blueprint(
    trigger: On<Add<Machine>>,
    without_body: Query<&Machine, Without<RigidBody>>,
    bodies: MachineBodies,
    mut commands: Commands,
) {
    if let Ok(machine) = without_body.get(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(machine_physics(bodies.of(machine.kind)));
    }
}

/// Unlike with [`blueprint`], the physics depend on the kind of derelict.
fn derelict_blueprint(
    trigger: On<Add<Derelict>>,
    derelicts: Query<&Derelict, Without<RigidBody>>,
    config: Res<SalvageConfig>,
    modules: Res<ModuleConfig>,
    mut commands: Commands,
) {
    if let Ok(derelict) = derelicts.get(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(derelict_physics(&derelict.kind, &config, &modules));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shared::TurnedAway;

    #[test]
    fn a_player_learns_why_they_were_turned_away() {
        for why in [TurnedAway::AlreadyPlaying, TurnedAway::ServerFull] {
            let reason = ServerUnlinkReason::TurnedAway(why);
            // As it arrives: `lightyear_aeronet` sends the reason's display text.
            let received = UnlinkReason::ByPeer(reason.unlink_reason().to_string());
            assert_eq!(
                ServerLinkEnd::of(&received),
                Some(ServerLinkEnd::Closed(reason))
            );
        }
        assert_eq!(
            ServerLinkEnd::of(&UnlinkReason::ByPeer(String::new())),
            Some(ServerLinkEnd::Closed(ServerUnlinkReason::ServerStopped))
        );
        assert_eq!(ServerLinkEnd::of(&UnlinkReason::Initial), None);
    }
}
