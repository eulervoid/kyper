//! Playing with others over the network (PLAN §2.3): host a match that others join by invite
//! code, or join someone else's.
//!
//! The game always runs the sim on lightyear's server setup: a local match is a hosted match
//! nobody can join. Local players write `ShipInput` into their ships directly, like the AI;
//! hosting only starts an iroh server that accepts other players. Joining switches the sim to
//! `SimRole::Client`: the host's match plays out on the predicted world, and the own ship
//! takes its input through lightyear.
//!
//! A host seats every player who joins in its [`Roster`] and publishes the roster, its
//! `MatchSettings` and its match on the session entity; players who joined show them in the
//! lobby, follow the host into the match, to the results and back to the lobby.

use avian2d::prelude::RigidBody;
use bevy::prelude::*;
use kyper_net::client::HostLinkEnd;
use kyper_net::iroh::{
    Invite, IrohNetwork, IrohTransportPlugin, SecretKey, load_or_create_secret_key,
};
use kyper_net::protocol::{HostMatch, HostRoster, HostRosterSlot, Readiness};
use kyper_net::{
    ClientTransport, NetClientPlugin, NetServerPlugin, NetSharedPlugin, ServerTransport,
};
use kyper_profile::identity_key_path;
use kyper_sim::prelude::*;
use lightyear::prelude::client::Client;
use lightyear::prelude::server::{ClientOf, Server, Stopped};
use lightyear::prelude::*;

use crate::roster::{Roster, RosterSlot};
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
    .add_observer(print_invite)
    .add_observer(mark_host_reached)
    .add_observer(interpolate_frames)
    .add_observer(mark_own_ship)
    .add_observer(seat_remote_player)
    .add_observer(unseat_remote_player)
    .add_systems(
        Update,
        (
            publish_roster.run_if(not(joined)),
            end_lost_session.run_if(joined),
            despawn_ended_links,
            follow_host_into_match
                .run_if(joined)
                .run_if(in_state(MatchState::Running))
                .run_if(not(in_state(GameState::Match))),
            follow_host_to_lobby
                .run_if(joined)
                .run_if(in_state(GameState::Results)),
        ),
    )
    // The host leaves its results behind with the results screen, which takes those who
    // joined back to the lobby too.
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
    /// Others can join the server entity's invite code; the match runs here.
    Host { server: Entity },
    /// Joined another player's host with the client entity; the host runs the match.
    Join { client: Entity },
}

/// Why the last session didn't start or ended without this game leaving it, shown in the
/// lobby until the next try.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SessionNotice {
    #[default]
    None,
    NotAnInviteCode,
    HostUnreachable,
    Kicked,
    HostLeft,
    HostLost,
}

/// Marks a client that connected to its host, to tell a host that went away from one that
/// was never reached.
#[derive(Component)]
struct HostReached;

/// Run condition: this game joined another player's host.
pub fn joined(session: Res<Session>) -> bool {
    matches!(*session, Session::Join { .. })
}

/// Starts hosting: the server gets its invite code once peers can reach it.
pub fn host(commands: &mut Commands) {
    let server = kyper_net::server::start_server(
        commands,
        ServerTransport::Iroh {
            secret_key: SecretKey::generate(),
        },
    );
    commands.insert_resource(Session::Host { server });
}

/// Joins the host with the invite code `code`.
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

/// The key this game joins hosts with, the same every run: hosts know the player by it. A
/// one-off key if it can't be kept.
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

/// Ends hosting or leaves the host; a local game stays as it is. Everyone who joined this
/// host is told it left and goes back to their lobby; its roster gives their slots to the AI.
pub fn leave(commands: &mut Commands, session: &mut Session) {
    match *session {
        Session::Local => return,
        Session::Host { server } => kyper_net::server::stop_server(commands, server),
        Session::Join { client } => {
            kyper_net::client::disconnect(commands, client);
            commands.insert_resource(SimRole::Server);
        }
    }
    *session = Session::Local;
}

fn mark_host_reached(
    trigger: On<Add<Connected>>,
    clients: Query<(), With<Client>>,
    mut commands: Commands,
) {
    if clients.contains(trigger.entity) {
        commands.entity(trigger.entity).insert(HostReached);
    }
}

