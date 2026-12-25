//! The server's lobby: players who join take seats, ready up, and once every one of them is
//! ready a countdown starts the match. Its results stay up for a while, then everyone is back
//! in the lobby, not ready.
//!
//! The lobby lives in resources, like the match loop: the lobby proper while there is neither
//! a [`RunningMatch`] nor [`MatchResults`]; counting down while [`MatchCountdown`] is there;
//! the results while [`ResultsTimeout`] is.

use std::time::Duration;

use bevy::prelude::*;
use kyper_net::protocol::{Readiness, ServerRoster, ServerRosterSlot, SetReadiness};
use kyper_net::server::{MatchCountdown, player_ship, turn_away};
use kyper_net::shared::TurnedAway;
use kyper_sim::prelude::*;
use lightyear::prelude::server::ClientOf;
use lightyear::prelude::*;

use crate::accounts::Account;

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<LobbyTimes>()
        .add_observer(seat_player)
        .add_observer(unseat_player)
        .add_systems(
            Update,
            (receive_readiness, count_down, close_results, publish_roster).chain(),
        )
        .add_systems(OnExit(MatchState::Running), open_results);
}

/// How long the lobby waits.
#[derive(Resource, Debug, Clone, Copy)]
pub struct LobbyTimes {
    /// From every player being ready to the match.
    pub countdown: Duration,
    /// From the end of a match back to the lobby.
    pub results: Duration,
}

impl Default for LobbyTimes {
    fn default() -> Self {
        Self {
            countdown: Duration::from_secs(5),
            results: Duration::from_secs(20),
        }
    }
}

/// The results are up until this runs out; then the server is back in the lobby.
#[derive(Resource, Debug, Clone)]
pub struct ResultsTimeout(pub Timer);

/// A player who joined, in a seat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Seat {
    /// Their link on the server.
    pub client: Entity,
    pub peer: PeerId,
    pub readiness: Readiness,
}

/// The seats of the server's matches: one per ship. Players take them in the order they
/// join; AI ships fill the free ones, up to `max_ai`.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct Seats {
    count: usize,
    max_ai: usize,
    players: Vec<Seat>,
}

impl Seats {
    /// `count` seats (at most [`MAX_SHIPS`], at least one), AI in up to `max_ai` free ones.
    pub fn new(count: usize, max_ai: usize) -> Self {
        Self {
            count: count.clamp(1, MAX_SHIPS),
            max_ai,
            players: Vec::new(),
        }
    }

    pub fn players(&self) -> &[Seat] {
        &self.players
    }

    /// The AI ships of the next match.
    pub fn ai_count(&self) -> usize {
        (self.count - self.players.len()).min(self.max_ai)
    }

    /// Seats the player linked through `client`. Returns whether there was a free seat.
    pub fn seat(&mut self, client: Entity, peer: PeerId) -> bool {
        if self.players.len() >= self.count {
            return false;
        }
        self.players.push(Seat {
            client,
            peer,
            readiness: Readiness::NotReady,
        });
        true
    }

    /// Frees the seat of the player linked through `client`. Returns whether they had one.
    pub fn unseat(&mut self, client: Entity) -> bool {
        let seated = self.players.len();
        self.players.retain(|seat| seat.client != client);
        self.players.len() != seated
    }

    pub fn set_readiness(&mut self, client: Entity, readiness: Readiness) {
        if let Some(seat) = self.players.iter_mut().find(|seat| seat.client == client) {
            seat.readiness = readiness;
        }
    }

    /// Every seated player is ready, and there is at least one.
    pub fn all_ready(&self) -> bool {
        !self.players.is_empty()
            && self
                .players
                .iter()
                .all(|seat| seat.readiness == Readiness::Ready)
    }

    fn reset_readiness(&mut self) {
        for seat in &mut self.players {
            seat.readiness = Readiness::NotReady;
        }
    }

    /// The roster the players see: theirs first, then AI.
    pub fn roster(&self) -> ServerRoster {
        let players = self.players.iter().map(|seat| ServerRosterSlot::Remote {
            peer: seat.peer,
            readiness: seat.readiness,
        });
        let ai = std::iter::repeat_n(ServerRosterSlot::Ai, self.ai_count());
        ServerRoster(players.chain(ai).collect())
    }
}

