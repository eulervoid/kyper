//! Where a file that lasts between runs is kept: the controls (`bindings`) and the preferences
//! (`preferences`). A file that can't be read gives the defaults and is moved aside before a
//! new one takes its place, so nothing a player set is lost.

use std::path::PathBuf;

use bevy::log::warn;
use kyper_profile::{SaveFileError, load_or_default, move_aside, save};
use serde::{Serialize, de::DeserializeOwned};

/// Where something is saved.
#[derive(Debug, Default)]
pub enum Storage {
    /// Only for this run.
    #[default]
    Nowhere,
    File(PathBuf),
    /// The file there can't be read. It is moved aside before a new one takes its place.
    BrokenFile(PathBuf),
}

impl Storage {
    /// What the file at `path` holds, or the default, and where to save changes to it.
    pub fn load<T: Default + DeserializeOwned>(path: PathBuf) -> (T, Self) {
        match load_or_default(&path) {
            Ok(value) => (value, Self::File(path)),
            Err(error) => {
                warn!("{}: {error}; using the defaults", path.display());
                let storage = match error {
                    SaveFileError::Parse(_) => Self::BrokenFile(path),
                    // Perhaps a good file.
                    SaveFileError::Io(_) | SaveFileError::Write(_) => Self::Nowhere,
                };
                (T::default(), storage)
            }
        }
    }

    pub fn save<T: Serialize>(&mut self, value: &T) -> Result<(), SaveFileError> {
        if let Self::BrokenFile(path) = self {
            let aside = move_aside(path)?;
            warn!("the file that can't be read is now {}", aside.display());
            *self = Self::File(std::mem::take(path));
        }
        match self {
            Self::File(path) => save(value, path),
            Self::Nowhere | Self::BrokenFile(_) => Ok(()),
        }
    }
}
