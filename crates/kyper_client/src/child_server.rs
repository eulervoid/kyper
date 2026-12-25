//! The base station's Host, for playtests: starts the `kyper_server` next to the game's executable
//! as a child process, with the match rules set there, reads `invite <code>` from its stdout and
//! joins it. Leaving the session or quitting the game stops the server, which gives the loadouts of
//! a running match back first.

use std::io::{BufRead, BufReader, ErrorKind};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

use bevy::platform::cell::SyncCell;
use bevy::prelude::*;
use kyper_net::iroh::CloseEndpoints;
use kyper_profile::{child_server_key_path, child_server_profile_dir};
use kyper_sim::prelude::*;

use crate::net::{self, SessionNotice};
use crate::roster::Roster;

pub fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        join_child_server.run_if(resource_exists::<ChildServer>),
    )
    .add_systems(
        Last,
        (|mut commands: Commands| commands.remove_resource::<ChildServer>())
            .run_if(on_message::<AppExit>)
            // The host has to be connected until the server stopped, or it takes them for a
            // player who left mid-match, who loses their loadout.
            .before(CloseEndpoints),
    );
}

/// How long the server gets to stop by itself. It needs up to half a second to tell the players
/// (`kyper_net::iroh`); the game stands still meanwhile.
const STOP_TIMEOUT: Duration = Duration::from_secs(2);

/// The `kyper_server` this game started. Removing it stops the server and waits for that.
#[derive(Resource)]
pub struct ChildServer {
    process: Child,
    state: ChildServerState,
}

enum ChildServerState {
    /// Waiting for its invite code, which a thread reads from its stdout.
    Starting(SyncCell<Receiver<String>>),
    /// This game joined it with its invite code.
    Joined { invite: String },
}

impl ChildServer {
    /// The invite code, once the server gave it.
    pub fn invite(&self) -> Option<&str> {
        match &self.state {
            ChildServerState::Starting(_) => None,
            ChildServerState::Joined { invite } => Some(invite),
        }
    }
}

impl Drop for ChildServer {
    fn drop(&mut self) {
        stop(&mut self.process, STOP_TIMEOUT);
    }
}

/// Closes `process`' stdin, which asks it to stop (`--until-stdin-closes`), and kills it if it
/// still runs after `timeout`.
fn stop(process: &mut Child, timeout: Duration) {
    drop(process.stdin.take());
    let asked = Instant::now();
    while asked.elapsed() < timeout {
        match process.try_wait() {
            Ok(Some(_)) => return,
            Ok(None) => std::thread::sleep(Duration::from_millis(5)),
            Err(error) => {
                warn!("no word whether kyper_server stopped: {error}");
                break;
            }
        }
    }
    warn!("kyper_server didn't stop by itself; killing it");
    if let Err(error) = process.kill() {
        warn!("couldn't stop kyper_server: {error}");
    }
    // Reaps it.
    _ = process.wait();
}

/// Starts `kyper_server` with `settings`' ships and rules; this game joins it once it
/// gave its invite code. The notice says why it didn't start.
pub fn host(
    commands: &mut Commands,
    roster: &Roster,
    settings: &MatchSettings,
) -> Result<(), SessionNotice> {
    let game = std::env::current_exe().map_err(|error| {
        warn!("no path to the game's executable: {error}");
        SessionNotice::ServerMissing
    })?;
    let path = game.with_file_name(format!("kyper_server{}", std::env::consts::EXE_SUFFIX));
    let mut command = Command::new(&path);
    command
        .args(["--ships", &roster.ship_count().to_string()])
        .args(["--secs", &settings.duration.as_secs().to_string()])
        .arg("--until-stdin-closes")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    if let Some(seed) = settings.seed {
        command.args(["--seed", &seed.to_string()]);
    }
    if let Some(key) = child_server_key_path() {
        command.arg("--key").arg(key);
    }
    if let Some(profiles) = child_server_profile_dir() {
        command.arg("--profiles").arg(profiles);
    }
    let mut process = command.spawn().map_err(|error| {
        warn!("couldn't start {}: {error}", path.display());
        match error.kind() {
            ErrorKind::NotFound => SessionNotice::ServerMissing,
            _ => SessionNotice::ServerFailed,
        }
    })?;
    let stdout = process.stdout.take().expect("stdout is piped");
    let (sender, receiver) = mpsc::channel();
    // Reads until the server ends, so it never blocks on a full pipe.
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(invite) = line.strip_prefix("invite ") {
                _ = sender.send(invite.to_string());
            }
        }
    });
    commands.insert_resource(ChildServer {
        process,
        state: ChildServerState::Starting(SyncCell::new(receiver)),
    });
    Ok(())
}

/// Joins the server once it gave its invite code; stops it with a notice if it ended first.
fn join_child_server(
    mut child: ResMut<ChildServer>,
    mut notice: ResMut<SessionNotice>,
    mut commands: Commands,
) {
    let received = match &mut child.state {
        ChildServerState::Starting(receiver) => receiver.get().try_recv(),
        ChildServerState::Joined { .. } => return,
    };
    let invite = match received {
        Ok(invite) => invite,
        Err(TryRecvError::Empty) => return,
        Err(TryRecvError::Disconnected) => {
            warn!("kyper_server ended before giving its invite code");
            *notice = SessionNotice::ServerFailed;
            commands.remove_resource::<ChildServer>();
            return;
        }
    };
    // For scripts that start a second game to join (`KYPER_JOIN`).
    println!("invite {invite}");
    match net::join(&mut commands, &invite) {
        Ok(()) => child.state = ChildServerState::Joined { invite },
        Err(error) => {
            warn!("kyper_server's invite code {invite:?}: {error}");
            *notice = SessionNotice::ServerFailed;
            commands.remove_resource::<ChildServer>();
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn start(program: &str, args: &[&str]) -> Child {
        Command::new(program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .unwrap()
    }

    /// `cat` ends with its input, `sleep` doesn't read it.
    #[test]
    fn a_server_stops_by_itself_or_is_killed() {
        let mut obedient = start("cat", &[]);
        stop(&mut obedient, Duration::from_secs(30));
        assert!(obedient.wait().unwrap().success());

        let mut stuck = start("sleep", &["60"]);
        stop(&mut stuck, Duration::from_millis(20));
        assert!(!stuck.wait().unwrap().success(), "killed");
    }
}
