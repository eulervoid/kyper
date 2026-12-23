//! Milestone 5 netcode spike: scripted inputs, state logging, and a report that compares
//! client predictions against the server at the same tick.

use std::collections::{BTreeMap, HashMap};
use std::io::{BufRead, BufReader};
use std::net::{Ipv4Addr, UdpSocket};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use aeronet_io::Session;
use aeronet_io::packet::PacketRtt;
use aeronet_iroh::iroh::TransportAddr;
use aeronet_iroh::session::{IrohSession, SelectedPath};
use avian2d::prelude::*;
use bevy::prelude::*;
use kyper_net::client::connect;
use kyper_net::contacts::KnownContacts;
use kyper_net::interest::{Interest, InterestStats};
use kyper_net::iroh::{self, Invite, IrohNetwork, IrohTransportPlugin};
use kyper_net::protocol::PlayerId;
use kyper_net::server::{player_ship, start_server};
use kyper_net::shared::PROTOCOL_ID;
use kyper_net::{
    ClientTransport, NetClientPlugin, NetServerPlugin, NetSharedPlugin, ServerTransport,
};
use kyper_sim::geometry::polygon_area;
use kyper_sim::prelude::*;
use lightyear::prelude::client::input::InputSystems;
use lightyear::prelude::input::native::{ActionState, InputMarker, NativeBuffer};
use lightyear::prelude::server::ClientOf;
use lightyear::prelude::server::input::InputSystems as ServerInputSystems;
use lightyear::prelude::*;

/// The transports `report` can run over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportKind {
    Udp,
    Iroh(IrohNetwork),
}

/// A port no other socket is bound to right now.
fn free_port() -> u16 {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).expect("bind a free UDP port");
    socket.local_addr().expect("local address").port()
}

/// Exits with a clear message if `port` is taken, e.g. by a spike run of another agent.
pub fn ensure_port_free(port: u16) {
    if let Err(error) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)) {
        eprintln!("UDP port {port} is in use ({error}); is another kyper_net server running?");
        std::process::exit(1);
    }
}

/// The spike's server: the library's, plus state logging.
pub fn server_app(app: &mut App, transport: ServerTransport) {
    let iroh = matches!(transport, ServerTransport::Iroh { .. });
    app.add_plugins((
        NetServerPlugin,
        NetSharedPlugin {
            role: SimRole::Server,
        },
    ))
    .add_plugins(SpikeMatchPlugin)
    .add_systems(Startup, move |mut commands: Commands| {
        start_server(&mut commands, transport.clone());
    })
    .add_systems(
        FixedPostUpdate,
        (log_state::<true>, log_server_contacts).after(PhysicsSystems::Last),
    )
    .add_systems(
        FixedPreUpdate,
        log_input_margin.after(ServerInputSystems::UpdateActionState),
    )
    .add_systems(
        PostUpdate,
        count_sent_bytes
            .after(lightyear::transport::plugin::TransportSystems::Send)
            .after(lightyear::connection::ConnectionSystems::Send)
            .before(LinkSystems::Send),
    )
    .init_resource::<SentBytes>()
    .init_resource::<InterestTally>()
    .add_systems(Update, tally_interest)
    .add_systems(Last, report_interest_on_exit)
    .add_systems(Last, report_sent_bytes_on_exit)
    .add_plugins(crate::traffic::plugin)
    .add_observer(give_ship)
    .add_observer(log_death)
    .add_observer(log_explosion)
    .add_observer(log_server_shot)
    .add_observer(log_server_shot_end)
    .add_observer(log_respawn)
    .add_systems(Update, log_hitch::<true>)
    .add_observer(print_invite);
    if iroh {
        app.add_plugins((
            IrohTransportPlugin {
                network: IrohNetwork::Internet,
            },
            IrohDiagnosticsPlugin,
        ));
    }
}

/// A client finished connecting: give it a ship in the next slot of a row. Netcode clients
/// pick their ID (1, 2, ...); iroh peer IDs are random, so those take the slots in the order
/// they connect. The slots take turns at the stock fittings, so clients build all three
/// from the replicated fitting.
fn give_ship(
    trigger: On<Add<Connected>>,
    clients: Query<&RemoteId, With<ClientOf>>,
    ships: Query<(), With<PlayerId>>,
    config: Res<ShipConfig>,
    mut commands: Commands,
) {
    let Ok(remote) = clients.get(trigger.entity) else {
        return;
    };
    let slot = match remote.0 {
        PeerId::Netcode(id) => id as f32,
        _ => (ships.iter().count() + 1) as f32,
    };
    let ship = spawn_ship(&mut commands, &config, Vec2::new(-8.0 + slot * 6.0, 0.0));
    let stock = StockFitting::ALL[slot as usize % StockFitting::ALL.len()];
    commands
        .entity(ship)
        .insert((player_ship(trigger.entity, remote.0), stock.fitting()));
}

/// A spike client and how it plays.
#[derive(Resource, Clone, Copy)]
pub struct SpikeClient {
    /// Tags the client's log lines (`C<id>`); over UDP also its netcode client ID.
    pub id: u64,
    pub script: Script,
}

/// The spike's client: the library's, plus scripted input, a simulated network and logging.
/// `latency_ms` is the one-way latency for packets from the server.
pub fn client_app(app: &mut App, client: SpikeClient, latency_ms: u64, transport: ClientTransport) {
    let link_conditioner = (latency_ms > 0).then(|| LinkConditionerConfig {
        incoming_latency: Duration::from_millis(latency_ms),
        incoming_jitter: Duration::from_millis(latency_ms / 5),
        good_loss: 0.02,
        ..default()
    });
    let iroh_network = match transport {
        ClientTransport::Iroh { network, .. } => Some(network),
        ClientTransport::Udp { .. } => None,
    };
    app.add_plugins((
        NetClientPlugin,
        NetSharedPlugin {
            role: SimRole::Client,
        },
    ))
    .add_plugins(SpikeMatchPlugin)
    .add_systems(Startup, move |mut commands: Commands| -> Result {
        connect(&mut commands, transport.clone(), link_conditioner.clone())?;
        Ok(())
    })
    .insert_resource(client)
    .add_observer(print_own_peer)
    .add_systems(Update, log_hitch::<false>)
    .add_systems(
        FixedPreUpdate,
        scripted_input.in_set(InputSystems::WriteClientInputs),
    )
    .init_resource::<ShotLog>()
    .add_systems(
        FixedUpdate,
        (
            (fire_ghost_shot.before(SimSet::Control), end_ghost_hit)
                .run_if(not(lightyear::prelude::is_in_rollback)),
            repeat_ghost_hits.before(end_ghost_hit),
        ),
    )
    .add_systems(
        FixedPostUpdate,
        (log_state::<false>, log_known_contacts, track_shots)
            .after(PhysicsSystems::Last)
            .run_if(not(lightyear::prelude::is_in_rollback)),
    )
    .add_systems(Last, print_shots_on_exit)
    .add_observer(count_shot_spawns);
    if let Some(network) = iroh_network {
        app.add_plugins((IrohTransportPlugin { network }, IrohDiagnosticsPlugin));
    }
}

/// The spike plays one endless match on a fixed world, the same on server and clients, with
/// `SPIKE_AI` AI ships (none by default), which only the server spawns.
struct SpikeMatchPlugin;

impl Plugin for SpikeMatchPlugin {
    fn build(&self, app: &mut App) {
        let ai_count = std::env::var("SPIKE_AI").map_or(0, |count| {
            count.parse().expect("SPIKE_AI is a number of AI ships")
        });
        app.insert_resource(MatchSettings {
            ai_count,
            duration: Duration::MAX,
            seed: Some(PROTOCOL_ID),
            ..default()
        })
        .add_systems(Startup, |mut next: ResMut<NextState<MatchState>>| {
            next.set(MatchState::Running)
        });
    }
}

/// `invite <code>` once the iroh host can be dialed; `report` passes it to its clients.
fn print_invite(trigger: On<Add<Invite>>, invites: Query<&Invite>) {
    if let Ok(invite) = invites.get(trigger.entity) {
        println!("invite {}", invite.0);
    }
}

