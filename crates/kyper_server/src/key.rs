//! Where the server keeps its iroh secret key: its public half is the invite code, so the
//! same file keeps the same code across restarts
//! ([`load_or_create_secret_key`](kyper_net::iroh::load_or_create_secret_key)).

use std::path::PathBuf;

/// Where the key goes without `--key`: `server.key` in the user's data directory. `None` if
/// there is none.
pub fn default_path() -> Option<PathBuf> {
    Some(dirs::data_dir()?.join("kyper").join("server.key"))
}
