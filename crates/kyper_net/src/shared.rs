//! Setup shared by server and client: protocol, physics integration, sim glue.

use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::time::Duration;

use bevy::prelude::*;
use kyper_sim::{TICK_HZ, prelude::*};
use lightyear::avian2d::plugin::LightyearAvianPlugin;
use lightyear::prelude::input::native::ActionState;
use lightyear::prelude::*;

use crate::protocol::ProtocolPlugin;

/// The server's port when started on its own; `report` picks a free one.
pub const DEFAULT_SERVER_PORT: u16 = 5888;
pub const PROTOCOL_ID: u64 = 0x6b_7970_6572;
/// Dev-only key. A real deployment must generate and keep this secret.
pub const PRIVATE_KEY: [u8; 32] = [0; 32];

/// The server's address for clients on the same machine.
pub fn server_addr(port: u16) -> SocketAddr {
    SocketAddr::new(Ipv4Addr::LOCALHOST.into(), port)
}

/// A port no other socket is bound to right now.
pub fn free_port() -> u16 {
    let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).expect("bind a free UDP port");
    socket.local_addr().expect("local address").port()
}

/// Exits with a clear message if `port` is taken, e.g. by a spike run of another agent.
pub fn ensure_port_free(port: u16) {
    if let Err(error) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)) {
        eprintln!("UDP port {port} is in use ({error}); is another kyper_net server running?");
        std::process::exit(1);
    }
}

/// The transports the spike can run over.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TransportKind {
    Udp,
    Iroh(crate::iroh::IrohNetwork),
}

/// How the server accepts clients.
#[derive(Clone, Copy, Debug)]
pub enum ServerTransport {
    /// UDP with netcode's token handshake, for local play and tests.
    Udp { port: u16 },
    /// iroh, for play across networks: clients join with the printed invite code.
    Iroh,
}

/// How a client reaches the server.
#[derive(Clone, Copy, Debug)]
pub enum ClientTransport {
    /// The server's UDP port on this machine.
    Udp { port: u16 },
    /// The host's iroh endpoint ID, i.e. its invite code, and the paths to try.
    Iroh {
        host: aeronet_iroh::iroh::EndpointId,
        network: crate::iroh::IrohNetwork,
    },
}

pub fn tick_duration() -> Duration {
    Duration::from_secs_f64(1.0 / TICK_HZ)
}

/// Add after `ClientPlugins`/`ServerPlugins`.
pub struct NetSharedPlugin {
    pub role: SimRole,
}

impl Plugin for NetSharedPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(ProtocolPlugin)
            .add_plugins(LightyearAvianPlugin::default())
            .add_plugins(SimPlugin { role: self.role })
            // The spike plays one endless match on a fixed world.
            .insert_resource(MatchSettings {
                ai_count: 0,
                duration: Duration::MAX,
                seed: Some(PROTOCOL_ID),
                ..default()
            })
            .add_systems(Startup, |mut next: ResMut<NextState<MatchState>>| next.set(MatchState::Running))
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