/// `I<id> <peer>`: the peer ID our ship is logged under (see `log_state`).
fn print_own_peer(
    trigger: On<Add<Connected>>,
    clients: Query<&LocalId, With<Client>>,
    spike: Res<SpikeClient>,
) {
    if let Ok(local) = clients.get(trigger.entity) {
        println!("I{} {}", spike.id, local.0.to_bits());
    }
}

/// Every tick on the server: `N <tick> <player> <margin>`, how many ticks ahead of the
/// simulated tick the newest input received from the ship's client is. Below 0, the server
/// had no input for this tick and extrapolated the last one.
fn log_input_margin(
    timeline: Res<LocalTimeline>,
    ships: Query<(&PlayerId, &NativeBuffer<ShipInput>)>,
) {
    let tick = timeline.tick();
    for (player, buffer) in &ships {
        if let Some(last) = buffer.last_remote_tick {
            println!("N {} {} {}", tick.0, player.0.to_bits(), last - tick);
        }
    }
}

fn log_death(trigger: On<Add<ShipInactive>>, tick: Res<SimTick>, ships: Query<&PlayerId>) {
    if let Ok(player) = ships.get(trigger.entity) {
        println!("D {} {}", tick.0, player.0.to_bits());
    }
}

/// `E <tick> <x> <y> <radius>`: an explosion went off. Only the server has them, so a
/// client predicts no knockback until the next rollback.
fn log_explosion(
    trigger: On<Add<Explosion>>,
    tick: Res<SimTick>,
    explosions: Query<(&Explosion, &Position)>,
) {
    if let Ok((explosion, position)) = explosions.get(trigger.entity) {
        println!(
            "E {} {:.2} {:.2} {}",
            tick.0,
            position.x,
            position.y,
            explosion.burst.radius()
        );
    }
}

/// `F <shooter> <fired tick>`: the server fired a shot (`shooter` is the server's entity).
fn log_server_shot(trigger: On<Add<Projectile>>, shots: Query<&Projectile>) {
    if let Ok(shot) = shots.get(trigger.entity) {
        println!("F {} {}", shot.shooter.to_bits(), shot.fired_tick);
    }
}

/// `FX <shooter> <fired tick> <tick>`: a server shot hit something or expired.
fn log_server_shot_end(
    trigger: On<Remove<Projectile>>,
    shots: Query<&Projectile>,
    tick: Res<SimTick>,
) {
    if let Ok(shot) = shots.get(trigger.entity) {
        println!(
            "FX {} {} {}",
            shot.shooter.to_bits(),
            shot.fired_tick,
            tick.0
        );
    }
}

/// Every 64 ticks while the circling ship shoots, it fires one shot the server never
/// fires: its own cannon's cooldown is cut short, outside rollbacks only. Measures how
/// mispredicted shots disappear.
fn fire_ghost_shot(
    spike: Res<SpikeClient>,
    tick: Res<SimTick>,
    mut last_ghost: Local<u64>,
    mut ships: Query<(&mut kyper_sim::weapon::Weapons, &ShipInput), With<InputMarker<ShipInput>>>,
) {
    use kyper_sim::weapon::{Heat, Weapon};
    if spike.script != Script::Circle || tick.0 / 64 == *last_ghost / 64 {
        return;
    }
    for (mut weapons, input) in &mut ships {
        let Weapon::Cannon(cannon) = weapons.active() else {
            continue;
        };
        if input.fire
            && matches!(cannon.heat, Heat::Firing(_))
            && cannon.next_fire_tick > tick.0 + 2
        {
            let Weapon::Cannon(cannon) = weapons.active_mut() else {
                continue;
            };
            cannon.next_fire_tick = tick.0;
            *last_ghost = tick.0;
        }
    }
}

/// Every 64 ticks (32 after a ghost shot) while the circling ship shoots, it ends one of its
/// own shots that the server's copy has taken over, as if it hit something the server
/// didn't see (`repeat_ghost_hits` repeats it in every replay). Measures whether the shot
/// comes back once the server's state shows it flying on.
fn end_ghost_hit(
    spike: Res<SpikeClient>,
    tick: Res<SimTick>,
    mut last_hit: Local<u64>,
    shots: Query<(Entity, &Projectile), (With<Remote>, With<PreSpawned>)>,
    own_ships: Query<(), With<InputMarker<ShipInput>>>,
    entity_map: Res<bevy_replicon::shared::server_entity_map::ServerEntityMap>,
    mut log: ResMut<ShotLog>,
    mut commands: Commands,
) {
    if spike.script != Script::Circle || (tick.0 + 32) / 64 == (*last_hit + 32) / 64 {
        return;
    }
    let Some((entity, shot)) = shots
        .iter()
        .find(|(_, shot)| own_ships.contains(shot.shooter) && shot.fired_tick + 8 < tick.0)
    else {
        return;
    };
    let Some(shooter) = entity_map.to_server().get(&shot.shooter) else {
        return;
    };
    log.ghost_hits
        .insert((shooter.to_bits(), shot.fired_tick), tick.0);
    commands.trigger(ShotEnded { entity });
    *last_hit = tick.0;
}

/// A replay through the tick of a ghost hit ends the shot again, like a hit the client keeps
/// predicting from its own state.
fn repeat_ghost_hits(
    tick: Res<SimTick>,
    shots: Query<(Entity, &Projectile), (With<Remote>, With<PreSpawned>)>,
    entity_map: Res<bevy_replicon::shared::server_entity_map::ServerEntityMap>,
    log: Res<ShotLog>,
    mut commands: Commands,
) {
    for (entity, shot) in &shots {
        let Some(shooter) = entity_map.to_server().get(&shot.shooter) else {
            continue;
        };
        if log.ghost_hits.get(&(shooter.to_bits(), shot.fired_tick)) == Some(&tick.0) {
            commands.trigger(ShotEnded { entity });
        }
    }
}

/// What a client showed of one shot, sampled at the end of every tick outside rollbacks.
#[derive(Clone, Copy)]
struct ShotSeen {
    first: u64,
    last: u64,
    /// Times it was gone at the end of a tick and back at a later one.
    gaps: u32,
    /// Most entities with this shot's identity at the end of one tick.
    max_copies: usize,
    own: bool,
    /// The first entity shown came from the server, not the client's prediction.
    from_server: bool,
    /// A predicted copy was taken over by the server's.
    matched: bool,
    /// Shown as a predicted copy again after being taken over: a rollback re-spawned it,
    /// and the server's copy no longer reaches it.
    orphaned: bool,
}

/// Shots by (shooter on the server, fire tick), and how often each was spawned here (a
/// rollback re-spawns the shots fired after the tick it rewinds to).
#[derive(Resource, Default)]
struct ShotLog {
    seen: HashMap<(u64, u64), ShotSeen>,
    spawns: HashMap<(u64, u64), u32>,
    /// Shots ended by `end_ghost_hit`, and the tick it ended them on.
    ghost_hits: HashMap<(u64, u64), u64>,
}

fn count_shot_spawns(
    trigger: On<Add<Projectile>>,
    shots: Query<&Projectile, Without<Remote>>,
    entity_map: Option<Res<bevy_replicon::shared::server_entity_map::ServerEntityMap>>,
    mut log: ResMut<ShotLog>,
) {
    let (Ok(shot), Some(entity_map)) = (shots.get(trigger.entity), entity_map) else {
        return;
    };
    if let Some(shooter) = entity_map.to_server().get(&shot.shooter) {
        *log.spawns
            .entry((shooter.to_bits(), shot.fired_tick))
            .or_default() += 1;
    }
}

