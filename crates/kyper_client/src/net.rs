//! Playing with others over the network (PLAN §2.3): join a `kyper_server` by its invite
//! code. The lobby's Host starts one next to the game and joins it (`child_server`).
//!
//! The game always runs the sim on lightyear's server setup: a local match is a server
//! nobody can join. Local players write `ShipInput` into their ships directly, like the AI.
//! Joining switches the sim to `SimRole::Client`: the server's match plays out on the
//! predicted world, and the own ship takes its input through lightyear.
//!
//! The server publishes its roster, `MatchSettings` and match on the session entity; a game
//! that joined shows them in the lobby, follows the server into the match, to the results
//! and back to the lobby.

use avian2d::prelude::RigidBody;
use bevy::prelude::*;
use kyper_net::client::ServerLinkEnd;
use kyper_net::iroh::{IrohNetwork, IrohTransportPlugin, SecretKey, load_or_create_secret_key};
use kyper_net::protocol::ServerMatch;
use kyper_net::{ClientTransport, NetClientPlugin, NetServerPlugin, NetSharedPlugin};
use kyper_profile::identity_key_path;
use kyper_sim::prelude::*;
use lightyear::prelude::client::Client;
use lightyear::prelude::*;

use crate::child_server::ChildServer;
use crate::{GameState, LocalShip};

pub fn plugin(app: &mut App) {
    app.add_plugins((
        NetServerPlugin,
        NetClientPlugin,
        NetSharedPlugin {
            role: SimRole::Server,
        },
        // After the lightyear plugins, which add the link plugins it builds on.
        IrohTransportPlugin {
            network: IrohNetwork::Internet,
        },
    ))
    .init_resource::<Session>()
    .init_resource::<SessionNotice>()
    .add_observer(mark_server_reached)
    .add_observer(interpolate_frames)
    .add_observer(mark_own_ship)
    .add_systems(
        Update,
        (
            end_lost_session.run_if(joined),
            despawn_ended_links,
            follow_server_into_match
                .run_if(joined)
                .run_if(in_state(MatchState::Running))
                .run_if(not(in_state(GameState::Match))),
            follow_server_to_lobby
                .run_if(joined)
                .run_if(in_state(GameState::Results)),
        ),
    )
    // The results go with the results screen.
    .add_systems(OnExit(GameState::Results), |mut commands: Commands| {
        commands.remove_resource::<MatchResults>();
    });
}

/// How this game takes part in matches.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Session {
    /// Only local players; nobody can join.
    #[default]
    Local,
    /// Joined a `kyper_server` with the client entity; the server runs the match.
    Join { client: Entity },
}

/// Why the last session didn't start or ended without this game leaving it, shown in the
/// lobby until the next try.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SessionNotice {
    #[default]
    None,
    NotAnInviteCode,
    ServerUnreachable,
    Kicked,
    ServerStopped,
    ServerLost,
    /// Host: there is no `kyper_server` next to the game's executable.
    ServerMissing,
    /// Host: `kyper_server` didn't start or ended before giving its invite code.
    ServerFailed,
}

/// Marks a client that connected to its server, to tell a server that went away from one
/// that was never reached.
#[derive(Component)]
struct ServerReached;

/// Run condition: this game joined a server.
pub fn joined(session: Res<Session>) -> bool {
    matches!(*session, Session::Join { .. })
}

/// Joins the server with the invite code `code`.
pub fn join(commands: &mut Commands, code: &str) -> Result {
    let host = code.trim().parse()?;
    let transport = ClientTransport::Iroh {
        host,
        network: IrohNetwork::Internet,
        secret_key: identity_key(),
    };
    let client = kyper_net::client::connect(commands, transport, None)?;
    commands.insert_resource(SimRole::Client);
    commands.insert_resource(Session::Join { client });
    Ok(())
}

