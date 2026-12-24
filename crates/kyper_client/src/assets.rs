//! The client's asset files (`crates/kyper_client/assets`: fonts, sounds, models), carried in
//! the binary, so it runs from any folder.
//!
//! The `AssetServer` loads fonts and sounds from them; the models and the asteroid models are
//! read directly ([`AssetFiles::read`]), as they are taken apart before they are drawn. To try
//! files out without a rebuild, `BEVY_ASSET_ROOT` names a folder whose `assets` is read
//! instead.
//!
//! Shaders are embedded one by one, next to the code that uses them (`embedded_asset!`).

use std::{
    borrow::Cow,
    io,
    path::{Path, PathBuf},
};

use bevy::{
    asset::io::{
        AssetSourceBuilder, AssetSourceId,
        memory::{Dir, MemoryAssetReader},
    },
    prelude::*,
};
use kyper_sim::prelude::{AsteroidModel, AsteroidModels};

// `static EMBEDDED_FILES: &[(&str, &[u8])]`: every file's path in the folder, with forward
// slashes, and its contents, sorted by path. Written by `build.rs`.
include!(concat!(env!("OUT_DIR"), "/embedded_files.rs"));

const ASSET_ROOT_VARIABLE: &str = "BEVY_ASSET_ROOT";

/// Where the asset files are read from.
#[derive(Resource, Debug, Clone)]
pub enum AssetFiles {
    Embedded,
    /// `assets` in the folder `BEVY_ASSET_ROOT` names.
    Folder(PathBuf),
}

/// `BEVY_ASSET_ROOT` names a folder without this `assets` folder.
#[derive(Debug)]
pub struct MissingAssetFolder(PathBuf);

impl std::fmt::Display for MissingAssetFolder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            formatter,
            "{ASSET_ROOT_VARIABLE} is set, but there is no folder {}. Unset it to use the assets in the binary.",
            self.0.display()
        )
    }
}

impl AssetFiles {
    pub fn from_env() -> Result<Self, MissingAssetFolder> {
        match std::env::var_os(ASSET_ROOT_VARIABLE) {
            Some(root) => Self::in_root(Path::new(&root)),
            None => Ok(Self::Embedded),
        }
    }

    fn in_root(root: &Path) -> Result<Self, MissingAssetFolder> {
        let folder = root.join("assets");
        if folder.is_dir() {
            Ok(Self::Folder(folder))
        } else {
            Err(MissingAssetFolder(folder))
        }
    }

    /// Makes these files the `AssetServer`'s default source. Goes before `AssetPlugin`, which
    /// builds the sources.
    pub fn register_source(&self, app: &mut App) {
        match self {
            Self::Embedded => {
                let root = Dir::default();
                for &(path, contents) in EMBEDDED_FILES {
                    root.insert_asset(Path::new(path), contents);
                }
                app.register_asset_source(
                    AssetSourceId::Default,
                    AssetSourceBuilder::new(move || {
                        Box::new(MemoryAssetReader { root: root.clone() })
                    }),
                );
            }
            // Bevy's own default source reads `assets` in `BEVY_ASSET_ROOT`.
            Self::Folder(_) => {}
        }
    }

    /// The contents of the file at `path` (like `models/wreck.glb`).
    pub fn read(&self, path: &str) -> io::Result<Cow<'static, [u8]>> {
        match self {
            Self::Embedded => EMBEDDED_FILES
                .binary_search_by_key(&path, |&(path, _)| path)
                .map(|index| Cow::Borrowed(EMBEDDED_FILES[index].1))
                .map_err(|_| io::Error::new(io::ErrorKind::NotFound, "not in the binary")),
            Self::Folder(folder) => std::fs::read(folder.join(path)).map(Cow::Owned),
        }
    }

    /// The names of the files right in `folder` (like `asteroids`), sorted.
    pub fn file_names(&self, folder: &str) -> io::Result<Vec<String>> {
        let mut names: Vec<String> = match self {
            Self::Embedded => EMBEDDED_FILES
                .iter()
                .filter_map(|(path, _)| path.strip_prefix(folder)?.strip_prefix('/'))
                .filter(|name| !name.contains('/'))
                .map(str::to_owned)
                .collect(),
            Self::Folder(root) => std::fs::read_dir(root.join(folder))?
                .map(|entry| Ok(entry?.file_name().to_string_lossy().into_owned()))
                .collect::<io::Result<_>>()?,
        };
        names.sort();
        Ok(names)
    }
}

/// The custom asteroid models: every `.glb` in `asteroids`, sorted by name, so the same seed lays
/// out the same world everywhere. One that fails to load is logged and left out.
pub fn load_asteroid_models(asset_files: &AssetFiles) -> AsteroidModels {
    let mut models = AsteroidModels::default();
    let file_names = asset_files.file_names("asteroids").unwrap_or_else(|error| {
        error!("no custom asteroid models: {error}");
        Vec::new()
    });
    for file_name in file_names {
        let Some(name) = file_name.strip_suffix(".glb") else {
            continue;
        };
        let model = asset_files
            .read(&format!("asteroids/{file_name}"))
            .map_err(|error| error.to_string())
            .and_then(|file| {
                AsteroidModel::from_gltf(name, &file).map_err(|error| error.to_string())
            });
        match model {
            Ok(model) => {
                info!(
                    "loaded asteroid model {name:?} ({} triangles)",
                    model.triangles.len()
                );
                models.add(model);
            }
            Err(error) => error!("skipping asteroid model {file_name}: {error}"),
        }
    }
    models
}

/// The licence texts of the fonts and sounds in the binary, each under its path.
pub fn licenses() -> String {
    EMBEDDED_FILES
        .iter()
        .filter(|(path, _)| path.to_ascii_lowercase().ends_with("license.txt"))
        .map(|(path, text)| format!("=== {path}\n\n{}\n\n", String::from_utf8_lossy(text).trim()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_binary_carries_the_folders_files() {
        let folder = AssetFiles::in_root(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        for directory in ["asteroids", "fonts", "models", "sounds/kenney"] {
            let names = AssetFiles::Embedded.file_names(directory).unwrap();
            assert!(!names.is_empty(), "{directory}");
            let mut in_folder = folder.file_names(directory).unwrap();
            in_folder.retain(|name| !name.starts_with('.'));
            assert_eq!(names, in_folder);
            for name in names {
                let path = format!("{directory}/{name}");
                let embedded = AssetFiles::Embedded.read(&path).unwrap();
                assert!(embedded == folder.read(&path).unwrap(), "{path}");
            }
        }
    }

    #[test]
    fn missing_files_and_folders_are_errors() {
        assert!(AssetFiles::Embedded.read("models/missing.glb").is_err());
        assert!(AssetFiles::in_root(Path::new("/missing")).is_err());
    }

    #[test]
    fn the_licenses_are_in_the_binary() {
        let licenses = licenses();
        for (path, _) in EMBEDDED_FILES {
            let folder = path.rsplit_once('/').unwrap().0;
            if folder.starts_with("sounds") {
                assert!(licenses.contains(&format!("=== {folder}/")), "{folder}");
            }
        }
        assert_eq!(licenses.matches("SIL OPEN FONT LICENSE Version").count(), 2);
    }
}