fn track_shots(
    tick: Res<SimTick>,
    mut log: ResMut<ShotLog>,
    // Ended shots are hidden, but can still be taken over by the server's copy.
    shots: Query<
        (
            &Projectile,
            Has<Remote>,
            Has<PreSpawned>,
            Has<PredictionDisable>,
        ),
        Allow<PredictionDisable>,
    >,
    own_ships: Query<(), With<InputMarker<ShipInput>>>,
    entity_map: Res<bevy_replicon::shared::server_entity_map::ServerEntityMap>,
) {
    let mut copies: HashMap<(u64, u64), usize> = HashMap::new();
    for (shot, remote, prespawned, hidden) in &shots {
        let Some(shooter) = entity_map.to_server().get(&shot.shooter) else {
            continue;
        };
        let key = (shooter.to_bits(), shot.fired_tick);
        if hidden {
            if let Some(seen) = log.seen.get_mut(&key) {
                seen.matched |= remote && prespawned;
            }
            continue;
        }
        *copies.entry(key).or_default() += 1;
        let seen = log.seen.entry(key).or_insert(ShotSeen {
            first: tick.0,
            last: tick.0,
            gaps: 0,
            max_copies: 0,
            own: own_ships.contains(shot.shooter),
            from_server: remote && !prespawned,
            matched: false,
            orphaned: false,
        });
        if seen.last + 1 < tick.0 {
            seen.gaps += 1;
        }
        seen.last = tick.0;
        seen.orphaned |= seen.matched && !remote;
        seen.matched |= remote && prespawned;
    }
    for (key, count) in copies {
        let seen = log.seen.get_mut(&key).expect("logged above");
        seen.max_copies = seen.max_copies.max(count);
    }
}

/// `X<id> <shooter> <fired> <first seen> <last seen> <gaps> <max copies> <own> <from server> <matched> <orphaned> <spawns>`
/// per shot when the app exits.
fn print_shots_on_exit(
    mut exit: MessageReader<AppExit>,
    log: Res<ShotLog>,
    spike: Res<SpikeClient>,
) {
    if exit.read().last().is_none() {
        return;
    }
    for (&(shooter, fired), seen) in &log.seen {
        println!(
            "X{} {shooter} {fired} {} {} {} {} {} {} {} {} {}",
            spike.id,
            seen.first,
            seen.last,
            seen.gaps,
            seen.max_copies,
            u8::from(seen.own),
            u8::from(seen.from_server),
            u8::from(seen.matched),
            u8::from(seen.orphaned),
            log.spawns.get(&(shooter, fired)).copied().unwrap_or(0),
        );
    }
    for (&(shooter, fired), tick) in &log.ghost_hits {
        println!("G{} {shooter} {fired} {tick}", spike.id);
    }
}

/// Frames longer than this are logged: a client that stalls sends its inputs late.
const HITCH_MS: f32 = 50.0;

/// `HS|H<id> <tick> <ms>` for every frame longer than `HITCH_MS`.
fn log_hitch<const SERVER: bool>(
    time: Res<Time<Real>>,
    timeline: Res<LocalTimeline>,
    spike: Option<Res<SpikeClient>>,
) {
    let ms = time.delta_secs() * 1000.0;
    if ms > HITCH_MS {
        let tag = if SERVER {
            "S".to_string()
        } else {
            spike.map(|s| s.id).unwrap_or(0).to_string()
        };
        println!("H{tag} {} {ms:.0}", timeline.tick().0);
    }
}

/// `Y <tick> <player>`: the server respawned a ship, at a spot clients can't predict.
fn log_respawn(trigger: On<Remove<ShipInactive>>, tick: Res<SimTick>, ships: Query<&PlayerId>) {
    if let Ok(player) = ships.get(trigger.entity) {
        println!("Y {} {}", tick.0, player.0.to_bits());
    }
}

/// Bytes the server has handed to each client's link, after netcode's encryption but
/// before the transport (UDP or iroh) adds its own headers. By peer, since links go away
/// when their clients disconnect.
#[derive(Resource, Default)]
struct SentBytes(BTreeMap<u64, u64>);

fn count_sent_bytes(
    mut links: Query<(&RemoteId, &mut Link), With<LinkOf>>,
    mut sent: ResMut<SentBytes>,
) {
    for (remote, mut link) in &mut links {
        // `LinkSender` can't be read in place (outside lightyear's tests): take the payloads
        // out and put them back in order.
        let payloads: Vec<_> = link.send.drain().collect();
        let bytes: u64 = payloads.iter().map(|payload| payload.len() as u64).sum();
        for payload in payloads {
            link.send.push(payload);
        }
        *sent.0.entry(remote.0.to_bits()).or_default() += bytes;
    }
}

/// Interest management per peer, kept past the link (which goes when its client leaves).
#[derive(Resource, Default)]
struct InterestTally(BTreeMap<u64, InterestStats>);

fn tally_interest(links: Query<(&RemoteId, &Interest)>, mut tally: ResMut<InterestTally>) {
    for (remote, interest) in &links {
        tally.0.insert(remote.0.to_bits(), interest.stats);
    }
}

/// `V <peer> <sent early> <popped in> <heard> <lit> <beaming> <hidden>` per client when the server exits.
fn report_interest_on_exit(mut exit: MessageReader<AppExit>, tally: Res<InterestTally>) {
    if exit.read().last().is_none() {
        return;
    }
    for (peer, stats) in &tally.0 {
        println!(
            "V {peer} {} {} {} {} {} {}",
            stats.sent_early, stats.popped_in, stats.heard, stats.lit, stats.beaming, stats.hidden
        );
    }
}

/// `Q <peer> <bytes>` per client when the server exits: what it sent that client.
fn report_sent_bytes_on_exit(mut exit: MessageReader<AppExit>, sent: Res<SentBytes>) {
    if exit.read().last().is_none() {
        return;
    }
    for (peer, bytes) in &sent.0 {
        println!("Q {peer} {bytes}");
    }
}

/// Logs which paths iroh sessions take and how much they send.
struct IrohDiagnosticsPlugin;

impl Plugin for IrohDiagnosticsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, report_path)
            .add_systems(Last, report_traffic_on_exit);
    }
}

/// The selected path of a session, as last reported.
#[derive(Component)]
struct ReportedPath(TransportAddr);

/// `P <peer> <direct|relay> <rtt ms> <datagram size>` whenever a session's path changes.
fn report_path(
    sessions: Query<(
        Entity,
        &IrohSession,
        &SelectedPath,
        &PacketRtt,
        &Session,
        Option<&ReportedPath>,
    )>,
    mut commands: Commands,
) {
    for (entity, session, path, rtt, io, reported) in &sessions {
        if reported.is_some_and(|reported| reported.0 == path.0) {
            continue;
        }
        let kind = match &path.0 {
            TransportAddr::Ip(_) => "direct",
            TransportAddr::Relay(_) => "relay",
            TransportAddr::Custom(_) => "custom",
            other => {
                warn!("unknown iroh path {other:?}");
                "unknown"
            }
        };
        println!(
            "P {} {kind} {:.1} {}",
            iroh::peer_id(session.peer_id()).to_bits(),
            rtt.0.as_secs_f64() * 1000.0,
            io.mtu()
        );
        commands.entity(entity).insert(ReportedPath(path.0.clone()));
    }
}

/// `B <peer> <bytes sent> <bytes received>` per session when the app exits.
fn report_traffic_on_exit(
    mut exit: MessageReader<AppExit>,
    sessions: Query<(&IrohSession, &Session)>,
) {
    if exit.read().last().is_none() {
        return;
    }
    for (session, io) in &sessions {
        let peer = iroh::peer_id(session.peer_id()).to_bits();
        println!("B {peer} {} {}", io.stats.bytes_sent, io.stats.bytes_recv);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Script {
    /// Grab the nearest small rock, reel it in, then tow it around.
    Tow,
    /// Fly circles, shooting at the nearest big rock for a while (chips it), then stop so
    /// the shapes settle before the end of a run. Stops early on to call a transport.
    Circle,
    /// Fly off into the dark, wait there with the engines off, and come back: out of the
    /// others' sight and hearing and into it again (interest management).
    Roam,
}

impl Script {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "tow" => Some(Self::Tow),
            "circle" => Some(Self::Circle),
            "roam" => Some(Self::Roam),
            _ => None,
        }
    }
}

/// Ticks to wait after the ship appears before the script starts (time sync settles).
const WARMUP: u64 = 128;
/// How long the circling ship shoots.
const SHOOT_TICKS: u64 = 640;
/// How many ticks rock shapes may reach a client late. At +60 ms latency they arrive up to
/// about 32 ticks late (two dozen report runs); this leaves room for more latency.
const MAX_SHAPE_LAG: u64 = 64;
/// How many ticks after a death or respawn the report skips that ship's samples: both are the
/// server's call, so a client flies the ship on, or shows it at its old place, until the news
/// reaches it (one-way latency plus how far its timeline runs ahead).
const DEATH_SKIP: u64 = 32;
/// Every how many ticks server and clients log where the ships are.
const SAMPLE_TICKS: u64 = 8;

