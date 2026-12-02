//! The dedicated server: a headless app that runs the matches players join over iroh by its
//! invite code. It has no players of its own.

pub mod accounts;
pub mod key;
pub mod lobby;
pub mod profiles;

use std::path::PathBuf;

use bevy::prelude::*;
use kyper_net::{NetServerPlugin, NetSharedPlugin};
use kyper_sim::prelude::*;

use crate::lobby::Seats;
use crate::profiles::Profiles;

/// The server without a transport: the netcode, the sim, the [`lobby`] with `seats` and the
/// players' [`profiles`] in `profile_dir`. Add
/// a transport (e.g. [`IrohTransportPlugin`](kyper_net::iroh::IrohTransportPlugin)) after
/// it, then [`start_server`](kyper_net::server::start_server). The match settings are the
/// app's `MatchSettings`, but for the AI count, which follows the seats.
pub struct ServerPlugin {
    pub seats: Seats,
    pub profile_dir: PathBuf,
}

impl Plugin for ServerPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            NetServerPlugin,
            NetSharedPlugin {
                role: SimRole::Server,
            },
        ))
        .insert_resource(self.seats.clone())
        .insert_resource(Profiles::new(self.profile_dir.clone()))
        .add_plugins((accounts::plugin, lobby::plugin, profiles::plugin));
    }
}