/// A player joined (their link has their [`Account`]): they take a free seat, or are turned
/// away if there is none.
fn seat_player(
    trigger: On<Add<Account>>,
    clients: Query<&RemoteId, With<ClientOf>>,
    mut seats: ResMut<Seats>,
    mut commands: Commands,
) {
    let Ok(remote) = clients.get(trigger.entity) else {
        return;
    };
    if seats.seat(trigger.entity, remote.0) {
        info!("{:?} took a seat", remote.0);
    } else {
        info!("no seat left for {:?}", remote.0);
        turn_away(&mut commands, trigger.entity, TurnedAway::ServerFull);
    }
}

/// A player left: their seat is free, and a countdown starts over, even if
/// everyone left is ready. A ship of theirs in a running match becomes a derelict
/// (`NetServerPlugin`).
fn unseat_player(trigger: On<Remove<Connected>>, mut seats: ResMut<Seats>, mut commands: Commands) {
    // Read-only first, so the seats only report a change when there is one.
    if seats
        .players()
        .iter()
        .any(|seat| seat.client == trigger.entity)
    {
        seats.unseat(trigger.entity);
        commands.remove_resource::<MatchCountdown>();
    }
}

/// Whether the server is in the lobby: no match running, no results up.
fn in_lobby(running: Option<&RunningMatch>, results: Option<&ResultsTimeout>) -> bool {
    running.is_none() && results.is_none()
}

/// Players mark themselves ready or not, in the lobby only.
fn receive_readiness(
    mut clients: Query<(Entity, &mut MessageReceiver<SetReadiness>), With<ClientOf>>,
    running: Option<Res<RunningMatch>>,
    results: Option<Res<ResultsTimeout>>,
    mut seats: ResMut<Seats>,
) {
    let in_lobby = in_lobby(running.as_deref(), results.as_deref());
    for (client, mut receiver) in &mut clients {
        for SetReadiness(readiness) in receiver.receive() {
            if in_lobby {
                seats.set_readiness(client, readiness);
            }
        }
    }
}

/// Once every player is ready, counts down and starts the match. Anyone un-readying or
/// leaving stops the countdown.
fn count_down(
    time: Res<Time>,
    times: Res<LobbyTimes>,
    running: Option<Res<RunningMatch>>,
    results: Option<Res<ResultsTimeout>>,
    countdown: Option<ResMut<MatchCountdown>>,
    seats: Res<Seats>,
    ship_config: Res<ShipConfig>,
    mut settings: ResMut<MatchSettings>,
    mut next_match: ResMut<NextState<MatchState>>,
    mut commands: Commands,
) {
    if !in_lobby(running.as_deref(), results.as_deref()) {
        return;
    }
    let Some(mut countdown) = countdown else {
        if seats.all_ready() {
            info!("everyone is ready");
            commands.insert_resource(MatchCountdown(Timer::new(times.countdown, TimerMode::Once)));
        }
        return;
    };
    if !seats.all_ready() {
        info!("the countdown stopped");
        commands.remove_resource::<MatchCountdown>();
        return;
    }
    if !countdown.0.tick(time.delta()).is_finished() {
        return;
    }
    commands.remove_resource::<MatchCountdown>();
    start_match(&mut commands, &seats, &ship_config, &mut settings);
    next_match.set(MatchState::Running);
}

/// Spawns a ship for every seated player (their loadouts come from their profiles,
/// `profiles`); the sim spawns the AI.
fn start_match(
    commands: &mut Commands,
    seats: &Seats,
    ship_config: &ShipConfig,
    settings: &mut MatchSettings,
) {
    info!("the match starts");
    settings.ai_count = seats.ai_count();
    for (index, (seat, spawn)) in seats.players().iter().zip(PLAYER_SPAWNS).enumerate() {
        let ship = spawn_ship(commands, ship_config, spawn);
        commands.entity(ship).insert((
            Name::new(player_name(index)),
            player_ship(seat.client, seat.peer),
        ));
    }
}

/// The match ended: its results stay up for a while.
fn open_results(times: Res<LobbyTimes>, mut commands: Commands) {
    commands.insert_resource(ResultsTimeout(Timer::new(times.results, TimerMode::Once)));
}

/// The results are up long enough: back to the lobby, everyone not ready.
fn close_results(
    time: Res<Time>,
    timeout: Option<ResMut<ResultsTimeout>>,
    mut seats: ResMut<Seats>,
    mut commands: Commands,
) {
    let Some(mut timeout) = timeout else {
        return;
    };
    if !timeout.0.tick(time.delta()).is_finished() {
        return;
    }
    info!("back to the lobby");
    commands.remove_resource::<ResultsTimeout>();
    commands.remove_resource::<MatchResults>();
    seats.reset_readiness();
}