#[derive(Default)]
struct ScriptState {
    start_tick: Option<u64>,
    target: Option<Vec2>,
}

type OwnShip<'w, 's> = Query<
    'w,
    's,
    (&'static mut ActionState<ShipInput>, &'static Position),
    With<InputMarker<ShipInput>>,
>;

fn scripted_input(
    spike: Res<SpikeClient>,
    timeline: Res<LocalTimeline>,
    mut state: Local<ScriptState>,
    mut ship: OwnShip,
    rocks: Query<(&Position, &AsteroidShape)>,
) {
    let Ok((mut action, ship_pos)) = ship.single_mut() else {
        return;
    };
    let now = timeline.tick().0 as u64;
    let start = *state.start_tick.get_or_insert(now);
    let t = now.wrapping_sub(start);

    let mut input = ShipInput::default();
    if t >= WARMUP {
        let t = t - WARMUP;
        match spike.script {
            Script::Circle => {
                let angle = t as f32 / 64.0 * 1.2;
                // Stop long enough for the beacon to charge (96 ticks), early enough for the
                // transport to warp in within a 20 s report.
                if (384..512).contains(&t) {
                    input.beacon = true;
                    input.brake = true;
                } else {
                    input.steering = Steering::Absolute {
                        thrust: Vec2::from_angle(angle) * 0.5,
                    };
                }
                let nearest_big = rocks
                    .iter()
                    .filter(|(_, shape)| shape.area() >= 20.0)
                    .map(|(p, _)| p.0 - ship_pos.0)
                    .min_by(|a, b| a.length().total_cmp(&b.length()));
                input.aim = nearest_big.unwrap_or(Vec2::from_angle(angle));
                input.fire = t < SHOOT_TICKS;
            }
            Script::Roam => {
                // Away from the others (they start at smaller x), below the exposing thrust.
                let out = Vec2::new(1.0, 0.3).normalize();
                match t {
                    0..192 => input.steering = Steering::Absolute { thrust: out * 0.7 },
                    192..320 | 832..960 => input.brake = true,
                    320..640 => {}
                    640..832 => input.steering = Steering::Absolute { thrust: -out * 0.7 },
                    _ => {}
                }
            }
            Script::Tow => {
                if state.target.is_none() {
                    // Nearest small rock.
                    state.target = rocks
                        .iter()
                        .filter(|(_, shape)| polygon_area(&shape.vertices) < 6.0)
                        .map(|(p, _)| p.0)
                        .min_by(|a, b| a.distance(ship_pos.0).total_cmp(&b.distance(ship_pos.0)));
                }
                let aim = state.target.map(|p| p - ship_pos.0).unwrap_or(Vec2::Y);
                match t {
                    0..256 => {
                        // Grab and reel in.
                        input.aim = aim;
                        input.beam = true;
                        input.reel = 1.0;
                    }
                    256..640 => {
                        // Tow it in a curve.
                        input.beam = true;
                        let angle = (t - 256) as f32 / 64.0 * 0.8;
                        let thrust = Vec2::from_angle(angle) * 0.7;
                        input.steering = Steering::Absolute { thrust };
                        input.aim = thrust;
                    }
                    _ => {}
                }
            }
        }
    }
    action.0 = input;
}

/// Every tick: `A<id> <tick> <rocks> <cuts>` (all cuts of all rocks: chips and splits),
/// and `X<id> <tick> <cuts> <area> <x> <y>` per rock whose shape arrived or changed.
/// Every 8 ticks: `S|C<id> <tick> <player> <x> <y> [<rock_x> <rock_y>]` (rock = beam target),
/// plus client rollback metrics, lightyear's RTT estimate (`L<id> <tick> <ms>`) and, every 64 ticks, `W<id> <tick> <derelicts> <sealed spots>`
/// and `T<id> <tick> <state>` per transport.
fn log_state<const SERVER: bool>(
    tick: Res<SimTick>,
    spike: Option<Res<SpikeClient>>,
    ships: Query<(&PlayerId, &Position, &TractorBeam)>,
    bodies: Query<&Position>,
    derelicts: Query<&Derelict>,
    rocks: Query<&AsteroidShape>,
    changed_rocks: Query<(&AsteroidShape, &Position), Changed<AsteroidShape>>,
    transports: Query<&kyper_sim::transport::Transport>,
    metrics: Option<Res<lightyear::prediction::diagnostics::PredictionMetrics>>,
    client_link: Query<&Link, With<Client>>,
) {
    let tag = if SERVER {
        "S".to_string()
    } else {
        format!("C{}", spike.map(|s| s.id).unwrap_or(0))
    };
    let cuts: usize = rocks.iter().map(|shape| shape.cuts.len()).sum();
    println!(
        "A{} {} {} {cuts}",
        tag.trim_start_matches('C'),
        tick.0,
        rocks.iter().count()
    );
    for (shape, pos) in &changed_rocks {
        println!(
            "X{} {} {} {:.6} {:.2} {:.2}",
            tag.trim_start_matches('C'),
            tick.0,
            shape.cuts.len(),
            shape.area(),
            pos.x,
            pos.y
        );
    }
    if !tick.0.is_multiple_of(SAMPLE_TICKS) {
        return;
    }
    for (player, pos, beam) in &ships {
        let mut line = format!(
            "{tag} {} {} {:.4} {:.4}",
            tick.0,
            player.0.to_bits(),
            pos.x,
            pos.y
        );
        if let TractorBeam::Attached { target, .. } = beam
            && let Ok(rock) = bodies.get(*target)
        {
            line += &format!(" {:.4} {:.4}", rock.x, rock.y);
        }
        println!("{line}");
    }
    if !SERVER
        && tick.0.is_multiple_of(64)
        && let Some(m) = metrics
    {
        println!(
            "R{} {} {} {}",
            tag.trim_start_matches('C'),
            tick.0,
            m.rollbacks,
            m.rollback_ticks
        );
    }
    if !SERVER
        && tick.0.is_multiple_of(64)
        && let Ok(link) = client_link.single()
    {
        println!(
            "L{} {} {:.1}",
            tag.trim_start_matches('C'),
            tick.0,
            link.stats.rtt.as_secs_f64() * 1000.0
        );
    }
    if tick.0.is_multiple_of(64) {
        let sealed = derelicts
            .iter()
            .flat_map(|derelict| &derelict.spots)
            .filter(|spot| spot.state == SpotState::Sealed)
            .count();
        println!(
            "W{} {} {} {sealed}",
            tag.trim_start_matches('C'),
            tick.0,
            derelicts.iter().count()
        );
        for transport in &transports {
            let state = match transport.state {
                TransportState::WarpingIn { .. } => "warping-in",
                TransportState::Aborted { .. } => "aborted",
                TransportState::Waiting { .. } => "waiting",
                TransportState::Docking { .. } => "docking",
                TransportState::Berthing { .. } => "berthing",
                TransportState::Loading { .. } => "loading",
                TransportState::Departing { .. } => "departing",
                TransportState::Hauling { .. } => "hauling",
                TransportState::LeavingEmpty { .. } => "leaving-empty",
            };
            println!("T{} {} {state}", tag.trim_start_matches('C'), tick.0);
        }
    }
}

/// Every 8 ticks: `U <tick> <player> <contacts>` per player ship, what it remembers on the
/// server.
fn log_server_contacts(tick: Res<SimTick>, ships: Query<(&PlayerId, &Sight)>) {
    if !tick.0.is_multiple_of(SAMPLE_TICKS) {
        return;
    }
    for (player, sight) in &ships {
        println!(
            "U {} {} {}",
            tick.0,
            player.0.to_bits(),
            sight.contacts.len()
        );
    }
}

/// Every 8 ticks: `U<id> <tick> <contacts> <from the server>`, the contacts the client shows
/// for its ship, and how many of them only the server's contacts gave it.
fn log_known_contacts(
    tick: Res<SimTick>,
    spike: Res<SpikeClient>,
    ship: Query<(Entity, &Sight), With<InputMarker<ShipInput>>>,
    known_contacts: KnownContacts,
) {
    if !tick.0.is_multiple_of(SAMPLE_TICKS) {
        return;
    }
    let Ok((ship, sight)) = ship.single() else {
        return;
    };
    let known = known_contacts.of(ship).len();
    println!(
        "U{} {} {known} {}",
        spike.id,
        tick.0,
        known.saturating_sub(sight.contacts.len())
    );
}