/// The key this game joins servers with, the same every run: servers know the player by it.
/// A one-off key if it can't be kept.
fn identity_key() -> SecretKey {
    let Some(path) = identity_key_path() else {
        warn!("no place for the identity key: joining as a new player");
        return SecretKey::generate();
    };
    load_or_create_secret_key(&path).unwrap_or_else(|error| {
        warn!(
            "identity key {}: {error}; joining as a new player",
            path.display()
        );
        SecretKey::generate()
    })
}

/// Leaves the server, and stops it if this game started it; a local game stays as it is.
pub fn leave(commands: &mut Commands, session: &mut Session) {
    commands.remove_resource::<ChildServer>();
    if let Session::Join { client } = *session {
        kyper_net::client::disconnect(commands, client);
        commands.insert_resource(SimRole::Server);
    }
    *session = Session::Local;
}

fn mark_server_reached(
    trigger: On<Add<Connected>>,
    clients: Query<(), With<Client>>,
    mut commands: Commands,
) {
    if clients.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(ServerReached);
    }
}

/// The link to the server ended without this game leaving: back to the lobby, local again,
/// with a notice why. Ends a match or its results on the spot. A server this game started
/// is stopped too.
fn end_lost_session(
    mut session: ResMut<Session>,
    clients: Query<(&Disconnected, Has<ServerReached>)>,
    mut notice: ResMut<SessionNotice>,
    mut next_state: ResMut<NextState<GameState>>,
    mut next_match: ResMut<NextState<MatchState>>,
    mut commands: Commands,
) {
    let Session::Join { client } = *session else {
        return;
    };
    let Ok((disconnected, reached)) = clients.get(client) else {
        return;
    };
    let Some(end) = ServerLinkEnd::of(&disconnected.reason) else {
        return;
    };
    info!("left the server: {}", disconnected.reason);
    *notice = match (reached, end) {
        (false, _) => SessionNotice::ServerUnreachable,
        (true, ServerLinkEnd::Kicked) => SessionNotice::Kicked,
        (true, ServerLinkEnd::ServerStopped) => SessionNotice::ServerStopped,
        (true, ServerLinkEnd::Lost) => SessionNotice::ServerLost,
    };
    *session = Session::Local;
    commands.remove_resource::<ChildServer>();
    commands.insert_resource(SimRole::Server);
    commands.remove_resource::<MatchResults>();
    next_match.set(MatchState::Idle);
    next_state.set(GameState::Lobby);
}

/// Clients of sessions that ended go once they disconnected.
fn despawn_ended_links(
    session: Res<Session>,
    clients: Query<Entity, (With<Client>, With<Disconnected>)>,
    mut commands: Commands,
) {
    let current = match *session {
        Session::Local => None,
        Session::Join { client } => Some(client),
    };
    for client in clients.iter().filter(|client| Some(*client) != current) {
        kyper_net::client::remove_client(&mut commands, client);
    }
}

/// Bodies are drawn between the last two ticks, so they move smoothly at any frame rate.
/// A body can arrive and go in the same batch (a dropped mine the blast of another sets
/// off), so it may be gone by the time the insert runs.
fn interpolate_frames(trigger: On<Add<RigidBody>>, mut commands: Commands) {
    commands.entity(trigger.entity).try_insert(FrameInterpolate);
}

/// The ship the server gave this game arrived.
fn mark_own_ship(trigger: On<Add<Controlled>>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(LocalShip);
}

/// The server started a match: show it once the ship it gave this game arrived.
fn follow_server_into_match(
    own_ships: Query<(), (With<Ship>, With<LocalShip>)>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if !own_ships.is_empty() {
        next_state.set(GameState::Match);
    }
}

/// The server left the results for the lobby.
fn follow_server_to_lobby(
    server_matches: Query<&ServerMatch>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if server_matches.iter().any(|server_match| {
        matches!(
            server_match,
            ServerMatch::Idle | ServerMatch::Countdown { .. }
        )
    }) {
        next_state.set(GameState::Lobby);
    }
}
