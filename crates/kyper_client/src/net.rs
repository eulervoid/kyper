//! Playing with others over the network (PLAN §2.3): join a `kyper_server` by its invite
//! code. The base station's Host starts one next to the game and joins it (`child_server`).
//!
//! The game always runs the sim on lightyear's server setup: a local match is a server
//! nobody can join. Local players write `ShipInput` into their ships directly, like the AI.
//! Joining switches the sim to `SimRole::Client`: the server's match plays out on the
//! predicted world, and the own ship takes its input through lightyear.
//!
//! The server publishes its roster, `MatchSettings` and match on the session entity; a game
//! that joined shows them at the base station, follows the server into the match, to the
//! results and back to the base station.

use std::time::Duration;

use avian2d::prelude::RigidBody;
use bevy::prelude::*;
use kyper_net::client::ServerLinkEnd;
use kyper_net::iroh::{IrohNetwork, IrohTransportPlugin, RefusedForProtocolVersion};
use kyper_net::protocol::{Readiness, ServerMatch, ServerRoster, ServerRosterSlot};
use kyper_net::shared::{ServerUnlinkReason, TurnedAway};
use kyper_net::{ClientTransport, NetClientPlugin, NetServerPlugin, NetSharedPlugin};
use kyper_sim::prelude::*;
use lightyear::prelude::client::Client;
use lightyear::prelude::*;

use crate::child_server::ChildServer;
use crate::{GameState, LocalShip, identity};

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
            follow_server_to_base_station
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

/// Why the last session didn't start or ended without this game leaving it, shown at
/// the base station until the next try.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum SessionNotice {
    #[default]
    None,
    NotAnInviteCode,
    ServerUnreachable,
    /// The server is another build than this game, with another protocol.
    ServerOfAnotherVersion,
    TurnedAway(TurnedAway),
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
        secret_key: identity::secret_key(),
    };
    let client = kyper_net::client::connect(commands, transport, latency_from_env())?;
    commands.insert_resource(SimRole::Client);
    commands.insert_resource(Session::Join { client });
    Ok(())
}

