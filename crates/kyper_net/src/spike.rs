//! Milestone 5 netcode spike: scripted inputs, state logging, and a report that compares
//! client predictions against the server at the same tick.

use std::collections::HashMap;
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
use kyper_net::iroh::{self, Invite, IrohNetwork};
use kyper_net::protocol::PlayerId;
use kyper_net::shared::PROTOCOL_ID;
use kyper_net::{ClientTransport, NetClientPlugin, NetServerPlugin, ServerTransport};
use kyper_sim::geometry::polygon_area;
use kyper_sim::prelude::*;
use lightyear::prelude::client::input::InputSystems;
use lightyear::prelude::input::native::{ActionState, InputMarker};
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
    app.add_plugins(NetServerPlugin { transport })
        .add_plugins(SpikeMatchPlugin)
        .add_systems(FixedPostUpdate, log_state::<true>.after(PhysicsSystems::Last))
        .add_observer(log_death)
        .add_observer(print_invite);
    if let ServerTransport::Iroh = transport {
        app.add_plugins(IrohDiagnosticsPlugin);
    }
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
    app.add_plugins(NetClientPlugin { transport, link_conditioner })
        .add_plugins(SpikeMatchPlugin)
        .insert_resource(client)
        .add_observer(print_own_peer)
        .add_systems(FixedPreUpdate, scripted_input.in_set(InputSystems::WriteClientInputs))
        .add_systems(
            FixedPostUpdate,
            log_state::<false>
                .after(PhysicsSystems::Last)
                .run_if(not(lightyear::prelude::is_in_rollback)),
        );
    if let ClientTransport::Iroh { .. } = transport {
        app.add_plugins(IrohDiagnosticsPlugin);
    }
}

/// The spike plays one endless match on a fixed world, the same on server and clients.
struct SpikeMatchPlugin;

impl Plugin for SpikeMatchPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(MatchSettings {
            ai_count: 0,
            duration: Duration::MAX,
            seed: Some(PROTOCOL_ID),
            ..default()
        })
        .add_systems(Startup, |mut next: ResMut<NextState<MatchState>>| next.set(MatchState::Running));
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

fn log_death(trigger: On<Add<ShipInactive>>, tick: Res<SimTick>, ships: Query<&PlayerId>) {
    if let Ok(player) = ships.get(trigger.entity) {
        println!("D {} {}", tick.0, player.0.to_bits());
    }
}

/// Logs which paths iroh sessions take and how much they send.
struct IrohDiagnosticsPlugin;

impl Plugin for IrohDiagnosticsPlugin {
    fn build(&self, app: &mut App) {
        app.add_systems(Update, report_path).add_systems(Last, report_traffic_on_exit);
    }
}

/// The selected path of a session, as last reported.
#[derive(Component)]
struct ReportedPath(TransportAddr);

/// `P <peer> <direct|relay> <rtt ms> <datagram size>` whenever a session's path changes.
fn report_path(
    sessions: Query<(Entity, &IrohSession, &SelectedPath, &PacketRtt, &Session, Option<&ReportedPath>)>,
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
fn report_traffic_on_exit(mut exit: MessageReader<AppExit>, sessions: Query<(&IrohSession, &Session)>) {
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
}

impl Script {
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "tow" => Some(Self::Tow),
            "circle" => Some(Self::Circle),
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

#[derive(Default)]
struct ScriptState {
    start_tick: Option<u64>,
    target: Option<Vec2>,
}

type OwnShip<'w, 's> =
    Query<'w, 's, (&'static mut ActionState<ShipInput>, &'static Position), With<InputMarker<ShipInput>>>;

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
                    input.thrust = Vec2::from_angle(angle) * 0.5;
                }
                let nearest_big = rocks
                    .iter()
                    .filter(|(_, shape)| shape.area() >= 20.0)
                    .map(|(p, _)| p.0 - ship_pos.0)
                    .min_by(|a, b| a.length().total_cmp(&b.length()));
                input.aim = nearest_big.unwrap_or(Vec2::from_angle(angle));
                input.fire = t < SHOOT_TICKS;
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
                        input.thrust = Vec2::from_angle(angle) * 0.7;
                        input.aim = input.thrust;
                    }
                    _ => {}
                }
            }
        }
    }
    action.0 = input;
}

