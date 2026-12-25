//! Setup shared by server and client: protocol, physics integration, sim glue, transports.

use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use bevy::prelude::*;
use kyper_sim::{TICK_HZ, prelude::*};
use lightyear::avian2d::plugin::LightyearAvianPlugin;
use lightyear::prelude::input::native::ActionState;
use lightyear::prelude::*;

use crate::protocol::ProtocolPlugin;

/// The server's UDP port unless one is given.
pub const DEFAULT_SERVER_PORT: u16 = 5888;
/// The version of the protocol this build speaks. Only builds with the same one connect: types go
/// over the wire by position and variant index, so another version could misread them.
/// `build.rs` computes it from the sources, so it changes by itself.
pub const PROTOCOL_VERSION: u64 = match u64::from_str_radix(env!("KYPER_PROTOCOL_VERSION"), 16) {
    Ok(version) => version,
    Err(_) => panic!("build.rs writes the version in hexadecimal"),
};
/// Dev-only key. A real deployment must generate and keep this secret.
pub const PRIVATE_KEY: [u8; 32] = [0; 32];

/// The server's address for clients on the same machine.
pub fn server_addr(port: u16) -> SocketAddr {
    SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port)
}

/// How the server accepts clients.
// Built once per server: the size of the key doesn't matter.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum ServerTransport {
    /// UDP with netcode's token handshake, for local play and tests.
    Udp { port: u16 },
    /// iroh, for play across networks: clients join with the printed invite code, the public
    /// half of `secret_key`.
    Iroh { secret_key: crate::iroh::SecretKey },
}

/// How a client reaches the server.
#[derive(Clone, Debug)]
#[expect(
    clippy::large_enum_variant,
    reason = "made once per join; the iroh key is the large one"
)]
pub enum ClientTransport {
    /// The server's UDP port on this machine, and the netcode client ID to connect with
    /// (each client on a server needs its own).
    Udp { port: u16, client_id: u64 },
    /// The server's iroh endpoint ID, i.e. its invite code, the paths to try, and the key the
    /// client joins with: the server knows the player by its public key (see
    /// [`RemoteEndpointId`](crate::iroh::RemoteEndpointId)).
    Iroh {
        host: aeronet_iroh::iroh::EndpointId,
        network: crate::iroh::IrohNetwork,
        secret_key: aeronet_iroh::iroh::SecretKey,
    },
}

/// Why the server closed a player's link. It travels as the connection's close reason, so the
/// player can tell being turned away from the server stopping.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ServerUnlinkReason {
    TurnedAway(TurnedAway),
    ServerStopped,
}

/// Why the server didn't let a player in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TurnedAway {
    /// Their account is already playing on it.
    AlreadyPlaying,
    /// Every seat is taken.
    ServerFull,
}

impl ServerUnlinkReason {
    const ALL: [Self; 3] = [
        Self::TurnedAway(TurnedAway::AlreadyPlaying),
        Self::TurnedAway(TurnedAway::ServerFull),
        Self::ServerStopped,
    ];

    /// The reason a peer's close text stands for. The transport puts words of its own before
    /// ours ("User requested: ...").
    pub(crate) fn from_close_text(text: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|reason| text.ends_with(reason.text()))
    }

    fn text(self) -> &'static str {
        match self {
            Self::TurnedAway(TurnedAway::AlreadyPlaying) => "already playing on this server",
            Self::TurnedAway(TurnedAway::ServerFull) => "the server is full",
            Self::ServerStopped => "the server stopped",
        }
    }

    pub fn unlink_reason(self) -> UnlinkReason {
        UnlinkReason::UserRequested(Some(self.text().into()))
    }
}

pub fn tick_duration() -> Duration {
    Duration::from_secs_f64(1.0 / TICK_HZ)
}

/// The protocol and the sim on lightyear's timeline. Add it after `NetServerPlugin`,
/// `NetClientPlugin` or both. The app sets up the match itself (`MatchSettings`,
/// `MatchState`), the same way on both sides.
///
/// `role` is the role the app starts in. An app with both plugins can switch between
/// `SimRole::Server` and `SimRole::Client` by setting the resource before it hosts or joins.
pub struct NetSharedPlugin {
    pub role: SimRole,
}

impl Plugin for NetSharedPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ProtocolPlugin)
            // `ProtocolPlugin` registers the physics state itself, in fixed point.
            .add_plugins(LightyearAvianPlugin {
                register_physics_components: false,
                ..default()
            })
            .add_plugins(SimPlugin { role: self.role })
            .add_systems(
                FixedUpdate,
                (sync_sim_tick, apply_network_inputs).before(SimSet::Input),
            );
    }
}

/// Drive `SimTick` from lightyear's timeline so it rewinds correctly during rollback.
/// Lightyear ticks are u32 and wrap; unwrap them relative to the previous value.
fn sync_sim_tick(timeline: Res<LocalTimeline>, mut tick: ResMut<SimTick>) {
    let raw = timeline.tick().0;
    let delta = raw.wrapping_sub(tick.0 as u32) as i32 as i64;
    tick.0 = (tick.0 as i64 + delta).max(0) as u64;
}

/// Lightyear restores `ActionState<ShipInput>` for each (re)simulated tick; the sim reads
/// the plain `ShipInput` component.
fn apply_network_inputs(mut ships: Query<(&ActionState<ShipInput>, &mut ShipInput)>) {
    for (action, mut input) in &mut ships {
        input.set_if_neq(action.0);
    }
}
