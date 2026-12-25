//! Networking over lightyear: the protocol, the server and client plugins, and the transports
//! (iroh by invite code for real play, UDP for local tests).
//!
//! The `kyper_net` binary is the milestone 5 netcode spike on top of this library.

pub mod account;
pub mod client;
pub mod contacts;
mod correction;
pub mod drift;
pub mod finds;
pub mod interest;
pub mod iroh;
pub mod protocol;
pub mod server;
pub mod shared;
mod shots;
#[cfg(test)]
mod test_session;

pub use client::NetClientPlugin;
pub use server::NetServerPlugin;
pub use shared::{ClientTransport, NetSharedPlugin, ServerTransport};