/// Mirrors the seats on the session entity, for the players.
/// Every frame, so a new session starts out right; only changes replicate.
fn publish_roster(seats: Res<Seats>, mut sessions: Query<&mut ServerRoster>) {
    let roster = seats.roster();
    for mut session in &mut sessions {
        session.set_if_neq(roster.clone());
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use bevy::state::app::StatesPlugin;
    use bevy::time::TimeUpdateStrategy;
    use kyper_net::iroh::{RemoteEndpointId, SecretKey};
    use kyper_net::protocol::{PlayerId, ServerMatch, ServerSettings};
    use lightyear::prelude::{NetworkTarget, Replicate, ReplicateLike};

    use super::*;
    use crate::ServerPlugin;
    use crate::profiles::tests::temp_dir;

    const FRAME: Duration = Duration::from_millis(50);

    /// A server without a transport, with short waits and a short match.
    fn app(profile_dir: PathBuf) -> App {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin, StatesPlugin))
            .add_plugins(ServerPlugin {
                seats: Seats::new(3, 1),
                profile_dir,
            })
            .insert_resource(TimeUpdateStrategy::ManualDuration(FRAME))
            .insert_resource(LobbyTimes {
                countdown: Duration::from_millis(500),
                results: Duration::from_millis(500),
            })
            .insert_resource(MatchSettings {
                duration: Duration::from_secs(1),
                seed: Some(1),
                ..default()
            });
        app.finish();
        app.cleanup();
        app.world_mut().spawn((
            ServerMatch::default(),
            ServerSettings::default(),
            ServerRoster::default(),
        ));
        app.update();
        app
    }

    /// A player who connected with the key `[peer; 32]`, as their link on the server.
    fn join(app: &mut App, peer: u8) -> Entity {
        let world = app.world_mut();
        let endpoint = SecretKey::from_bytes(&[peer; 32]).public();
        let client = world
            .spawn((
                ClientOf,
                RemoteId(PeerId::Entity(peer.into())),
                RemoteEndpointId(endpoint),
            ))
            .id();
        world.entity_mut(client).insert(Connected);
        client
    }

    fn leave(app: &mut App, client: Entity) {
        app.world_mut().entity_mut(client).remove::<Connected>();
    }

    fn set_ready(app: &mut App, client: Entity, readiness: Readiness) {
        app.world_mut()
            .resource_mut::<Seats>()
            .set_readiness(client, readiness);
    }

    fn server_match(app: &mut App) -> ServerMatch {
        let world = app.world_mut();
        world.query::<&ServerMatch>().single(world).unwrap().clone()
    }

    fn update_for(app: &mut App, duration: Duration) {
        for _ in 0..duration.div_duration_f32(FRAME).ceil() as u32 {
            app.update();
        }
    }

    fn update_until(app: &mut App, what: &str, mut done: impl FnMut(&mut App) -> bool) {
        for _ in 0..400 {
            if done(app) {
                return;
            }
            app.update();
        }
        panic!("timed out waiting for {what}");
    }

    fn player_ships(app: &mut App) -> usize {
        let world = app.world_mut();
        world
            .query_filtered::<(), (With<Ship>, With<PlayerId>)>()
            .iter(world)
            .count()
    }

    /// The client runs the server's plugins too (a local match), and hangs its visuals on
    /// the replicated bodies.
    #[test]
    fn children_of_replicated_bodies_are_not_replicated() {
        let mut app = app(temp_dir("lobby_children"));
        let body = app
            .world_mut()
            .spawn(Replicate::to_clients(NetworkTarget::All))
            .id();
        let child = app.world_mut().spawn(ChildOf(body)).id();
        app.update();
        app.update();
        let child = app.world().entity(child);
        assert!(!child.contains::<ReplicateLike>());
        assert!(!child.contains::<Replicate>());
    }

    #[test]
    fn seats_fill_in_turn_and_ai_takes_up_to_its_share() {
        let mut seats = Seats::new(3, 1);
        assert_eq!(seats.ai_count(), 1);
        let clients: Vec<Entity> = (1..=4).map(|n| Entity::from_raw_u32(n).unwrap()).collect();
        assert!(seats.seat(clients[0], PeerId::Entity(1)));
        assert!(seats.seat(clients[1], PeerId::Entity(2)));
        assert_eq!(seats.ai_count(), 1);
        assert!(seats.seat(clients[2], PeerId::Entity(3)));
        assert_eq!(seats.ai_count(), 0);
        assert!(
            !seats.seat(clients[3], PeerId::Entity(4)),
            "the server is full"
        );
        assert!(seats.unseat(clients[0]));
        assert!(!seats.unseat(clients[0]));
        assert_eq!(seats.roster().0.len(), 3);
    }

    #[test]
    fn a_ready_lobby_counts_down_plays_and_comes_back_not_ready() {
        let dir = temp_dir("lobby_countdown");
        let mut app = app(dir.clone());
        let first = join(&mut app, 1);
        let second = join(&mut app, 2);
        app.update();
        assert_eq!(server_match(&mut app), ServerMatch::Idle);
        assert_eq!(
            app.world_mut()
                .query::<&ServerRoster>()
                .single(app.world())
                .unwrap()
                .0,
            [
                ServerRosterSlot::Remote {
                    peer: PeerId::Entity(1),
                    readiness: Readiness::NotReady
                },
                ServerRosterSlot::Remote {
                    peer: PeerId::Entity(2),
                    readiness: Readiness::NotReady
                },
                ServerRosterSlot::Ai,
            ]
        );

        set_ready(&mut app, first, Readiness::Ready);
        update_for(&mut app, Duration::from_secs(1));
        assert_eq!(server_match(&mut app), ServerMatch::Idle, "one isn't ready");

        set_ready(&mut app, second, Readiness::Ready);
        app.update();
        app.update();
        assert!(matches!(
            server_match(&mut app),
            ServerMatch::Countdown { seconds_left: 1 }
        ));

        update_until(&mut app, "the match", |app| {
            matches!(server_match(app), ServerMatch::Running(_))
        });
        assert_eq!(player_ships(&mut app), 2);
        assert_eq!(app.world().resource::<MatchSettings>().ai_count, 1);

        update_until(&mut app, "the results", |app| {
            matches!(server_match(app), ServerMatch::Over(_))
        });
        update_until(&mut app, "the lobby", |app| {
            server_match(app) == ServerMatch::Idle
        });
        assert!(
            app.world()
                .resource::<Seats>()
                .players()
                .iter()
                .all(|seat| seat.readiness == Readiness::NotReady)
        );
        update_for(&mut app, Duration::from_secs(1));
        assert_eq!(
            server_match(&mut app),
            ServerMatch::Idle,
            "nobody is ready again"
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn un_readying_or_leaving_stops_the_countdown() {
        let mut app = app(temp_dir("lobby_unready"));
        let first = join(&mut app, 1);
        let second = join(&mut app, 2);
        set_ready(&mut app, first, Readiness::Ready);
        set_ready(&mut app, second, Readiness::Ready);
        app.update();
        app.update();
        assert!(matches!(
            server_match(&mut app),
            ServerMatch::Countdown { .. }
        ));

        set_ready(&mut app, second, Readiness::NotReady);
        app.update();
        app.update();
        assert_eq!(server_match(&mut app), ServerMatch::Idle);

        // Leaving stops it too; the one left is ready, so it starts over.
        set_ready(&mut app, second, Readiness::Ready);
        update_for(&mut app, Duration::from_millis(300));
        leave(&mut app, second);
        app.update();
        app.update();
        let countdown = app.world().resource::<MatchCountdown>();
        assert!(countdown.0.elapsed() < Duration::from_millis(100));
        assert_eq!(app.world().resource::<Seats>().players()[0].client, first);
    }

    #[test]
    fn a_full_server_turns_players_away() {
        let mut app = app(temp_dir("lobby_full"));
        for peer in 1..=3 {
            join(&mut app, peer);
        }
        let fourth = join(&mut app, 4);
        app.update();
        assert_eq!(app.world().resource::<Seats>().players().len(), 3);
        assert!(
            app.world()
                .resource::<Seats>()
                .players()
                .iter()
                .all(|seat| seat.client != fourth)
        );
    }

    #[test]
    fn an_account_already_playing_is_turned_away() {
        let mut app = app(temp_dir("lobby_twice"));
        let first = join(&mut app, 1);
        let again = join(&mut app, 1);
        app.update();
        let seats = app.world().resource::<Seats>().players();
        assert_eq!(seats.len(), 1);
        assert_eq!(seats[0].client, first);
        assert!(app.world().get::<Account>(again).is_none());

        // Once the first link is gone, the account can play again.
        leave(&mut app, first);
        let back = join(&mut app, 1);
        app.update();
        assert_eq!(app.world().resource::<Seats>().players()[0].client, back);
    }
}
