//! Milestone 5 netcode spike: scripted inputs, state logging, and a report that compares
//! client predictions against the server at the same tick.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};

use avian2d::prelude::*;
use bevy::prelude::*;
use kyper_sim::geometry::polygon_area;
use kyper_sim::prelude::*;
use lightyear::prelude::*;

use crate::client::{ClientSettings, OwnShip};
use crate::protocol::PlayerId;
use crate::shared;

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

#[derive(Default)]
pub(crate) struct ScriptState {
    start_tick: Option<u64>,
    target: Option<Vec2>,
}

pub(crate) fn scripted_input(
    settings: Res<ClientSettings>,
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
        match settings.script {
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

/// Every 8 ticks: `S|C<id> <tick> <player> <x> <y> [<rock_x> <rock_y>]` (rock = beam target),
/// plus client rollback metrics and, every 64 ticks, `W<id> <tick> <derelicts> <sealed spots>`,
/// `A<id> <tick> <rocks> <cuts>` (all cuts of all rocks: chips and splits) and
/// `T<id> <tick> <state>` per transport.
pub(crate) fn log_state<const SERVER: bool>(
    tick: Res<SimTick>,
    settings: Option<Res<ClientSettings>>,
    ships: Query<(&PlayerId, &Position, &TractorBeam)>,
    bodies: Query<&Position>,
    derelicts: Query<&Derelict>,
    rocks: Query<&AsteroidShape>,
    transports: Query<&kyper_sim::transport::Transport>,
    metrics: Option<Res<lightyear::prediction::diagnostics::PredictionMetrics>>,
) {
    if !tick.0.is_multiple_of(8) {
        return;
    }
    let tag = if SERVER {
        "S".to_string()
    } else {
        format!("C{}", settings.map(|s| s.id).unwrap_or(0))
    };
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
    if tick.0.is_multiple_of(64) {
        let sealed = derelicts
            .iter()
            .flat_map(|derelict| &derelict.spots)
            .filter(|spot| spot.state == SpotState::Sealed)
            .count();
        println!("W{} {} {} {sealed}", tag.trim_start_matches('C'), tick.0, derelicts.iter().count());
        let cuts: usize = rocks.iter().map(|shape| shape.cuts.len()).sum();
        println!("A{} {} {} {cuts}", tag.trim_start_matches('C'), tick.0, rocks.iter().count());
        for transport in &transports {
            let state = match transport.state {
                TransportState::WarpingIn { .. } => "warping-in",
                TransportState::Aborted { .. } => "aborted",
                TransportState::Waiting { .. } => "waiting",
                TransportState::Departing { .. } => "departing",
                TransportState::LeavingEmpty { .. } => "leaving-empty",
            };
            println!("T{} {} {state}", tag.trim_start_matches('C'), tick.0);
        }
    }
}

/// Run server + two clients as child processes and report prediction accuracy.
pub fn run_report(secs: f64, latency_ms: u64) {
    let exe = std::env::current_exe().expect("current exe");
    let secs_arg = format!("{secs}");
    let latency_arg = format!("{latency_ms}");
    let port_arg = shared::free_port().to_string();
    let spawn = |args: &[&str]| {
        Command::new(&exe)
            .args(args)
            .env("RUST_LOG", "warn")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn child")
    };
    let server = spawn(&["server", &(secs + 2.0).to_string(), &port_arg]);
    std::thread::sleep(std::time::Duration::from_millis(800));
    let c1 = spawn(&["client", "1", "tow", &secs_arg, &latency_arg, &port_arg]);
    let c2 = spawn(&["client", "2", "circle", &secs_arg, &latency_arg, &port_arg]);

    let collect = |child: std::process::Child| {
        std::thread::spawn(move || {
            let lines: Vec<String> = BufReader::new(child.stdout.unwrap())
                .lines()
                .map_while(Result::ok)
                .collect();
            lines
        })
    };
    let handles = [collect(server), collect(c1), collect(c2)];
    let mut lines = Vec::new();
    for h in handles {
        lines.extend(h.join().unwrap());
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

    for line in &lines {
        let f: Vec<&str> = line.split_whitespace().collect();
        let num = |i: usize| f.get(i).and_then(|v| v.parse::<f32>().ok());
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

    println!(
        "\n=== netcode spike report ({secs}s, 2 clients, localhost, +{latency_ms}ms latency, {}ms jitter, 2% loss) ===",
        latency_ms / 5
    );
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
        let own: u64 = name[1..].parse().unwrap_or(0);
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
        let r = rollbacks.get(&format!("R{own}")).copied().unwrap_or_default();
        println!("  rollbacks: {} (resimulated ticks: {})", r.0, r.1);
        let (count, sealed) = derelicts.get(&format!("W{own}")).copied().unwrap_or_default();
        println!("  derelicts: {count}, sealed spots {sealed}");
        // Shapes replicate with a delay, but the shooting stops early: by the last tick both
        // logged, they should agree.
        let (Some(server_rocks), Some(own_rocks)) = (rocks.get("AS"), rocks.get(&format!("A{own}"))) else { continue };
        if let Some(tick) = own_rocks.keys().filter(|tick| server_rocks.contains_key(tick)).max() {
            let (server, client) = (server_rocks[tick], own_rocks[tick]);
            let verdict = if server == client { "in sync" } else { "DIFFERENT" };
            println!("  rocks and their cuts at tick {tick}: server {server:?}, client {client:?} ({verdict})");
        }
        println!("  transport states: {}", transport_line(&format!("T{own}")));
    }
}
