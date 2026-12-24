//! A client: connects to the server, predicts the world, sends inputs for its own ship.

use std::net::{Ipv4Addr, SocketAddr};

use avian2d::prelude::*;
use bevy::prelude::*;
use kyper_sim::asteroid::{AsteroidFieldConfig, asteroid_physics};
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
use kyper_sim::scavenger::{nest_physics, scavenger_physics};
use kyper_sim::seeker::seeker_physics;
use kyper_sim::sentry::sentry_physics;
use kyper_sim::transport::{Transport, transport_physics};
use kyper_sim::{decoy::decoy_physics, flare::flare_physics};
use lightyear::netcode::NetcodeClient;
use lightyear::netcode::client_plugin::NetcodeConfig;
use lightyear::prelude::client::*;
use lightyear::prelude::input::native::InputMarker;
use lightyear::prelude::*;

use crate::correction;
use crate::drift;
use crate::iroh::IrohClient;
use crate::protocol::{PlayerId, ServerMatch, ServerSettings};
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
        .add_systems(
            Update,
            (
                follow_server_match,
                follow_server_settings,
                receive_machine_alarms,
            ),
        )
        .add_observer(leave_server_match)
        .add_observer(on_controlled)
        .add_observer(asteroid_blueprint)
        .add_observer(pickup_blueprint)
        .add_observer(canister_blueprint)
        .add_observer(machine_blueprint)
        .add_observer(transport_blueprint)
        .add_observer(mine_blueprint)
        .add_observer(seeker_blueprint)
        .add_observer(probe_blueprint)
        .add_observer(guard_probe_blueprint)
        .add_observer(flare_blueprint)
        .add_observer(decoy_blueprint)
        .add_observer(sentry_blueprint)
        .add_observer(grappler_blueprint)
        .add_observer(guard_scout_blueprint)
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

/// The lobby shows the server's settings.
fn follow_server_settings(
    sessions: Query<&ServerSettings, Changed<ServerSettings>>,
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

fn probe_blueprint(
    trigger: On<Add<Probe>>,
    without_body: Query<(), Without<RigidBody>>,
    probes: Query<(), With<Probe>>,
    config: Res<ProbeConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) && probes.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(probe_physics(&config));
    }
}

fn guard_probe_blueprint(
    trigger: On<Add<GuardProbe>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<GuardConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(guard_probe_body(&config));
    }
}

fn flare_blueprint(
    trigger: On<Add<Flare>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<FlareConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(flare_physics(&config));
    }
}

fn decoy_blueprint(
    trigger: On<Add<Decoy>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<DecoyConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(decoy_physics(&config));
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

fn guard_scout_blueprint(
    trigger: On<Add<GuardScout>>,
    without_body: Query<(), Without<RigidBody>>,
    config: Res<GuardConfig>,
    mut commands: Commands,
) {
    if without_body.contains(trigger.entity) {
        commands
            .entity(trigger.entity)
            .insert(guard_scout_physics(&config.scout));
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
