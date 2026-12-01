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
use kyper_net::iroh::{Invite, IrohNetwork, IrohTransportPlugin};
use kyper_net::protocol::{HostMatch, HostRoster, HostRosterSlot};
use kyper_net::{
    ClientTransport, NetClientPlugin, NetServerPlugin, NetSharedPlugin, ServerTransport,
};
use kyper_sim::prelude::*;
use lightyear::prelude::server::ClientOf;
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
    .add_observer(print_invite)
    .add_observer(interpolate_frames)
    .add_observer(mark_own_ship)
    .add_observer(seat_remote_player)
    .add_observer(unseat_remote_player)
    .add_systems(
        Update,
        (
            publish_roster.run_if(not(joined)),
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

/// Run condition: this game joined another player's host.
pub fn joined(session: Res<Session>) -> bool {
    matches!(*session, Session::Join { .. })
}

/// Starts hosting: the server gets its invite code once peers can reach it.
pub fn host(commands: &mut Commands) {
    let server = kyper_net::server::start_server(commands, ServerTransport::Iroh);
    commands.insert_resource(Session::Host { server });
}

/// Joins the host with the invite code `code`.
pub fn join(commands: &mut Commands, code: &str) -> Result {
    let host = code.trim().parse()?;
    let transport = ClientTransport::Iroh {
        host,
        network: IrohNetwork::Internet,
    };
    let client = kyper_net::client::connect(commands, transport, None)?;
    commands.insert_resource(SimRole::Client);
    commands.insert_resource(Session::Join { client });
    Ok(())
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
                RosterSlot::Remote { peer, .. } => HostRosterSlot::Remote { peer },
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
        .any(|host_match| *host_match == HostMatch::Idle)
    {
        next_state.set(GameState::Lobby);
    }
}