/// Run server + three clients as child processes and report prediction accuracy.
pub fn run_report(transport: TransportKind, secs: f64, latency_ms: u64) {
    let exe = std::env::current_exe().expect("current exe");
    let secs_arg = format!("{secs}");
    let server_secs_arg = (secs + 2.0).to_string();
    let latency_arg = format!("{latency_ms}");
    let spawn = |args: &[&str]| {
        Command::new(&exe)
            .args(args)
            .env(
                "RUST_LOG",
                std::env::var("SPIKE_LOG").unwrap_or_else(|_| "warn".to_string()),
            )
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn child")
    };
    // Collects a child's output; passes on its invite code as soon as it prints one.
    let collect = |child: std::process::Child, invite: Option<mpsc::Sender<String>>| {
        std::thread::spawn(move || {
            let mut lines = Vec::new();
            for line in BufReader::new(child.stdout.unwrap())
                .lines()
                .map_while(Result::ok)
            {
                if let (Some(invite), Some(code)) = (&invite, line.strip_prefix("invite ")) {
                    _ = invite.send(code.to_string());
                }
                lines.push(line);
            }
            lines
        })
    };
    let (server, c1, c2, c3) = match transport {
        TransportKind::Udp => {
            let port_arg = free_port().to_string();
            let server = collect(spawn(&["server", &server_secs_arg, &port_arg]), None);
            std::thread::sleep(std::time::Duration::from_millis(800));
            let client =
                |id, script| spawn(&["client", id, script, &secs_arg, &latency_arg, &port_arg]);
            (
                server,
                client("1", "tow"),
                client("2", "circle"),
                client("3", "roam"),
            )
        }
        TransportKind::Iroh(network) => {
            let (invite_tx, invite_rx) = mpsc::channel();
            let server = collect(
                spawn(&["server", "--iroh", &server_secs_arg]),
                Some(invite_tx),
            );
            let Ok(code) = invite_rx.recv_timeout(std::time::Duration::from_secs(15)) else {
                eprintln!(
                    "the iroh server printed no invite code within 15 s (no relay reachable?)"
                );
                std::process::exit(1);
            };
            // `--relay-only` relays client 1 only: n0's public relays pass about 1 Mbit/s per
            // connection, and two relayed clients share the host's one connection.
            let client = |id, script| {
                let mut args = vec![
                    "client",
                    id,
                    script,
                    "--iroh",
                    &code,
                    &secs_arg,
                    &latency_arg,
                ];
                if network == IrohNetwork::RelayOnly && id == "1" {
                    args.push("--relay-only");
                }
                spawn(&args)
            };
            (
                server,
                client("1", "tow"),
                client("2", "circle"),
                client("3", "roam"),
            )
        }
    };
    let handles = [
        ("server".to_string(), server),
        ("C1".to_string(), collect(c1, None)),
        ("C2".to_string(), collect(c2, None)),
        ("C3".to_string(), collect(c3, None)),
    ];
    let mut lines = Vec::new();
    // Path reports (`P <peer> <kind> <rtt> <datagram size>`) per process.
    let mut paths: Vec<(String, Vec<String>)> = Vec::new();
    for (name, handle) in handles {
        let output = handle.join().unwrap();
        if let Ok(dir) = std::env::var("SPIKE_DUMP") {
            let path = std::path::Path::new(&dir).join(format!("{name}.txt"));
            if let Err(error) = std::fs::write(&path, output.join("\n")) {
                eprintln!("could not write {}: {error}", path.display());
            }
        }
        paths.push((
            name,
            output
                .iter()
                .filter(|line| line.starts_with("P ") || line.starts_with("B "))
                .cloned()
                .collect(),
        ));
        lines.extend(output);
    }

    // (tick, player) -> (ship, rock)
    type Key = (u64, u64);
    let mut server_state: HashMap<Key, (Vec2, Option<Vec2>)> = HashMap::new();
    let mut client_state: HashMap<String, Vec<(Key, Vec2, Option<Vec2>)>> = HashMap::new();
    let mut rollbacks: HashMap<String, (u64, u64)> = HashMap::new();
    let mut deaths: Vec<(u64, u64)> = Vec::new();
    let mut explosions: Vec<(u64, Vec2, f32)> = Vec::new();
    // (tick, player) of each respawn on the server.
    let mut respawns: Vec<(u64, u64)> = Vec::new();
    // Player -> per server tick, how far ahead of it the newest input from its client was.
    let mut input_margins: HashMap<u64, Vec<(u64, i32)>> = HashMap::new();
    // Process tag ("S", "C1") -> frames that took longer than `HITCH_MS`, in ms.
    let mut hitches: HashMap<String, Vec<f32>> = HashMap::new();
    // Last derelict count and sealed spots seen per world ("WS" = server).
    let mut derelicts: HashMap<String, (u64, u64)> = HashMap::new();
    // Rocks and their cuts per world and tick ("AS" = server).
    let mut rocks: HashMap<String, HashMap<u64, (u64, u64)>> = HashMap::new();
    // Transport states seen per world ("TS" = server), in order, without repeats.
    let mut transport_states: HashMap<String, Vec<String>> = HashMap::new();

    // Server shots: (shooter, fire tick) -> the tick it ended, if it did.
    let mut server_shots: HashMap<(u64, u64), Option<u64>> = HashMap::new();
    // Client tag -> what it showed of each shot.
    let mut client_shots: HashMap<String, Vec<ShotRecord>> = HashMap::new();
    // Client tag -> the shots it ended by a ghost hit, and the tick it did.
    let mut ghost_hits: HashMap<String, Vec<((u64, u64), u64)>> = HashMap::new();
    // Peer -> bytes the server handed to its link.
    let mut sent_bytes: HashMap<u64, u64> = HashMap::new();
    // Peer -> interest management stats: "<sent early> <popped in> <heard> <lit> <beaming> <hidden>".
    let mut interest: HashMap<u64, String> = HashMap::new();
    // (peer, replicon channel) -> (messages, bytes).
    let mut message_traffic: HashMap<(u64, String), (u64, u64)> = HashMap::new();
    // (peer, entity kind, component) -> (times sent, bytes of component data).
    let mut component_traffic: HashMap<(u64, String, String), (u64, u64)> = HashMap::new();
    // Client tag ("C1") -> the peer ID its ship is logged under.
    let mut own_peer: HashMap<String, u64> = HashMap::new();
    // Client tag -> lightyear's RTT estimates (ms).
    let mut rtts: HashMap<String, Vec<f32>> = HashMap::new();
    // Player -> sampled ticks its ship remembered a contact on the server.
    let mut server_contacts: HashMap<u64, Vec<u64>> = HashMap::new();
    // Client tag -> per sampled tick, the contacts it showed and how many only through the server.
    let mut client_contacts: HashMap<String, BTreeMap<u64, (u64, u64)>> = HashMap::new();
    for line in &lines {
        let f: Vec<&str> = line.split_whitespace().collect();
        let num = |i: usize| f.get(i).and_then(|v| v.parse::<f32>().ok());
        if f.first().is_some_and(|t| t.starts_with('I')) && f.len() == 2 {
            if let Ok(peer) = f[1].parse() {
                own_peer.insert(format!("C{}", &f[0][1..]), peer);
            }
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('L')) && f.len() == 3 {
            if let Some(rtt) = num(2) {
                rtts.entry(format!("C{}", &f[0][1..]))
                    .or_default()
                    .push(rtt);
            }
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('R')) && f.len() == 4 {
            rollbacks.insert(
                f[0].to_string(),
                (f[2].parse().unwrap_or(0), f[3].parse().unwrap_or(0)),
            );
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('W')) && f.len() == 4 {
            derelicts.insert(
                f[0].to_string(),
                (f[2].parse().unwrap_or(0), f[3].parse().unwrap_or(0)),
            );
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('A')) && f.len() == 4 {
            let (Ok(tick), Ok(count), Ok(cuts)) = (f[1].parse(), f[2].parse(), f[3].parse()) else {
                continue;
            };
            rocks
                .entry(f[0].to_string())
                .or_default()
                .insert(tick, (count, cuts));
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('T')) && f.len() == 3 {
            let states = transport_states.entry(f[0].to_string()).or_default();
            if states.last().map(String::as_str) != Some(f[2]) {
                states.push(f[2].to_string());
            }
            continue;
        }
        if f.first() == Some(&"F") && f.len() == 3 {
            if let (Ok(shooter), Ok(fired)) = (f[1].parse(), f[2].parse()) {
                server_shots.entry((shooter, fired)).or_insert(None);
            }
            continue;
        }
        if f.first() == Some(&"FX") && f.len() == 4 {
            if let (Ok(shooter), Ok(fired), Ok(end)) = (f[1].parse(), f[2].parse(), f[3].parse()) {
                server_shots.insert((shooter, fired), Some(end));
            }
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('G')) && f.len() == 4 {
            if let (Ok(shooter), Ok(fired), Ok(tick)) = (f[1].parse(), f[2].parse(), f[3].parse()) {
                ghost_hits
                    .entry(format!("C{}", &f[0][1..]))
                    .or_default()
                    .push(((shooter, fired), tick));
            }
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('X')) && f.len() == 12 {
            let n: Vec<u64> = f[1..].iter().filter_map(|v| v.parse().ok()).collect();
            if let [
                shooter,
                fired,
                first,
                last,
                gaps,
                max_copies,
                own,
                from_server,
                matched,
                orphaned,
                spawns,
            ] = n[..]
            {
                client_shots
                    .entry(format!("C{}", &f[0][1..]))
                    .or_default()
                    .push(ShotRecord {
                        shooter,
                        fired,
                        first,
                        last,
                        gaps,
                        max_copies,
                        own: own == 1,
                        from_server: from_server == 1,
                        matched: matched == 1,
                        orphaned: orphaned == 1,
                        spawns,
                    });
            }
            continue;
        }
        if f.first() == Some(&"N") && f.len() == 4 {
            let (Ok(tick), Ok(player), Ok(margin)) = (f[1].parse(), f[2].parse(), f[3].parse())
            else {
                continue;
            };
            input_margins
                .entry(player)
                .or_default()
                .push((tick, margin));
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('H')) && f.len() == 3 {
            if let Some(ms) = num(2) {
                hitches.entry(f[0][1..].to_string()).or_default().push(ms);
            }
            continue;
        }
        if f.first() == Some(&"Y") && f.len() == 3 {
            let (Ok(tick), Ok(player)) = (f[1].parse(), f[2].parse()) else {
                continue;
            };
            respawns.push((tick, player));
            continue;
        }
        if f.first() == Some(&"Q") && f.len() == 3 {
            if let (Ok(peer), Ok(bytes)) = (f[1].parse::<u64>(), f[2].parse::<u64>()) {
                sent_bytes.insert(peer, bytes);
            }
            continue;
        }
        if f.first() == Some(&"U") && f.len() == 4 {
            if let (Ok(tick), Ok(player), Ok(count)) =
                (f[1].parse(), f[2].parse(), f[3].parse::<u64>())
                && count > 0
            {
                server_contacts.entry(player).or_default().push(tick);
            }
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('U')) && f.len() == 4 {
            if let (Ok(tick), Ok(count), Ok(from_server)) =
                (f[1].parse(), f[2].parse(), f[3].parse())
            {
                client_contacts
                    .entry(format!("C{}", &f[0][1..]))
                    .or_default()
                    .insert(tick, (count, from_server));
            }
            continue;
        }
        if f.first() == Some(&"V") && f.len() == 8 {
            interest.insert(f[1].parse::<u64>().unwrap_or(0), f[2..].join(" "));
            continue;
        }
        if f.first() == Some(&"M") && f.len() == 5 {
            if let (Ok(peer), Ok(count), Ok(bytes)) = (
                f[1].parse::<u64>(),
                f[3].parse::<u64>(),
                f[4].parse::<u64>(),
            ) {
                message_traffic.insert((peer, f[2].to_string()), (count, bytes));
            }
            continue;
        }
        if f.first() == Some(&"K") && f.len() == 6 {
            if let (Ok(peer), Ok(times), Ok(bytes)) = (
                f[1].parse::<u64>(),
                f[4].parse::<u64>(),
                f[5].parse::<u64>(),
            ) {
                component_traffic
                    .insert((peer, f[2].to_string(), f[3].to_string()), (times, bytes));
            }
            continue;
        }
        if f.first() == Some(&"E") && f.len() == 5 {
            let (Ok(tick), Ok(x), Ok(y), Ok(radius)) =
                (f[1].parse(), f[2].parse(), f[3].parse(), f[4].parse())
            else {
                continue;
            };
            explosions.push((tick, Vec2::new(x, y), radius));
            continue;
        }
        if f.first() == Some(&"D") && f.len() == 3 {
            let (Ok(tick), Ok(player)) = (f[1].parse(), f[2].parse()) else {
                continue;
            };
            deaths.push((tick, player));
            continue;
        }
        if f.len() < 5 {
            continue;
        }
        let (Ok(tick), Ok(player), Some(x), Some(y)) =
            (f[1].parse::<u64>(), f[2].parse::<u64>(), num(3), num(4))
        else {
            continue;
        };
        let rock = num(5).zip(num(6)).map(|(x, y)| Vec2::new(x, y));
        let entry = ((tick, player), Vec2::new(x, y), rock);
        if f[0] == "S" {
            server_state.insert(entry.0, (entry.1, entry.2));
        } else if f[0].starts_with('C') {
            client_state
                .entry(f[0].to_string())
                .or_default()
                .push(entry);
        }
    }

    let transport_name = match transport {
        TransportKind::Udp => "UDP",
        TransportKind::Iroh(IrohNetwork::Internet) => "iroh",
        TransportKind::Iroh(IrohNetwork::RelayOnly) => "iroh, C1 through a relay",
    };
    println!(
        "\n=== netcode spike report ({secs}s, 3 clients, localhost over {transport_name}, +{latency_ms}ms latency, {}ms jitter, 2% loss) ===",
        latency_ms / 5
    );
    for (name, reports) in &paths {
        let paths: Vec<&str> = reports
            .iter()
            .filter_map(|line| line.strip_prefix("P "))
            .collect();
        if !paths.is_empty() {
            println!(
                "iroh paths seen by {name} (peer, path, rtt ms, datagram bytes): {}",
                paths.join(" | ")
            );
        }
        for traffic in reports.iter().filter_map(|line| line.strip_prefix("B ")) {
            let f: Vec<&str> = traffic.split_whitespace().collect();
            if let [peer, sent, received] = f[..]
                && let (Ok(sent), Ok(received)) = (sent.parse::<f64>(), received.parse::<f64>())
            {
                println!(
                    "iroh traffic {name} <-> {peer}: sent {:.1} kB/s, received {:.1} kB/s (over {secs} s)",
                    sent / secs / 1000.0,
                    received / secs / 1000.0
                );
            }
        }
    }
    let peer_names: HashMap<u64, String> = own_peer
        .iter()
        .map(|(name, peer)| (*peer, name.clone()))
        .collect();
    print_traffic(
        secs,
        &peer_names,
        &sent_bytes,
        &message_traffic,
        &component_traffic,
    );
    let mut interest: Vec<_> = interest.into_iter().collect();
    interest.sort();
    for (peer, stats) in interest {
        let name = peer_names.get(&peer).cloned().unwrap_or(peer.to_string());
        let [early, popped, heard, lit, beaming, hidden] = stats.split(' ').collect::<Vec<_>>()[..]
        else {
            continue;
        };
        println!(
            "interest for {name}: shown {early} times early, {popped} only in sight, {heard} heard, {lit} for their light, {beaming} for their beam; hidden {hidden} times"
        );
    }
    report_contacts(&own_peer, &server_contacts, &client_contacts);
    println!("server samples: {}", server_state.len());
    let hitch_line = |tag: &str| {
        let frames = hitches.get(tag).map(Vec::as_slice).unwrap_or_default();
        let longest = frames.iter().copied().fold(0.0, f32::max);
        format!(
            "frames over {HITCH_MS} ms: {} (longest {longest:.0} ms)",
            frames.len()
        )
    };
    println!("server {}", hitch_line("S"));
    let (count, sealed) = derelicts.get("WS").copied().unwrap_or_default();
    println!("derelicts (server): {count}, sealed spots {sealed}");
    let player_ticks = |events: &[(u64, u64)]| {
        if events.is_empty() {
            return "none".to_string();
        }
        let list: Vec<String> = events
            .iter()
            .map(|(tick, player)| format!("player {player} at tick {tick}"))
            .collect();
        list.join(", ")
    };
    println!("ship deaths (server): {}", player_ticks(&deaths));
    println!("respawns (server): {}", player_ticks(&respawns));
    let just_died_or_respawned = |tick: u64, player: u64| {
        deaths
            .iter()
            .chain(&respawns)
            .any(|&(event, of)| of == player && (event..event + DEATH_SKIP).contains(&tick))
    };
    let transport_line = |world: &str| {
        transport_states
            .get(world)
            .map_or_else(|| "none".to_string(), |states| states.join(" -> "))
    };
    println!("transport states (server): {}", transport_line("TS"));
    let mut names: Vec<_> = client_state.keys().cloned().collect();
    names.sort();
    for name in names {
        let own: u64 = own_peer
            .get(&name)
            .copied()
            .unwrap_or_else(|| name[1..].parse().unwrap_or(0));
        let samples = &client_state[&name];
        let mut stats: HashMap<&str, Vec<f32>> = HashMap::new();
        let mut worst: Vec<(f32, u64, u64, &str)> = Vec::new();
        let (mut skipped_deaths, mut skipped_sightings) = (0, 0);
        // The tick each ship was last sampled on this client.
        let mut last_sampled: HashMap<u64, u64> = HashMap::new();
        for ((tick, player), pos, rock) in samples {
            // A ship coming into view is spawned at the last state the server sent, which
            // lags behind; the next rollback brings it up to the predicted tick. Interest
            // sends ships before they come into sight, so this happens out of sight.
            let first_sighting = last_sampled
                .insert(*player, *tick)
                .is_none_or(|last| tick - last > SAMPLE_TICKS);
            let Some((spos, srock)) = server_state.get(&(*tick, *player)) else {
                continue;
            };
            if just_died_or_respawned(*tick, *player) {
                skipped_deaths += 1;
                continue;
            }
            if first_sighting {
                skipped_sightings += 1;
                continue;
            }
            let kind = if *player == own {
                "own ship"
            } else {
                "other ship"
            };
            stats.entry(kind).or_default().push(pos.distance(*spos));
            worst.push((pos.distance(*spos), *tick, *player, kind));
            if let (Some(r), Some(sr)) = (rock, srock) {
                let kind = if *player == own {
                    "own towed rock"
                } else {
                    "other's towed rock"
                };
                stats.entry(kind).or_default().push(r.distance(*sr));
            }
        }
        println!(
            "\n{name} ({} samples matched by tick; skipped {skipped_deaths} after deaths and respawns, {skipped_sightings} first sightings):",
            samples.len()
        );
        // The server runs on after the clients quit; only count ticks the client played.
        let last_tick = samples
            .iter()
            .map(|((tick, _), ..)| *tick)
            .max()
            .unwrap_or(0);
        let mut sorted: Vec<i32> = input_margins
            .get(&own)
            .into_iter()
            .flatten()
            .filter(|(tick, _)| *tick <= last_tick)
            .map(|(_, margin)| *margin)
            .collect();
        if !sorted.is_empty() {
            sorted.sort();
            let late = sorted.iter().filter(|margin| **margin < 0).count();
            println!(
                "  input margin on server  min {}   p5 {}   median {}   ticks without input {late} of {}",
                sorted[0],
                sorted[sorted.len() * 5 / 100],
                sorted[sorted.len() / 2],
                sorted.len()
            );
        }
        if let Some(rtts) = rtts.get(&name) {
            let mean = rtts.iter().sum::<f32>() / rtts.len() as f32;
            let max = rtts.iter().copied().fold(0.0, f32::max);
            println!("  rtt (lightyear)    mean {mean:.1} ms   max {max:.1} ms");
        }
        let mut kinds: Vec<_> = stats.keys().copied().collect();
        kinds.sort();
        for kind in kinds {
            let mut v = stats[kind].clone();
            v.sort_by(f32::total_cmp);
            let mean = v.iter().sum::<f32>() / v.len() as f32;
            let p95 = v[(v.len() * 95 / 100).min(v.len() - 1)];
            let max = *v.last().unwrap();
            println!(
                "  {kind:<18} n={:<5} mean err {mean:.3} m   p95 {p95:.3} m   max {max:.3} m",
                v.len()
            );
        }
        worst.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (err, tick, player, kind) in worst.iter().take(3).filter(|w| w.0 > 1.0) {
            // An explosion close by pushed the ship on the server only (a ship flies up to
            // about a metre per tick, so it may have left the blast since).
            let blast = explosions.iter().find(|(exploded, at, radius)| {
                (tick.saturating_sub(DEATH_SKIP)..=*tick).contains(exploded)
                    && server_state[&(*tick, *player)].0.distance(*at)
                        < radius + (tick - exploded) as f32
            });
            let cause = blast.map_or(String::new(), |(exploded, ..)| {
                format!(" (explosion on the server at tick {exploded})")
            });
            println!("  worst: {kind} err {err:.2} m at tick {tick}{cause}");
        }
        let index = &name[1..];
        println!("  {}", hitch_line(index));
        let r = rollbacks
            .get(&format!("R{index}"))
            .copied()
            .unwrap_or_default();
        println!("  rollbacks: {} (resimulated ticks: {})", r.0, r.1);
        let (count, sealed) = derelicts
            .get(&format!("W{index}"))
            .copied()
            .unwrap_or_default();
        println!("  derelicts: {count}, sealed spots {sealed}");
        // Shapes replicate with a delay, and a late ship death can still change them: the
        // client should end on what the server had at most `MAX_SHAPE_LAG` ticks before.
        let (Some(server_rocks), Some(own_rocks)) =
            (rocks.get("AS"), rocks.get(&format!("A{index}")))
        else {
            continue;
        };
        if let Some(tick) = own_rocks
            .keys()
            .filter(|tick| server_rocks.contains_key(tick))
            .max()
        {
            let (server, client) = (server_rocks[tick], own_rocks[tick]);
            let behind = (0..=MAX_SHAPE_LAG.min(*tick))
                .find(|ticks| server_rocks.get(&(tick - ticks)) == Some(&client));
            let verdict = match behind {
                Some(0) => "in sync".to_string(),
                Some(ticks) => format!("in sync with the server {ticks} ticks before"),
                None => "DIFFERENT".to_string(),
            };
            println!(
                "  rocks and their cuts at tick {tick}: server {server:?}, client {client:?} ({verdict})"
            );
        }
        println!(
            "  transport states: {}",
            transport_line(&format!("T{index}"))
        );
        if let Some(shots) = client_shots.get(&name) {
            report_shots(shots, &server_shots);
            if let Some(hits) = ghost_hits.get(&name) {
                report_ghost_hits(shots, hits, &server_shots);
            }
        }
    }
}

