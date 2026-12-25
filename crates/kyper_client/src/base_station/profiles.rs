//! The profiles the base station shows and changes: the local players' own, or, once joined,
//! the player's profile on the server ([`ServerProfile`]), which owns it, so every change is a
//! request the server checks (`ProfileRequest`).

use std::path::PathBuf;

use bevy::{ecs::system::SystemParam, prelude::*};
use kyper_net::protocol::{LobbyChannel, OwnProfile, ProfileRequest};
use kyper_profile::{Profile, profile_path};
use kyper_sim::prelude::*;
use lightyear::prelude::client::Client;
use lightyear::prelude::{MessageReceiver, MessageSender};

use crate::livery;
use crate::net;
use crate::roster::MAX_LOCAL_PLAYERS;

/// The profiles of the local players, by their place among the local players.
#[derive(Resource)]
pub(super) struct LocalProfiles(pub(super) Vec<LocalProfile>);

pub(super) struct LocalProfile {
    /// Where it is saved; `None` if there is nowhere, or its file didn't load (so it isn't
    /// overwritten).
    path: Option<PathBuf>,
    pub(super) profile: Profile,
}

impl Default for LocalProfiles {
    fn default() -> Self {
        Self(
            (0..MAX_LOCAL_PLAYERS)
                .map(|index| {
                    let Some(path) = profile_path(index) else {
                        warn!("no place for profile {}: it won't be kept", index + 1);
                        return LocalProfile {
                            path: None,
                            profile: Profile::default(),
                        };
                    };
                    match Profile::load(&path) {
                        Ok(mut profile) => {
                            // Quitting a local game mid-match loses what was taken in.
                            profile.forfeit_loadout();
                            LocalProfile {
                                path: Some(path),
                                profile,
                            }
                        }
                        Err(error) => {
                            warn!("{}: {error}; playing without it", path.display());
                            LocalProfile {
                                path: None,
                                profile: Profile::default(),
                            }
                        }
                    }
                })
                .collect(),
        )
    }
}

#[cfg(test)]
impl LocalProfiles {
    /// One player's, which no file keeps.
    pub(super) fn unsaved(profile: Profile) -> Self {
        Self(vec![LocalProfile {
            path: None,
            profile,
        }])
    }
}

impl LocalProfile {
    pub(super) fn save(&self) {
        if let Some(path) = &self.path
            && let Err(error) = self.profile.save(path)
        {
            warn!("{}: {error}", path.display());
        }
    }
}

/// The profile of the player of a game that joined a server, on its client entity, as the
/// server last sent it.
#[derive(Component, Debug, Clone)]
pub(crate) struct ServerProfile(pub(crate) Profile);

pub(super) fn receive_own_profile(
    mut clients: Query<(Entity, &mut MessageReceiver<OwnProfile>), With<Client>>,
    mut commands: Commands,
) {
    for (client, mut receiver) in &mut clients {
        if let Some(OwnProfile(profile)) = receiver.receive().last() {
            commands.entity(client).insert(ServerProfile(profile));
        }
    }
}

/// Reads and changes the profiles of the session's players on this machine.
#[derive(SystemParam)]
pub(crate) struct Profiles<'w, 's> {
    session: Res<'w, net::Session>,
    local: ResMut<'w, LocalProfiles>,
    server_profiles: Query<'w, 's, &'static ServerProfile>,
    senders: Query<'w, 's, &'static mut MessageSender<ProfileRequest>>,
    pub(super) hold_config: Res<'w, HoldConfig>,
    pub(super) modules: Res<'w, ModuleConfig>,
}

impl Profiles<'_, '_> {
    /// The profile of the `player`th local player; once joined there is only the first, and
    /// none until the server sent it.
    pub(crate) fn get(&self, player: usize) -> Option<&Profile> {
        match *self.session {
            net::Session::Local => self.local.0.get(player).map(|local| &local.profile),
            net::Session::Join { client } => {
                let profile = self
                    .server_profiles
                    .get(client)
                    .ok()
                    .map(|server| &server.0);
                profile.filter(|_| player == 0)
            }
        }
    }

    /// What the ship of the `player`th local player is painted in.
    pub(super) fn livery(&self, player: usize) -> Color {
        let color = self.get(player).map(|profile| profile.ship_color);
        livery::paint(color.unwrap_or_default())
    }

    /// Makes `requests` in order: here, saving the profile, or by asking the server.
    pub(super) fn change(
        &mut self,
        player: usize,
        requests: impl IntoIterator<Item = ProfileRequest>,
    ) {
        match *self.session {
            net::Session::Local => {
                let Some(local) = self.local.0.get_mut(player) else {
                    return;
                };
                for request in requests {
                    request.apply(&mut local.profile, &self.hold_config, &self.modules);
                }
                local.save();
            }
            net::Session::Join { client } => {
                if let Ok(mut sender) = self.senders.get_mut(client) {
                    for request in requests {
                        sender.send::<LobbyChannel>(request);
                    }
                }
            }
        }
    }
}
