//! Accounts: who a player is, across links and runs. A server keys what it keeps of a player
//! (their profile) by their account, never by the transport's IDs.

use std::fmt;

use crate::iroh::EndpointId;

/// A player's account. Today the iroh key the game joins with; a Steam build adds the
/// player's SteamID, so a profile follows them across machines.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AccountId {
    /// The link's endpoint ID ([`RemoteEndpointId`](crate::iroh::RemoteEndpointId)): the key
    /// in the game's `identity.key`.
    Iroh(EndpointId),
}

/// The kind, then the ID (`iroh-<endpoint id>`), so IDs of different kinds can't collide.
impl fmt::Display for AccountId {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        match self {
            AccountId::Iroh(endpoint) => write!(formatter, "iroh-{endpoint}"),
        }
    }
}