/// Whether the shots a client ended by a ghost hit came back and flew on with the server.
/// How many ticks after the server a client may show a contact: the server's contacts take an
/// RTT and a send to arrive, while the client's timeline runs ahead.
const CONTACT_LAG: u64 = 48;

/// Per client: of the samples where its ship remembered a contact on the server, in how many
/// the client showed one too (within `CONTACT_LAG`), and in how many samples it showed one
/// only the server's contacts gave it.
fn report_contacts(
    own_peer: &HashMap<String, u64>,
    server_contacts: &HashMap<u64, Vec<u64>>,
    client_contacts: &HashMap<String, BTreeMap<u64, (u64, u64)>>,
) {
    let mut clients: Vec<_> = own_peer.iter().collect();
    clients.sort();
    for (name, peer) in clients {
        let held = server_contacts
            .get(peer)
            .map(Vec::as_slice)
            .unwrap_or_default();
        let shown = client_contacts.get(name);
        let shown_by = |tick: u64| {
            shown.is_some_and(|samples| {
                samples
                    .range(tick..=tick + CONTACT_LAG)
                    .any(|(_, &(count, _))| count > 0)
            })
        };
        let matched = held.iter().filter(|&&tick| shown_by(tick)).count();
        let through_server = shown
            .map(|samples| {
                samples
                    .values()
                    .filter(|(_, from_server)| *from_server > 0)
                    .count()
            })
            .unwrap_or(0);
        println!(
            "contacts of {name}: held on the server in {} samples, shown by the client in {matched}; \
             {through_server} samples showed contacts only the server gave",
            held.len()
        );
    }
}

