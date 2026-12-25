//! The profiles the base station shows and changes: the local players' own, or, once joined,
//! the player's profile on the server ([`ServerProfile`]), which owns it, so every change is a
//! request the server checks (`ProfileRequest`).

use bevy::{ecs::system::SystemParam, prelude::*};
use kyper_net::protocol::{LobbyChannel, OwnProfile, ProfileRequest};
use kyper_profile::{Profile, StoredProfile, profile_path};
use kyper_sim::prelude::*;
use lightyear::prelude::client::Client;
use lightyear::prelude::{MessageReceiver, MessageSender};

use crate::livery;
use crate::net;
use crate::roster::MAX_LOCAL_PLAYERS;

/// The profiles of the local players, by their place among the local players.
#[derive(Resource)]
pub(super) struct LocalProfiles(pub(super) Vec<StoredProfile>);

impl Default for LocalProfiles {
    fn default() -> Self {
        Self(
            (0..MAX_LOCAL_PLAYERS)
                .map(|index| {
                    let Some(path) = profile_path(index) else {
                        warn!("no place for profile {}: it won't be kept", index + 1);
                        return StoredProfile::unsaved(Profile::default());
                    };
                    let mut stored = StoredProfile::load(path);
                    // Quitting a local game mid-match loses what was taken in.
                    stored.adjust(Profile::forfeit_loadout);
                    stored
                })
                .collect(),
        )
    }
}

#[cfg(test)]
impl LocalProfiles {
    /// One player's, which no file keeps.
    pub(super) fn unsaved(profile: Profile) -> Self {
        Self(vec![StoredProfile::unsaved(profile)])
    }
}

/// The profile of the player of a game that joined a server, on its client entity, as the
/// server last sent it.
#[derive(Component, Debug, Clone)]
pub(crate) struct ServerProfile(pub(crate) OwnProfile);

pub(super) fn receive_own_profile(
    mut clients: Query<(Entity, &mut MessageReceiver<OwnProfile>), With<Client>>,
    mut commands: Commands,
) {
    for (client, mut receiver) in &mut clients {
        if let Some(profile) = receiver.receive().last() {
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
            net::Session::Local => self.local.0.get(player).map(StoredProfile::profile),
            net::Session::Join { client } => self.on_server(client, player).map(|own| &own.profile),
        }
    }

    /// The profile the server sent this game, whose only player there is the first.
    fn on_server(&self, client: Entity, player: usize) -> Option<&OwnProfile> {
        let server_profile = self.server_profiles.get(client).ok();
        server_profile
            .map(|server| &server.0)
            .filter(|_| player == 0)
    }

    /// Tells the `player`th local player that their earlier profile couldn't be read, and where
    /// it is; `None` if there is nothing to tell.
    pub(super) fn unreadable_notice(&self, player: usize) -> Option<String> {
        let place = match *self.session {
            net::Session::Local => {
                let file = self.local.0.get(player)?.unreadable_file()?;
                format!("IS KEPT IN {}", file.display())
            }
            net::Session::Join { client } => {
                let own = self.on_server(client, player)?;
                let file = own.unreadable_file.as_ref()?;
                format!("IS KEPT ON THE SERVER AS {file}")
            }
        };
        Some(format!(
            "YOUR PROFILE COULDN'T BE READ, SO THIS IS A NEW ONE. THE OLD ONE {place}"
        ))
    }

    /// What the ship of the `player`th local player is painted in.
    pub(crate) fn livery(&self, player: usize) -> Color {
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
                local.change(|profile| {
                    for request in requests {
                        request.apply(profile, &self.hold_config, &self.modules);
                    }
                });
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

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    #[test]
    fn a_player_hears_where_their_unreadable_profile_is() {
        let path = std::env::temp_dir().join(format!("kyper-notice-{}.ron", std::process::id()));
        std::fs::write(&path, "not a profile").unwrap();
        let mut world = World::new();
        world.insert_resource(LocalProfiles(vec![
            StoredProfile::load(path.clone()),
            StoredProfile::unsaved(Profile::default()),
        ]));
        std::fs::remove_file(&path).unwrap();
        world.init_resource::<net::Session>();
        world.init_resource::<HoldConfig>();
        world.init_resource::<ModuleConfig>();
        let notices = |world: &mut World| {
            let notices = |profiles: Profiles| [0, 1].map(|n| profiles.unreadable_notice(n));
            world.run_system_once(notices).unwrap()
        };
        let [first, second] = notices(&mut world);
        assert!(first.unwrap().contains(&path.display().to_string()));
        assert_eq!(second, None);

        // On a server it is about the profile there.
        let client = world.spawn_empty().id();
        world.insert_resource(net::Session::Join { client });
        assert_eq!(notices(&mut world), [None, None], "nothing sent yet");
        world.entity_mut(client).insert(ServerProfile(OwnProfile {
            profile: Profile::default(),
            unreadable_file: Some("iroh-1.broken-1.ron".into()),
        }));
        let [first, second] = notices(&mut world);
        assert!(
            first
                .unwrap()
                .ends_with("ON THE SERVER AS iroh-1.broken-1.ron")
        );
        assert_eq!(second, None);
    }
}