/// The link to the host ended without this game leaving: back to the lobby, local again,
/// with a notice why. Ends a match or its results on the spot (no host migration).
fn end_lost_session(
    mut session: ResMut<Session>,
    clients: Query<(&Disconnected, Has<HostReached>)>,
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
    let Some(end) = HostLinkEnd::of(&disconnected.reason) else {
        return;
    };
    info!("left the host: {}", disconnected.reason);
    *notice = match (reached, end) {
        (false, _) => SessionNotice::HostUnreachable,
        (true, HostLinkEnd::Kicked) => SessionNotice::Kicked,
        (true, HostLinkEnd::HostLeft) => SessionNotice::HostLeft,
        (true, HostLinkEnd::Lost) => SessionNotice::HostLost,
    };
    *session = Session::Local;
    commands.insert_resource(SimRole::Server);
    commands.remove_resource::<MatchResults>();
    next_match.set(MatchState::Idle);
    next_state.set(GameState::Lobby);
}

/// Hosts and clients of sessions that ended go once they stopped or disconnected.
fn despawn_ended_links(
    session: Res<Session>,
    servers: Query<Entity, (With<Server>, With<Stopped>)>,
    clients: Query<Entity, (With<Client>, With<Disconnected>)>,
    mut commands: Commands,
) {
    let current = match *session {
        Session::Local => None,
        Session::Host { server } => Some(server),
        Session::Join { client } => Some(client),
    };
    for server in servers.iter().filter(|server| Some(*server) != current) {
        commands.entity(server).despawn();
    }
    for client in clients.iter().filter(|client| Some(*client) != current) {
        kyper_net::client::remove_client(&mut commands, client);
    }
}

/// `invite <code>` on stdout, for scripts that start a second game to join (`KYPER_JOIN`).
fn print_invite(trigger: On<Add<Invite>>, invites: Query<&Invite>) {
    if let Ok(invite) = invites.get(trigger.entity) {
        println!("invite {}", invite.0);
    }
}

/// A player joined this host: they take an AI ship, or are turned away if every ship is a
/// player's.
fn seat_remote_player(
    trigger: On<Add<Connected>>,
    clients: Query<&RemoteId, With<ClientOf>>,
    mut roster: ResMut<Roster>,
    mut commands: Commands,
) {
    let Ok(remote) = clients.get(trigger.entity) else {
        return;
    };
    if !roster.join_remote(trigger.entity, remote.0) {
        info!("no ship left for {:?}", remote.0);
        kyper_net::server::kick(&mut commands, trigger.entity);
    }
}

/// A player left this host (or was kicked): the AI takes their ship.
fn unseat_remote_player(trigger: On<Remove<Connected>>, mut roster: ResMut<Roster>) {
    // Read-only first, so the roster only reports a change when there is one.
    if roster
        .slots()
        .iter()
        .any(|slot| matches!(*slot, RosterSlot::Remote { client, .. } if client == trigger.entity))
    {
        roster.leave_remote(trigger.entity);
    }
}

/// Mirrors the roster on the session entity, for the players who joined.
fn publish_roster(roster: Res<Roster>, mut sessions: Query<&mut HostRoster>) {
    let published = HostRoster(
        roster
            .slots()
            .iter()
            .map(|slot| match *slot {
                RosterSlot::Local { .. } => HostRosterSlot::Local,
                RosterSlot::Remote { peer, .. } => HostRosterSlot::Remote {
                    peer,
                    readiness: Readiness::NotReady,
                },
                RosterSlot::Ai => HostRosterSlot::Ai,
            })
            .collect(),
    );
    for mut session in &mut sessions {
        session.set_if_neq(published.clone());
    }
}

/// Bodies are drawn between the last two ticks, so they move smoothly at any frame rate.
fn interpolate_frames(trigger: On<Add<RigidBody>>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(FrameInterpolate);
}

/// The ship the host gave this game arrived.
fn mark_own_ship(trigger: On<Add<Controlled>>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(LocalShip);
}

/// The host started a match: show it once the ship the host gave this game arrived.
fn follow_host_into_match(
    own_ships: Query<(), (With<Ship>, With<LocalShip>)>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if !own_ships.is_empty() {
        next_state.set(GameState::Match);
    }
}

/// The host left the results for the lobby.
fn follow_host_to_lobby(
    host_matches: Query<&HostMatch>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if host_matches
        .iter()
        .any(|host_match| matches!(host_match, HostMatch::Idle | HostMatch::Countdown { .. }))
    {
        next_state.set(GameState::Lobby);
    }
}
