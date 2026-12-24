//! Writes the table of the asset files the binary carries (`src/assets.rs`).

use std::{
    fmt::Write,
    path::{Path, PathBuf},
};

fn main() {
    // Runs again whenever a file in there changes, comes or goes.
    println!("cargo::rerun-if-changed=assets");

    let mut paths = Vec::new();
    collect_files(Path::new("assets"), "", &mut paths);
    paths.sort();

    let mut table = String::from("static EMBEDDED_FILES: &[(&str, &[u8])] = &[\n");
    for path in paths {
        // The folder is named when the client compiles, not here: a build script's output that
        // comes from another clone's build cache must not lead to that clone's files.
        let file = format!("/assets/{path}");
        writeln!(
            table,
            "    ({path:?}, include_bytes!(concat!(env!(\"CARGO_MANIFEST_DIR\"), {file:?}))),"
        )
        .unwrap();
    }
    table.push_str("];\n");

    let out_dir = PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    std::fs::write(out_dir.join("embedded_files.rs"), table).unwrap();
}

/// Adds the files in `folder` and below to `paths`, each with `prefix` before its name. Leaves
/// out hidden ones (`.DS_Store`).
fn collect_files(folder: &Path, prefix: &str, paths: &mut Vec<String>) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let entry = entry.unwrap();
        let name = entry.file_name().into_string().unwrap();
        if name.starts_with('.') {
            continue;
        }
        let path = format!("{prefix}{name}");
        if entry.file_type().unwrap().is_dir() {
            collect_files(&entry.path(), &format!("{path}/"), paths);
        } else {
            paths.push(path);
        }
    }
}
