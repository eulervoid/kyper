//! The `kyper_server` process, as the game's Host runs it.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Closing its stdin exits the app like Ctrl+C, which gives the loadouts back
/// (`profiles::give_loadouts_back_on_exit`).
#[test]
fn the_server_stops_once_its_stdin_closes() {
    let dir = std::env::temp_dir().join(format!("kyper_server_stop_{}", std::process::id()));
    let mut server = Command::new(env!("CARGO_BIN_EXE_kyper_server"))
        .arg("--until-stdin-closes")
        .arg("--key")
        .arg(dir.join("server.key"))
        .arg("--profiles")
        .arg(dir.join("profiles"))
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert!(
        server.try_wait().unwrap().is_none(),
        "runs while it is open"
    );

    drop(server.stdin.take());
    let closed = Instant::now();
    while server.try_wait().unwrap().is_none() {
        if closed.elapsed() > Duration::from_secs(20) {
            server.kill().unwrap();
            server.wait().unwrap();
            panic!("still running");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    _ = std::fs::remove_dir_all(dir);
}
