//! Netcode spike (milestone 5).
//!
//! Usage:
//!   kyper_net report [--iroh [--relay-only]] [secs] [latency_ms]   run server + 2 scripted clients, print accuracy report
//!   kyper_net server [secs] [port]
//!   kyper_net server --iroh [secs]                  prints `invite <code>` once reachable
//!   kyper_net client <id> <tow|circle> [secs] [latency_ms] [port]   (circle also shoots rocks)
//!   kyper_net client <id> <tow|circle> --iroh <code> [--relay-only] [secs] [latency_ms]
//!
//! Over UDP, `report` runs its server on a free port, so parallel runs don't collide; the
//! others default to port 5888. With `--iroh`, clients dial the host by its invite code (its
//! iroh endpoint ID) and connect directly or through n0's relays; `--relay-only` keeps a
//! client on the relays (in `report`: client 1), to measure the fallback when NAT traversal fails.
//! `report` runs its children with `RUST_LOG=warn`, or with `SPIKE_LOG` if set.
//! With `SPIKE_DUMP=<dir>`, `report` also writes each child's output to `<dir>/<server|C1|C2>.txt`.
//! `SPIKE_AI=<n>` puts n AI ships into the match (none by default).

use std::time::Duration;

use bevy::{
    app::ScheduleRunnerPlugin, diagnostic::DiagnosticsPlugin, log::LogPlugin, prelude::*,
    state::app::StatesPlugin,
};

mod spike;
mod traffic;

use aeronet_iroh::iroh::SecretKey;
use kyper_net::iroh::IrohNetwork;
use kyper_net::shared::DEFAULT_SERVER_PORT;
use kyper_net::{ClientTransport, ServerTransport};
use spike::TransportKind;

fn headless_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins.set(ScheduleRunnerPlugin::run_loop(Duration::from_secs_f64(
            1.0 / 240.0,
        ))),
        TransformPlugin,
        DiagnosticsPlugin,
        StatesPlugin,
        LogPlugin::default(),
    ));
    app
}

fn quit_after(app: &mut App, secs: f64) {
    app.add_systems(
        Update,
        move |time: Res<Time<Real>>, mut exit: MessageWriter<AppExit>| {
            if time.elapsed_secs_f64() > secs {
                exit.write(AppExit::Success);
            }
        },
    );
}

fn main() {
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let network = match args.iter().position(|arg| arg == "--relay-only") {
        Some(i) => {
            args.remove(i);
            IrohNetwork::RelayOnly
        }
        None => IrohNetwork::Internet,
    };
    // `--iroh` (and a client's invite code after it) may stand anywhere after the mode.
    let iroh = args.iter().position(|arg| arg == "--iroh").map(|i| {
        args.remove(i);
        (args.first().map(String::as_str) == Some("client") && i < args.len())
            .then(|| args.remove(i))
    });
    let arg = |i: usize| args.get(i).map(String::as_str);
    let secs = |i: usize, default: f64| arg(i).and_then(|s| s.parse().ok()).unwrap_or(default);
    let port = |i: usize| {
        arg(i)
            .and_then(|s| s.parse().ok())
            .unwrap_or(DEFAULT_SERVER_PORT)
    };

    match arg(0) {
        Some("report") => {
            let transport = if iroh.is_some() {
                TransportKind::Iroh(network)
            } else {
                TransportKind::Udp
            };
            spike::run_report(transport, secs(1, 20.0), secs(2, 0.0) as u64);
        }
        Some("server") => {
            let transport = match iroh {
                Some(_) => ServerTransport::Iroh {
                    secret_key: SecretKey::generate(),
                },
                None => {
                    let port = port(2);
                    spike::ensure_port_free(port);
                    ServerTransport::Udp { port }
                }
            };
            let mut app = headless_app();
            spike::server_app(&mut app, transport);
            quit_after(&mut app, secs(1, f64::INFINITY));
            app.run();
        }
        Some("client") => {
            let id: u64 = arg(1).and_then(|s| s.parse().ok()).expect("client <id>");
            let script = arg(2)
                .and_then(spike::Script::parse)
                .expect("script: tow|circle");
            let mut app = headless_app();
            let latency_ms = secs(4, 0.0) as u64;
            let transport = match iroh {
                Some(code) => {
                    let code = code.expect("client --iroh <invite code>");
                    match code.parse() {
                        Ok(host) => ClientTransport::Iroh {
                            host,
                            network,
                            secret_key: SecretKey::generate(),
                        },
                        Err(error) => {
                            eprintln!("invalid invite code {code:?}: {error}");
                            std::process::exit(1);
                        }
                    }
                }
                None => ClientTransport::Udp {
                    port: port(5),
                    client_id: id,
                },
            };
            spike::client_app(
                &mut app,
                spike::SpikeClient { id, script },
                latency_ms,
                transport,
            );
            quit_after(&mut app, secs(3, f64::INFINITY));
            app.run();
        }
        _ => eprintln!(
            "usage: kyper_net report [--iroh [--relay-only]] [secs] [latency_ms] | server [--iroh] [secs] [port] \
             | client <id> <tow|circle> [--iroh <code> [--relay-only]] [secs] [latency_ms] [port]"
        ),
    }
}
