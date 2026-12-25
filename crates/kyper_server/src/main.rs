//! `kyper_server`: the dedicated headless server. Prints `invite <code>` once players can
//! reach it; the code stays the same as long as its key file does (`--key`).

use std::path::PathBuf;
use std::time::Duration;

use bevy::{
    app::{ScheduleRunnerPlugin, TerminalCtrlCHandlerPlugin},
    log::LogPlugin,
    prelude::*,
    state::app::StatesPlugin,
};
use clap::Parser;
use kyper_net::ServerTransport;
use kyper_net::iroh::{Invite, IrohNetwork, IrohTransportPlugin};
use kyper_server::ServerPlugin;
use kyper_server::lobby::Seats;
use kyper_sim::prelude::*;

#[derive(Parser, Debug)]
#[command(about = "The dedicated Kyper server: players join by its invite code.")]
struct Args {
    /// The file with the server's key, which its invite code comes from. Created if missing.
    /// [default: `kyper/server.key` in the user's data directory]
    #[arg(long)]
    key: Option<PathBuf>,
    /// The directory of the players' profiles, one file per player.
    /// [default: `kyper/profiles` in the user's data directory]
    #[arg(long)]
    profiles: Option<PathBuf>,
    /// Ships in a match: one seat each. Players take seats as they join; AI ships fill the
    /// free ones (see `--ai`).
    #[arg(long, default_value_t = 4, value_parser = clap::value_parser!(u8).range(1..=MAX_SHIPS as i64))]
    ships: u8,
    /// Most AI ships in a match, in seats no player took. [default: every free seat]
    #[arg(long)]
    ai: Option<usize>,
    /// Match length in seconds.
    #[arg(long, default_value_t = MatchSettings::default().duration.as_secs())]
    secs: u64,
    /// World seed. A new random one for every match without it.
    #[arg(long)]
    seed: Option<u64>,
    /// Stop once stdin closes, like on Ctrl+C. For a program that runs the server as its child:
    /// it closes the pipe to stop it, and the server stops too if that program crashes.
    #[arg(long)]
    until_stdin_closes: bool,
}

fn main() {
    let args = Args::parse();
    let Some(key_path) = args.key.clone().or_else(kyper_server::key::default_path) else {
        eprintln!("no data directory for the server's key; give one with --key <path>");
        std::process::exit(1);
    };
    let secret_key = match kyper_net::iroh::load_or_create_secret_key(&key_path) {
        Ok(key) => key,
        Err(error) => {
            eprintln!("the server's key ({}): {error}", key_path.display());
            std::process::exit(1);
        }
    };
    let Some(profile_dir) = args
        .profiles
        .clone()
        .or_else(kyper_server::profiles::default_dir)
    else {
        eprintln!("no data directory for the players' profiles; give one with --profiles <dir>");
        std::process::exit(1);
    };
    let ships = usize::from(args.ships);
    let settings = MatchSettings {
        duration: Duration::from_secs(args.secs),
        seed: args.seed,
        ..default()
    };

    // Ctrl+C and SIGTERM exit the app, so a match cut short gives the players their loadouts
    // back. Installed here, not by `TerminalCtrlCHandlerPlugin`: that one gives up if a signal
    // isn't at its default (a background job ignores SIGINT, `nohup` SIGHUP); this overwrites.
    if let Err(error) = ctrlc::set_handler(TerminalCtrlCHandlerPlugin::gracefully_exit) {
        warn!("no Ctrl+C handler: {error}");
    }
    if args.until_stdin_closes {
        std::thread::spawn(|| {
            // An error ends it like the end of the input does.
            _ = std::io::copy(&mut std::io::stdin().lock(), &mut std::io::sink());
            TerminalCtrlCHandlerPlugin::gracefully_exit();
        });
    }
    let mut app = App::new();
    app.set_error_handler(kyper_sim::error_handler::log_and_go_on);
    app.add_plugins((
        MinimalPlugins.set(ScheduleRunnerPlugin::run_loop(Duration::from_secs_f64(
            1.0 / 240.0,
        ))),
        TransformPlugin,
        StatesPlugin,
        LogPlugin::default(),
        // Turns the handler's signal into `AppExit`.
        TerminalCtrlCHandlerPlugin,
    ))
    .add_plugins(ServerPlugin {
        seats: Seats::new(ships, args.ai.unwrap_or(ships)),
        profile_dir,
    })
    // After the lightyear plugins, which add the link plugins it builds on.
    .add_plugins(IrohTransportPlugin {
        network: IrohNetwork::Internet,
    })
    .insert_resource(settings)
    .insert_resource(guard_config())
    // Like in a local match (see the client's `debug` module).
    .insert_resource(CollisionAssistConfig::from_env())
    .insert_resource(TurnAssistConfig::from_env())
    .add_systems(Startup, move |mut commands: Commands| {
        kyper_net::server::start_server(
            &mut commands,
            ServerTransport::Iroh {
                secret_key: secret_key.clone(),
            },
        );
    })
    .add_observer(print_invite)
    .run();
}

/// `KYPER_GUARD_ALERT=lockdown` (any stage, `clock` or `off`) fixes how the Guards come in,
/// like in a local match (see the client's `debug` module).
fn guard_config() -> GuardConfig {
    let mut config = GuardConfig::default();
    if let Ok(value) = std::env::var("KYPER_GUARD_ALERT") {
        match GuardSchedule::parse(&value) {
            Some(schedule) => config.schedule = schedule,
            None => warn!(
                "KYPER_GUARD_ALERT: no schedule {value:?} (off, clock, unaware, patrol, search, lockdown)"
            ),
        }
    }
    config
}

/// `invite <code>` on stdout, for players and for scripts that start a client to join
/// (`KYPER_JOIN`).
fn print_invite(trigger: On<Add<Invite>>, invites: Query<&Invite>) {
    if let Ok(invite) = invites.get(trigger.entity) {
        println!("invite {}", invite.0);
    }
}
