//! How the client notices that something happened, to show and play it once (PLAN §2.2).

use bevy::prelude::*;
use lightyear::prelude::ConfirmedHistory;

/// The state to detect events from: the server's last word on `predicted` where the client
/// predicts it (on a network client), as a rollback can take a predicted change back and
/// make it again; else the state itself. `None` until the server's first word arrives.
pub fn confirmed_state<'a, C: Component>(
    predicted: &'a C,
    confirmed: Option<&'a ConfirmedHistory<C>>,
) -> Option<&'a C> {
    match confirmed {
        Some(confirmed) => confirmed.newest_present().map(|(_, state)| state),
        None => Some(predicted),
    }
}
