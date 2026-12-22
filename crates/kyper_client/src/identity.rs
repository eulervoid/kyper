//! The key this game joins servers with, the same every run: servers know the player by it.
//!
//! A server lets each player in once at a time, so two copies of the game running on one
//! machine need a key each. A copy claims the first key no other copy holds, by locking a
//! file next to it for as long as it runs: alone, that is always the same key, and a second
//! copy is the same second player every time.

use std::fs::{File, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use bevy::prelude::*;
use kyper_net::iroh::{SecretKey, load_or_create_secret_key};
use kyper_profile::identity_key_path;

/// More copies than this at once join as new players.
const MAX_COPIES: usize = 8;

struct Identity {
    secret_key: SecretKey,
    /// Holds the claim until the game quits.
    _lock: File,
}

/// This game's key, claimed the first time it is needed. A one-off key if none can be kept.
pub fn secret_key() -> SecretKey {
    static IDENTITY: OnceLock<Option<Identity>> = OnceLock::new();
    static ONE_OFF: OnceLock<SecretKey> = OnceLock::new();
    let identity = IDENTITY.get_or_init(|| {
        let paths: Vec<PathBuf> = (0..MAX_COPIES).filter_map(identity_key_path).collect();
        claim(&paths).unwrap_or_else(|error| {
            warn!("identity key: {error}");
            None
        })
    });
    match identity {
        Some(identity) => identity.secret_key.clone(),
        None => ONE_OFF
            .get_or_init(|| {
                warn!("no identity key to keep: joining as a new player");
                SecretKey::generate()
            })
            .clone(),
    }
}

/// Claims the first key in `paths` that no running game holds, creating it if it is new.
/// `None` if all are held.
fn claim(paths: &[PathBuf]) -> io::Result<Option<Identity>> {
    for path in paths {
        if let Some(lock) = try_lock(&path.with_extension("lock"))? {
            return Ok(Some(Identity {
                secret_key: load_or_create_secret_key(path)?,
                _lock: lock,
            }));
        }
    }
    Ok(None)
}

/// Locks the file at `path`, or `None` if another game holds it.
fn try_lock(path: &Path) -> io::Result<Option<File>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = File::create(path)?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(TryLockError::WouldBlock) => Ok(None),
        Err(TryLockError::Error(error)) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_running_at_once_have_a_key_each_and_keep_it() {
        let dir = std::env::temp_dir().join(format!("kyper-identity-{}", std::process::id()));
        let paths = [dir.join("identity.key"), dir.join("identity-2.key")];

        let first = claim(&paths).unwrap().unwrap();
        let second = claim(&paths).unwrap().unwrap();
        assert_ne!(first.secret_key.public(), second.secret_key.public());
        assert!(claim(&paths).unwrap().is_none(), "both are held");

        let first_player = first.secret_key.public();
        drop(first);
        let next_run = claim(&paths).unwrap().unwrap();
        assert_eq!(next_run.secret_key.public(), first_player);

        std::fs::remove_dir_all(dir).unwrap();
    }
}
