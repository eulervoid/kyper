//! The dedicated server: a headless app that runs the matches players join over iroh by its
//! invite code. It has no players of its own.

pub mod key;
pub mod lobby;

use bevy::prelude::*;
use kyper_net::{NetServerPlugin, NetSharedPlugin};
use kyper_sim::prelude::*;

use crate::lobby::Seats;

/// The server without a transport: the netcode, the sim and the [`lobby`] with `seats`. Add
/// a transport (e.g. [`IrohTransportPlugin`](kyper_net::iroh::IrohTransportPlugin)) after
/// it, then [`start_server`](kyper_net::server::start_server). The match settings are the
/// app's `MatchSettings`, but for the AI count, which follows the seats.
pub struct ServerPlugin {
    pub seats: Seats,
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
        .add_plugins(lobby::plugin);
    }
}
