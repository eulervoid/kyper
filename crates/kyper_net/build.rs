//! Computes the protocol version (`shared::PROTOCOL_VERSION`): a hash of everything that decides
//! what goes over the wire and how both sides simulate it.
//!
//! Nobody has to remember to bump it, it also tells uncommitted changes apart, and a change that
//! only touches the client's looks or the docs leaves it alone. It is cautious: a change to a
//! comment in one of these files makes a new version too.

use std::{
    hash::Hasher,
    path::{Path, PathBuf},
};

use fnv::FnvHasher;

/// From this package's folder: the sources of the crates whose types and simulation both sides
/// share, and what picks the versions and features of their dependencies (lightyear's own
/// messages, the encoding, the physics).
const PROTOCOL_SOURCES: [&str; 8] = [
    "../../Cargo.lock",
    "../../Cargo.toml",
    "../kyper_profile/Cargo.toml",
    "../kyper_profile/src",
    "../kyper_sim/Cargo.toml",
    "../kyper_sim/src",
    "Cargo.toml",
    "src",
];

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    let mut hasher = FnvHasher::default();
    for source in PROTOCOL_SOURCES {
        // Runs again whenever the file, or one in the folder, changes, comes or goes.
        println!("cargo::rerun-if-changed={source}");
        hash_source(Path::new(source), source, &mut hasher);
    }
    println!(
        "cargo::rustc-env=KYPER_PROTOCOL_VERSION={:016x}",
        hasher.finish()
    );
}

/// Adds the file at `path`, or the files in the folder there and below, to the hash. `name` is
/// the path with `/` on every platform. Leaves out hidden files (`.DS_Store`).
fn hash_source(path: &Path, name: &str, hasher: &mut FnvHasher) {
    if path.is_dir() {
        let mut entries: Vec<(String, PathBuf)> = std::fs::read_dir(path)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (entry.file_name().into_string().unwrap(), entry.path())
            })
            .filter(|(file_name, _)| !file_name.starts_with('.'))
            .collect();
        entries.sort();
        for (file_name, path) in entries {
            hash_source(&path, &format!("{name}/{file_name}"), hasher);
        }
    } else {
        let mut content = std::fs::read(path).unwrap();
        // Git may check files out with Windows line endings.
        content.retain(|byte| *byte != b'\r');
        for part in [name.as_bytes(), &content] {
            hasher.write(&(part.len() as u64).to_le_bytes());
            hasher.write(part);
        }
    }
}