/// Every tick: `A<id> <tick> <rocks> <cuts>` (all cuts of all rocks: chips and splits).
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
    println!("A{} {} {} {cuts}", tag.trim_start_matches('C'), tick.0, rocks.iter().count());
    if !tick.0.is_multiple_of(8) {
        return;
    }
    for (player, pos, beam) in &ships {
        let mut line = format!("{tag} {} {} {:.4} {:.4}", tick.0, player.0.to_bits(), pos.x, pos.y);
        if let TractorBeam::Attached { target, .. } = beam
            && let Ok(rock) = bodies.get(*target)
        {
            line += &format!(" {:.4} {:.4}", rock.x, rock.y);
        }
        println!("{line}");
    }
    if !SERVER && tick.0.is_multiple_of(64) && let Some(m) = metrics {
        println!("R{} {} {} {}", tag.trim_start_matches('C'), tick.0, m.rollbacks, m.rollback_ticks);
    }
    if !SERVER && tick.0.is_multiple_of(64) && let Ok(link) = client_link.single() {
        println!("L{} {} {:.1}", tag.trim_start_matches('C'), tick.0, link.stats.rtt.as_secs_f64() * 1000.0);
    }
    if tick.0.is_multiple_of(64) {
        let sealed = derelicts
            .iter()
            .flat_map(|derelict| &derelict.spots)
            .filter(|spot| spot.state == SpotState::Sealed)
            .count();
        println!("W{} {} {} {sealed}", tag.trim_start_matches('C'), tick.0, derelicts.iter().count());
        for transport in &transports {
            let state = match transport.state {
                TransportState::WarpingIn { .. } => "warping-in",
                TransportState::Aborted { .. } => "aborted",
                TransportState::Waiting { .. } => "waiting",
                TransportState::Loading { .. } => "loading",
                TransportState::Departing { .. } => "departing",
                TransportState::Hauling { .. } => "hauling",
                TransportState::LeavingEmpty { .. } => "leaving-empty",
            };
            println!("T{} {} {state}", tag.trim_start_matches('C'), tick.0);
        }
    }
}

