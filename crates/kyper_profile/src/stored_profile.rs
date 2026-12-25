//! A profile and the file that keeps it ([`StoredProfile`]).

use std::path::{Path, PathBuf};

use tracing::warn;

use crate::{Profile, load_or_default, move_aside, save};

/// A player's profile with its file. A file that can't be read (it names something this version
/// doesn't know, say) is never written over: the player gets a new profile, and once there is
/// something to save, the file is moved aside ([`move_aside`]) and the new profile takes its
/// place. Problems with the file are logged.
#[derive(Debug)]
pub struct StoredProfile {
    profile: Profile,
    file: ProfileFile,
}

#[derive(Debug)]
enum ProfileFile {
    /// Only for this run.
    Nowhere,
    /// Saved there.
    At(PathBuf),
    /// The file there can't be read, and nothing has been saved since.
    Unreadable(PathBuf),
    /// Saved at `path`, where a file was that can't be read. That one is at `aside` now.
    Replaced { path: PathBuf, aside: PathBuf },
}

impl StoredProfile {
    /// Loads the profile at `path`; a new one if there is no file yet, or none that can be read
    /// ([`Self::unreadable_file`]). If the game or server ended mid-match, its loadout is still
    /// in that match: the caller decides whether to return ([`Profile::return_loadout`]) or
    /// forfeit it ([`Profile::forfeit_loadout`]), with [`Self::adjust`].
    pub fn load(path: PathBuf) -> Self {
        match load_or_default::<Profile>(&path) {
            Ok(profile) => Self {
                profile,
                file: ProfileFile::At(path),
            },
            Err(error) => {
                warn!("{}: {error}; starting a new profile", path.display());
                Self {
                    profile: Profile::default(),
                    file: ProfileFile::Unreadable(path),
                }
            }
        }
    }

    /// One that no file keeps.
    pub fn unsaved(profile: Profile) -> Self {
        Self {
            profile,
            file: ProfileFile::Nowhere,
        }
    }

    pub fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Changes the profile and saves it if that made a difference.
    pub fn change<R>(&mut self, change: impl FnOnce(&mut Profile) -> R) -> R {
        let before = self.profile.clone();
        let result = change(&mut self.profile);
        if self.profile != before {
            self.save();
        }
        result
    }

    /// Changes the profile without saving it: for what the next run does again by itself, so that
    /// the file stays as it is until the player changes something.
    pub fn adjust(&mut self, change: impl FnOnce(&mut Profile)) {
        change(&mut self.profile);
    }

    /// Where the player's earlier profile is, if it couldn't be read and this is a new one.
    pub fn unreadable_file(&self) -> Option<&Path> {
        match &self.file {
            ProfileFile::Nowhere | ProfileFile::At(_) => None,
            ProfileFile::Unreadable(path) | ProfileFile::Replaced { aside: path, .. } => Some(path),
        }
    }

    fn save(&mut self) {
        if let ProfileFile::Unreadable(path) = &self.file {
            match move_aside(path) {
                Ok(aside) => {
                    warn!("the profile that can't be read is in {}", aside.display());
                    let path = path.clone();
                    self.file = ProfileFile::Replaced { path, aside };
                }
                Err(error) => {
                    warn!(
                        "{}: {error}; the new profile isn't saved, as this one is in its place",
                        path.display()
                    );
                    return;
                }
            }
        }
        match &self.file {
            ProfileFile::At(path) | ProfileFile::Replaced { path, .. } => {
                if let Err(error) = save(&self.profile, path) {
                    warn!("{}: {error}", path.display());
                }
            }
            ProfileFile::Nowhere | ProfileFile::Unreadable(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use kyper_sim::ship_color::ShipColor;

    use super::*;

    /// An empty directory of its own for `test`.
    fn temp_dir(test: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kyper_profile_{test}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn load(path: &Path) -> StoredProfile {
        StoredProfile::load(path.to_path_buf())
    }

    fn paint(stored: &mut StoredProfile, color: ShipColor) {
        stored.change(|profile| profile.ship_color = color);
    }

    #[test]
    fn an_unreadable_file_is_never_written_over_and_what_follows_is_saved() {
        let dir = temp_dir("unreadable");
        let path = dir.join("profile-1.ron");
        let mut renamed_item = Profile::default();
        renamed_item.stash.credits = 100;
        save(&renamed_item, &path).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let text = text.replacen("items: {", "items: { NoSuchItem: 1,", 1);
        assert!(text.contains("NoSuchItem"), "{text}");

        for (number, unreadable) in [(1, text.as_str()), (2, "not a profile")] {
            std::fs::write(&path, unreadable).unwrap();
            let mut stored = load(&path);
            assert_eq!(stored.profile(), &Profile::default());
            stored.change(|_| ());
            assert_eq!(stored.unreadable_file(), Some(&*path));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), unreadable);

            let aside = dir.join(format!("profile-1.broken-{number}.ron"));
            for color in [ShipColor::Lime, ShipColor::default(), ShipColor::Lime] {
                paint(&mut stored, color);
                assert_eq!(stored.unreadable_file(), Some(&*aside));
                assert_eq!(std::fs::read_to_string(&aside).unwrap(), unreadable);
                let next_run = load(&path);
                assert_eq!(next_run.profile().ship_color, color);
                assert_eq!(next_run.unreadable_file(), None);
            }
        }
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// The new profile stays in memory if the file can't be moved out of its way.
    #[test]
    fn a_file_that_cannot_be_moved_stays_as_it_is() {
        let dir = temp_dir("stuck");
        let path = dir.join("profile-1.ron");
        std::fs::write(&path, "not a profile").unwrap();
        let mut stored = load(&path);
        std::fs::remove_file(&path).unwrap();
        paint(&mut stored, ShipColor::Lime);
        assert_eq!(stored.profile().ship_color, ShipColor::Lime);
        assert_eq!(stored.unreadable_file(), Some(&*path));
        assert!(!path.exists());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_profile_is_saved_only_when_it_changed() {
        let dir = temp_dir("unchanged");
        let path = dir.join("profile-1.ron");
        let mut stored = load(&path);
        stored.change(|_| ());
        assert!(!path.exists());
        paint(&mut stored, ShipColor::Lime);
        assert_eq!(load(&path).profile(), stored.profile());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