/// `KYPER_LATENCY=<ms>` delays what the server sends by that much, to try the netcode as over
/// a slower connection.
fn latency_from_env() -> Option<LinkConditionerConfig> {
    let latency = std::env::var("KYPER_LATENCY").ok()?.parse().ok()?;
    Some(LinkConditionerConfig {
        incoming_latency: Duration::from_millis(latency),
        ..default()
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

/// The link to the server ended without this game leaving: back to the base station, local again,
/// with a notice why. Ends a match or its results on the spot. A server this game started
/// is stopped too.
fn end_lost_session(
    mut session: ResMut<Session>,
    clients: Query<(
        &Unlinked,
        Has<ServerReached>,
        Has<RefusedForProtocolVersion>,
    )>,
    mut notice: ResMut<SessionNotice>,
    mut next_state: ResMut<NextState<GameState>>,
    mut next_match: ResMut<NextState<MatchState>>,
    mut commands: Commands,
) {
    let Session::Join { client } = *session else {
        return;
    };
    // Not lightyear's `Disconnected`: it only learns why once the client had connected, and a
    // server can turn a player away before that.
    let Ok((unlinked, reached, refused_for_version)) = clients.get(client) else {
        return;
    };
    let Some(end) = ServerLinkEnd::of(&unlinked.reason) else {
        return;
    };
    info!("left the server: {}", unlinked.reason);
    *notice = match (reached, end) {
        (_, ServerLinkEnd::Closed(ServerUnlinkReason::TurnedAway(why))) => {
            SessionNotice::TurnedAway(why)
        }
        (_, ServerLinkEnd::Closed(ServerUnlinkReason::ServerStopped)) => {
            SessionNotice::ServerStopped
        }
        (_, ServerLinkEnd::Lost) if refused_for_version => SessionNotice::ServerOfAnotherVersion,
        (false, ServerLinkEnd::Lost) => SessionNotice::ServerUnreachable,
        (true, ServerLinkEnd::Lost) => SessionNotice::ServerLost,
    };
    *session = Session::Local;
    commands.remove_resource::<ChildServer>();
    commands.insert_resource(SimRole::Server);
    commands.remove_resource::<MatchResults>();
    next_match.set(MatchState::Idle);
    // Already there, the base station only turns local.
    next_state.set_if_different(GameState::BaseStation);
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

/// The server left the results: its players are back at the base station.
fn follow_server_to_base_station(
    server_matches: Query<&ServerMatch>,
    mut next_state: ResMut<NextState<GameState>>,
) {
    if server_matches.iter().any(|server_match| {
        matches!(
            server_match,
            ServerMatch::Idle | ServerMatch::Countdown { .. }
        )
    }) {
        next_state.set(GameState::BaseStation);
    }
}

/// This game's player's seat in the server's roster, once joined and seated: its index
/// (which names their ship) and their readiness.
pub(crate) fn own_seat(
    session: Session,
    server_rosters: &Query<&ServerRoster>,
    local_ids: &Query<&LocalId>,
) -> Option<(usize, Readiness)> {
    let Session::Join { client } = session else {
        return None;
    };
    let own_peer = local_ids.get(client).ok()?.0;
    server_rosters
        .iter()
        .flat_map(|server_roster| server_roster.0.iter().enumerate())
        .find_map(|(index, slot)| match *slot {
            ServerRosterSlot::Remote { peer, readiness } if peer == own_peer => {
                Some((index, readiness))
            }
            ServerRosterSlot::Remote { .. } | ServerRosterSlot::Ai => None,
        })
}

/// Where the server's match is, for a player who joined it and has `own_seat`.
pub(crate) fn server_match_status(
    server_match: &ServerMatch,
    server_rosters: &Query<&ServerRoster>,
    own_seat: Option<(usize, Readiness)>,
) -> String {
    match server_match {
        ServerMatch::Idle => {
            let own_index = own_seat.map(|(index, _)| index);
            let waiting_for = server_rosters
                .iter()
                .flat_map(|server_roster| server_roster.0.iter().enumerate())
                .filter_map(|(index, slot)| match slot {
                    ServerRosterSlot::Remote {
                        readiness: Readiness::NotReady,
                        ..
                    } if Some(index) == own_index => Some("YOU".to_string()),
                    ServerRosterSlot::Remote {
                        readiness: Readiness::NotReady,
                        ..
                    } => Some(player_name(index)),
                    ServerRosterSlot::Remote {
                        readiness: Readiness::Ready,
                        ..
                    }
                    | ServerRosterSlot::Ai => None,
                })
                .collect::<Vec<_>>()
                .join(", ");
            format!("WAITING FOR {waiting_for} TO BE READY")
        }
        ServerMatch::Countdown { seconds_left } => {
            format!("EVERYONE IS READY: THE MATCH STARTS IN {seconds_left}")
        }
        ServerMatch::Running(_) => "A MATCH IS ON: YOU PLAY IN THE NEXT ONE".to_string(),
        ServerMatch::Over(_) => "THE MATCH IS OVER".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use bevy::state::app::StatesPlugin;

    use super::*;

    /// `kyper_net::iroh` tests that a host's refusal leaves the client like this.
    #[test]
    fn a_client_refused_for_its_version_gets_the_notice() {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin))
            .init_state::<GameState>()
            .init_state::<MatchState>()
            .init_resource::<SessionNotice>()
            .insert_resource(SimRole::Client)
            .add_systems(Update, end_lost_session);
        let client = app
            .world_mut()
            .spawn((
                Unlinked {
                    reason: UnlinkReason::TransportError("failed to connect".into()),
                },
                RefusedForProtocolVersion,
            ))
            .id();
        app.insert_resource(Session::Join { client });

        app.update();

        let world = app.world();
        assert_eq!(
            *world.resource::<SessionNotice>(),
            SessionNotice::ServerOfAnotherVersion
        );
        assert_eq!(*world.resource::<Session>(), Session::Local);
    }
}
