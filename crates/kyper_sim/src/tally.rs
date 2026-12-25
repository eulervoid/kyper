//! What each ship did in its match, for the results ([`crate::match_loop::ShipResult`]):
//! the ships it destroyed, the substances it drilled and who destroyed it last.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::guards::GuardShip;
use crate::health::Destroyed;
use crate::ship::Ship;
use crate::substance::Substances;
use crate::transport::{Transport, TransportState};
use crate::{SimSet, is_authoritative};

/// A ship's record over its match, across all its runs. Only the authority keeps it.
#[derive(Component, Debug, Default, Clone, PartialEq)]
pub struct Tally {
    /// Other ships it destroyed (players, AI and Guards), shooting down their transport
    /// with them aboard included.
    pub kills: u32,
    /// Substances its drill took out of rocks, banked or not.
    pub drilled: Substances,
    /// Who destroyed it the last time it was; `None` if nothing has, or it was its own
    /// doing or the arena's (a rock, a mine).
    pub destroyed_by: Option<Killer>,
    /// Runs it flew before the one it is on or flew last: only AI pilots fly another
    /// ([`AiConfig::next_run`](crate::ai::AiConfig::next_run)).
    pub earlier_runs: u32,
}

/// Who destroyed a ship.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Killer {
    /// A player's or an AI ship, by its `Name`.
    Ship(String),
    /// One of the Guards' ships (PLAN §9.4).
    Guards,
}

pub(crate) fn plugin(app: &mut App) {
    app.add_systems(
        FixedUpdate,
        count_kills
            .in_set(SimSet::Destruction)
            // While the destroyed transports and their callers are still what they were.
            .before(crate::transport::breach_containers)
            .before(crate::transport::shoot_down_transports)
            .before(crate::ship_end::destroy_ships)
            .run_if(is_authoritative),
    );
}

/// Credits each destroyed ship, or the caller aboard a destroyed transport, to the ship
/// whose hit destroyed it.
fn count_kills(
    mut destroyed: MessageReader<Destroyed>,
    transports: Query<&Transport>,
    killers: Query<(&Name, Has<GuardShip>), With<Ship>>,
    mut tallies: Query<&mut Tally, With<Ship>>,
) {
    for event in destroyed.read() {
        let victim = match transports.get(event.entity) {
            Ok(transport) => match transport.state {
                TransportState::Berthing { .. } | TransportState::Departing { .. } => {
                    transport.caller
                }
                TransportState::WarpingIn { .. }
                | TransportState::Aborted { .. }
                | TransportState::Waiting { .. }
                | TransportState::Docking { .. }
                | TransportState::Hauling { .. }
                | TransportState::LeavingEmpty { .. } => continue,
            },
            Err(_) => event.entity,
        };
        if !tallies.contains(victim) {
            continue;
        }
        let killer = event
            .source
            .filter(|&source| source != victim)
            .and_then(|source| Some((source, killers.get(source).ok()?)));
        let destroyed_by = killer.map(|(source, (name, guard))| {
            if let Ok(mut tally) = tallies.get_mut(source) {
                tally.kills += 1;
            }
            match guard {
                true => Killer::Guards,
                false => Killer::Ship(name.to_string()),
            }
        });
        if let Ok(mut tally) = tallies.get_mut(victim) {
            tally.destroyed_by = destroyed_by;
        }
    }
}