fn report_ghost_hits(
    shots: &[ShotRecord],
    hits: &[((u64, u64), u64)],
    server_shots: &HashMap<(u64, u64), Option<u64>>,
) {
    let last_client_tick = shots.iter().map(|shot| shot.last).max().unwrap_or(0);
    let shown = |key: &(u64, u64)| shots.iter().find(|shot| (shot.shooter, shot.fired) == *key);
    let shown_again = hits
        .iter()
        .filter(|(key, tick)| shown(key).is_some_and(|shot| shot.last > *tick))
        .count();
    let ended_with_server = hits
        .iter()
        .filter(|(key, _)| match (shown(key), server_shots.get(key)) {
            (Some(shot), Some(Some(end))) => {
                *end < last_client_tick && shot.last.abs_diff(*end) <= 2
            }
            _ => false,
        })
        .count();
    println!(
        "    ghost hits (own shots ended here, not on the server) {}: shown again {shown_again}, ended with the server {ended_with_server}",
        hits.len()
    );
}

/// One `X` line: what a client showed of one shot.
struct ShotRecord {
    shooter: u64,
    fired: u64,
    first: u64,
    last: u64,
    gaps: u64,
    max_copies: u64,
    own: bool,
    from_server: bool,
    matched: bool,
    orphaned: bool,
    spawns: u64,
}

