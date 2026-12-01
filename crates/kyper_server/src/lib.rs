//! The dedicated server: a headless app that runs the matches players join over iroh by its
//! invite code. It has no players of its own.

pub mod key;

use bevy::prelude::*;
use kyper_net::{NetServerPlugin, NetSharedPlugin};
use kyper_sim::prelude::*;

/// The server without a transport: the netcode and the sim. Add a transport (e.g.
/// [`IrohTransportPlugin`](kyper_net::iroh::IrohTransportPlugin)) after it, then
/// [`start_server`](kyper_net::server::start_server).
pub struct ServerPlugin;

impl Plugin for ServerPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins((
            NetServerPlugin,
            NetSharedPlugin {
                role: SimRole::Server,
            },
        ));
    }
}