/// Run server + two clients as child processes and report prediction accuracy.
pub fn run_report(transport: TransportKind, secs: f64, latency_ms: u64) {
    let exe = std::env::current_exe().expect("current exe");
    let secs_arg = format!("{secs}");
    let server_secs_arg = (secs + 2.0).to_string();
    let latency_arg = format!("{latency_ms}");
    let spawn = |args: &[&str]| {
        Command::new(&exe)
            .args(args)
            .env("RUST_LOG", "warn")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn child")
    };
    // Collects a child's output; passes on its invite code as soon as it prints one.
    let collect = |child: std::process::Child, invite: Option<mpsc::Sender<String>>| {
        std::thread::spawn(move || {
            let mut lines = Vec::new();
            for line in BufReader::new(child.stdout.unwrap()).lines().map_while(Result::ok) {
                if let (Some(invite), Some(code)) = (&invite, line.strip_prefix("invite ")) {
                    _ = invite.send(code.to_string());
                }
                lines.push(line);
            }
            lines
        })
    };
    let (server, c1, c2) = match transport {
        TransportKind::Udp => {
            let port_arg = free_port().to_string();
            let server = collect(spawn(&["server", &server_secs_arg, &port_arg]), None);
            std::thread::sleep(std::time::Duration::from_millis(800));
            let client = |id, script| spawn(&["client", id, script, &secs_arg, &latency_arg, &port_arg]);
            (server, client("1", "tow"), client("2", "circle"))
        }
        TransportKind::Iroh(network) => {
            let (invite_tx, invite_rx) = mpsc::channel();
            let server = collect(spawn(&["server", "--iroh", &server_secs_arg]), Some(invite_tx));
            let Ok(code) = invite_rx.recv_timeout(std::time::Duration::from_secs(15)) else {
                eprintln!("the iroh server printed no invite code within 15 s (no relay reachable?)");
                std::process::exit(1);
            };
            // `--relay-only` relays client 1 only: n0's public relays pass about 1 Mbit/s per
            // connection, and two relayed clients share the host's one connection.
            let client = |id, script| {
                let mut args = vec!["client", id, script, "--iroh", &code, &secs_arg, &latency_arg];
                if network == IrohNetwork::RelayOnly && id == "1" {
                    args.push("--relay-only");
                }
                spawn(&args)
            };
            (server, client("1", "tow"), client("2", "circle"))
        }
    };
    let handles = [("server".to_string(), server), ("C1".to_string(), collect(c1, None)), ("C2".to_string(), collect(c2, None))];
    let mut lines = Vec::new();
    // Path reports (`P <peer> <kind> <rtt> <datagram size>`) per process.
    let mut paths: Vec<(String, Vec<String>)> = Vec::new();
    for (name, handle) in handles {
        let output = handle.join().unwrap();
        paths.push((name, output.iter().filter(|line| line.starts_with("P ") || line.starts_with("B ")).cloned().collect()));
        lines.extend(output);
    }

    // (tick, player) -> (ship, rock)
    type Key = (u64, u64);
    let mut server_state: HashMap<Key, (Vec2, Option<Vec2>)> = HashMap::new();
    let mut client_state: HashMap<String, Vec<(Key, Vec2, Option<Vec2>)>> = HashMap::new();
    let mut rollbacks: HashMap<String, (u64, u64)> = HashMap::new();
    let mut deaths: Vec<String> = Vec::new();
    // Last derelict count and sealed spots seen per world ("WS" = server).
    let mut derelicts: HashMap<String, (u64, u64)> = HashMap::new();
    // Rocks and their cuts per world and tick ("AS" = server).
    let mut rocks: HashMap<String, HashMap<u64, (u64, u64)>> = HashMap::new();
    // Transport states seen per world ("TS" = server), in order, without repeats.
    let mut transport_states: HashMap<String, Vec<String>> = HashMap::new();

    // Client tag ("C1") -> the peer ID its ship is logged under.
    let mut own_peer: HashMap<String, u64> = HashMap::new();
    // Client tag -> lightyear's RTT estimates (ms).
    let mut rtts: HashMap<String, Vec<f32>> = HashMap::new();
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
                rtts.entry(format!("C{}", &f[0][1..])).or_default().push(rtt);
            }
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('R')) && f.len() == 4 {
            rollbacks.insert(f[0].to_string(), (f[2].parse().unwrap_or(0), f[3].parse().unwrap_or(0)));
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('W')) && f.len() == 4 {
            derelicts.insert(f[0].to_string(), (f[2].parse().unwrap_or(0), f[3].parse().unwrap_or(0)));
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('A')) && f.len() == 4 {
            let (Ok(tick), Ok(count), Ok(cuts)) = (f[1].parse(), f[2].parse(), f[3].parse()) else { continue };
            rocks.entry(f[0].to_string()).or_default().insert(tick, (count, cuts));
            continue;
        }
        if f.first().is_some_and(|t| t.starts_with('T')) && f.len() == 3 {
            let states = transport_states.entry(f[0].to_string()).or_default();
            if states.last().map(String::as_str) != Some(f[2]) {
                states.push(f[2].to_string());
            }
            continue;
        }
        if f.first() == Some(&"D") && f.len() == 3 {
            deaths.push(format!("player {} at tick {}", f[2], f[1]));
            continue;
        }
        if f.len() < 5 {
            continue;
        }
        let (Ok(tick), Ok(player), Some(x), Some(y)) = (f[1].parse::<u64>(), f[2].parse::<u64>(), num(3), num(4)) else {
            continue;
        };
        let rock = num(5).zip(num(6)).map(|(x, y)| Vec2::new(x, y));
        let entry = ((tick, player), Vec2::new(x, y), rock);
        if f[0] == "S" {
            server_state.insert(entry.0, (entry.1, entry.2));
        } else if f[0].starts_with('C') {
            client_state.entry(f[0].to_string()).or_default().push(entry);
        }
    }

    let transport_name = match transport {
        TransportKind::Udp => "UDP",
        TransportKind::Iroh(IrohNetwork::Internet) => "iroh",
        TransportKind::Iroh(IrohNetwork::RelayOnly) => "iroh, C1 through a relay",
    };
    println!(
        "\n=== netcode spike report ({secs}s, 2 clients, localhost over {transport_name}, +{latency_ms}ms latency, {}ms jitter, 2% loss) ===",
        latency_ms / 5
    );
    for (name, reports) in &paths {
        let paths: Vec<&str> = reports.iter().filter_map(|line| line.strip_prefix("P ")).collect();
        if !paths.is_empty() {
            println!("iroh paths seen by {name} (peer, path, rtt ms, datagram bytes): {}", paths.join(" | "));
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
    println!("server samples: {}", server_state.len());
    let (count, sealed) = derelicts.get("WS").copied().unwrap_or_default();
    println!("derelicts (server): {count}, sealed spots {sealed}");
    println!("ship deaths (server): {}", if deaths.is_empty() { "none".to_string() } else { deaths.join(", ") });
    let transport_line = |world: &str| {
        transport_states.get(world).map_or_else(|| "none".to_string(), |states| states.join(" -> "))
    };
    println!("transport states (server): {}", transport_line("TS"));
    let mut names: Vec<_> = client_state.keys().cloned().collect();
    names.sort();
    for name in names {
        let own: u64 = own_peer.get(&name).copied().unwrap_or_else(|| name[1..].parse().unwrap_or(0));
        let samples = &client_state[&name];
        let mut stats: HashMap<&str, Vec<f32>> = HashMap::new();
        let mut worst: Vec<(f32, u64, &str)> = Vec::new();
        for ((tick, player), pos, rock) in samples {
            let Some((spos, srock)) = server_state.get(&(*tick, *player)) else { continue };
            let kind = if *player == own { "own ship" } else { "other ship" };
            stats.entry(kind).or_default().push(pos.distance(*spos));
            worst.push((pos.distance(*spos), *tick, kind));
            if let (Some(r), Some(sr)) = (rock, srock) {
                let kind = if *player == own { "own towed rock" } else { "other's towed rock" };
                stats.entry(kind).or_default().push(r.distance(*sr));
            }
        }
        println!("\n{name} ({} samples matched by tick):", samples.len());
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
            println!("  {kind:<18} n={:<5} mean err {mean:.3} m   p95 {p95:.3} m   max {max:.3} m", v.len());
        }
        worst.sort_by(|a, b| b.0.total_cmp(&a.0));
        for (err, tick, kind) in worst.iter().take(3).filter(|w| w.0 > 1.0) {
            println!("  worst: {kind} err {err:.2} m at tick {tick}");
        }
        let index = &name[1..];
        let r = rollbacks.get(&format!("R{index}")).copied().unwrap_or_default();
        println!("  rollbacks: {} (resimulated ticks: {})", r.0, r.1);
        let (count, sealed) = derelicts.get(&format!("W{index}")).copied().unwrap_or_default();
        println!("  derelicts: {count}, sealed spots {sealed}");
        // Shapes replicate with a delay, and a late ship death can still change them: the
        // client should end on what the server had at most `MAX_SHAPE_LAG` ticks before.
        let (Some(server_rocks), Some(own_rocks)) = (rocks.get("AS"), rocks.get(&format!("A{index}"))) else { continue };
        if let Some(tick) = own_rocks.keys().filter(|tick| server_rocks.contains_key(tick)).max() {
            let (server, client) = (server_rocks[tick], own_rocks[tick]);
            let behind = (0..=MAX_SHAPE_LAG.min(*tick))
                .find(|ticks| server_rocks.get(&(tick - ticks)) == Some(&client));
            let verdict = match behind {
                Some(0) => "in sync".to_string(),
                Some(ticks) => format!("in sync with the server {ticks} ticks before"),
                None => "DIFFERENT".to_string(),
            };
            println!("  rocks and their cuts at tick {tick}: server {server:?}, client {client:?} ({verdict})");
        }
        println!("  transport states: {}", transport_line(&format!("T{index}")));
    }
}