/// A client's own shots and everyone else's (rival ships, sentries) against the server's.
fn report_shots(shots: &[ShotRecord], server_shots: &HashMap<(u64, u64), Option<u64>>) {
    // The client logs until it exits; the server's last ticks may be missing from it.
    let last_client_tick = shots.iter().map(|shot| shot.last).max().unwrap_or(0);
    for own in [true, false] {
        let kind = if own { "own shots" } else { "others' shots" };
        let shots: Vec<&ShotRecord> = shots.iter().filter(|shot| shot.own == own).collect();
        if shots.is_empty() {
            continue;
        }
        let shooters: Vec<u64> = shots.iter().map(|shot| shot.shooter).collect();
        let (real, mispredicted): (Vec<&ShotRecord>, Vec<&ShotRecord>) = shots
            .iter()
            .partition(|shot| server_shots.contains_key(&(shot.shooter, shot.fired)));
        // Shots the server ended on their fire tick are never seen.
        let missing = server_shots
            .iter()
            .filter(|((shooter, fired), end)| {
                shooters.contains(shooter) && *fired + 8 < last_client_tick && **end != Some(*fired)
            })
            .filter(|(key, _)| !shots.iter().any(|shot| (shot.shooter, shot.fired) == **key))
            .count();
        let delays = |shots: &[&ShotRecord]| {
            let mut delays: Vec<u64> = shots
                .iter()
                .map(|shot| shot.first.saturating_sub(shot.fired))
                .collect();
            delays.sort();
            delays
        };
        let summary = |values: &[u64]| match values {
            [] => "-".to_string(),
            _ => format!(
                "median {} max {}",
                values[values.len() / 2],
                values[values.len() - 1]
            ),
        };
        let predicted: Vec<&ShotRecord> = real
            .iter()
            .copied()
            .filter(|shot| !shot.from_server)
            .collect();
        let from_server: Vec<&ShotRecord> = real
            .iter()
            .copied()
            .filter(|shot| shot.from_server)
            .collect();
        let on_fire_tick = predicted
            .iter()
            .filter(|shot| shot.first == shot.fired)
            .count();
        // Ended more than 2 ticks apart from the server's copy.
        let ended_apart = real
            .iter()
            .filter(|shot| match server_shots[&(shot.shooter, shot.fired)] {
                Some(end) => end < last_client_tick && shot.last.abs_diff(end) > 2,
                None => false,
            })
            .count();
        let mut shown_ticks: Vec<u64> = mispredicted
            .iter()
            .map(|shot| shot.last - shot.first + 1)
            .collect();
        shown_ticks.sort();
        println!(
            "  {kind}: {} the server fired, {missing} of those never shown; predicted {} ({on_fire_tick} on the fire tick, \
             delay ticks {}), taken over by the server {}; from the server {} (delay ticks {})",
            real.len(),
            predicted.len(),
            summary(&delays(&predicted)),
            predicted.iter().filter(|shot| shot.matched).count(),
            from_server.len(),
            summary(&delays(&from_server)),
        );
        println!(
            "    mispredicted {} (shown for ticks {}), duplicates {}, gaps {}, orphaned {}, ended apart from the server {ended_apart}",
            mispredicted.len(),
            summary(&shown_ticks),
            shots.iter().filter(|shot| shot.max_copies > 1).count(),
            shots.iter().filter(|shot| shot.gaps > 0).count(),
            shots.iter().filter(|shot| shot.orphaned).count(),
        );
        let mut spawns: Vec<u64> = shots.iter().map(|shot| shot.spawns).collect();
        spawns.sort();
        println!(
            "    spawned per shot (rollbacks re-spawn them): {}",
            summary(&spawns)
        );
    }
}

/// Server-to-client traffic per client, and what it is made of (`traffic.rs`).
fn print_traffic(
    secs: f64,
    peer_names: &HashMap<u64, String>,
    sent_bytes: &HashMap<u64, u64>,
    message_traffic: &HashMap<(u64, String), (u64, u64)>,
    component_traffic: &HashMap<(u64, String, String), (u64, u64)>,
) {
    let mut peers: Vec<_> = sent_bytes.keys().copied().collect();
    peers.sort();
    let rate = |bytes: u64| bytes as f64 / secs / 1000.0;
    for peer in &peers {
        let data: u64 = component_traffic
            .iter()
            .filter(|((p, ..), _)| p == peer)
            .map(|(_, (_, bytes))| bytes)
            .sum();
        let mut channels: Vec<_> = message_traffic
            .iter()
            .filter(|((p, _), _)| p == peer)
            .collect();
        channels.sort_by_key(|((_, channel), _)| channel.clone());
        let channels: Vec<String> = channels
            .iter()
            .map(|((_, channel), (count, bytes))| {
                format!(
                    "{channel} {:.1} kB/s in {:.0} msgs/s",
                    rate(*bytes),
                    *count as f64 / secs
                )
            })
            .collect();
        let name = peer_names.get(peer).cloned().unwrap_or(peer.to_string());
        println!(
            "server -> {name}: {:.1} kB/s on the link; replication {}; component data {:.1} kB/s",
            rate(sent_bytes[peer]),
            channels.join(", "),
            rate(data)
        );
    }
    if peers.is_empty() {
        return;
    }
    // Per client, averaged over the clients.
    let clients = peers.len() as f64;
    let mut by_kind: HashMap<&str, f64> = HashMap::new();
    let mut by_component: HashMap<(&str, &str), (f64, f64)> = HashMap::new();
    for ((_, kind, component), (times, bytes)) in component_traffic {
        *by_kind.entry(kind).or_default() += rate(*bytes) / clients;
        let entry = by_component.entry((kind, component)).or_default();
        entry.0 += *times as f64 / secs / clients;
        entry.1 += rate(*bytes) / clients;
    }
    let mut kinds: Vec<_> = by_kind.into_iter().collect();
    kinds.sort_by(|a, b| b.1.total_cmp(&a.1));
    let kinds: Vec<String> = kinds
        .iter()
        .map(|(kind, rate)| format!("{kind} {rate:.1}"))
        .collect();
    println!(
        "component data per client by entity kind (kB/s): {}",
        kinds.join(", ")
    );
    let mut components: Vec<_> = by_component.into_iter().collect();
    components.sort_by(|a, b| b.1.1.total_cmp(&a.1.1));
    println!(
        "  {:<10} {:<18} {:>8} {:>9}",
        "kind", "component", "sends/s", "kB/s"
    );
    for ((kind, component), (sends, rate)) in components.iter().take(16) {
        println!("  {kind:<10} {component:<18} {sends:>8.0} {rate:>9.2}");
    }
}
