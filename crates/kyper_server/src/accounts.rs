//! Each player's [`AccountId`], resolved once, when they connect: their link gets an
//! [`Account`], and everything after that (seats, profiles) goes by it. Today the account is
//! the iroh key the player joins with; a Steam build would check their auth ticket here
//! instead.
//!
//! One account plays once at a time: a second link with an account that is already
//! connected is turned away, since two sessions would settle one profile twice.

use bevy::prelude::*;
use kyper_net::account::AccountId;
use kyper_net::iroh::RemoteEndpointId;
use kyper_net::server::turn_away;
use kyper_net::shared::TurnedAway;
use lightyear::prelude::server::ClientOf;
use lightyear::prelude::*;

pub(crate) fn plugin(app: &mut App) {
    app.add_observer(resolve_account);
}

/// The account of the player linked through this entity.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Account(pub AccountId);

/// A player connected: their link gets their account, unless it is already playing.
fn resolve_account(
    trigger: On<Add<Connected>>,
    clients: Query<&RemoteEndpointId, With<ClientOf>>,
    accounts: Query<&Account, (With<ClientOf>, With<Connected>)>,
    mut commands: Commands,
) {
    let Ok(endpoint) = clients.get(trigger.entity) else {
        return;
    };
    let account = AccountId::Iroh(endpoint.0);
    if accounts.iter().any(|playing| playing.0 == account) {
        info!("{account} is already playing; turned away");
        turn_away(&mut commands, trigger.entity, TurnedAway::AlreadyPlaying);
        return;
    }
    commands.entity(trigger.entity).insert(Account(account));
}
