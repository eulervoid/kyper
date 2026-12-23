//! Tracks on the client (`docs/PLAN.md` §7.6): a ship one of the player's probes pinged is
//! tracked for a while, and its [`ContactKind::Tracked`] contact follows it wherever it
//! goes. When a track starts, the view says so in the HUD's notice area (`HudNotice`),
//! with how far off the ship is, and a chirp plays ([`TrackStarted`]); `render` draws a
//! pointer at the view's edge towards each tracked ship, and a mark round it in view.

use std::collections::HashMap;

use bevy::prelude::*;
use kyper_net::contacts::{KnownContacts, ServerContact};
use kyper_sim::prelude::*;

use crate::GameState;
use crate::camera::PlayerView;
use crate::hud::HudNotice;
use crate::render::PROBE_COLOR;
use crate::units;

/// Tracks are drawn in the probe's pink, apart from the transports' orange and red.
pub const TRACK_COLOR: Color = PROBE_COLOR;

/// A tracked contact is renewed every tick; one older than this (ticks) is no longer
/// tracked, just remembered.
const TRACK_FRESH_TICKS: u64 = 8;
/// A ship tracked again within this long (s) of its last track is no news.
const RETRACK_QUIET_SECS: f32 = 1.5;

pub fn plugin(app: &mut App) {
    app.add_message::<TrackStarted>()
        .add_systems(Update, notice_new_tracks.run_if(in_state(GameState::Match)));
}

/// Whether `contact` is a ship its observer tracks right now.
pub fn is_tracked(contact: &ServerContact, tick: u64) -> bool {
    contact.kind == ContactKind::Tracked && tick.saturating_sub(contact.tick) <= TRACK_FRESH_TICKS
}

/// A local ship started tracking another one.
#[derive(Message, Debug, Clone, Copy)]
pub struct TrackStarted {
    /// Where the local ship is.
    pub observer_position: Vec2,
}

/// Finds the tracks each view's ship started this frame: sends [`TrackStarted`] and a
/// notice.
fn notice_new_tracks(
    time: Res<Time>,
    tick: Res<SimTick>,
    views: Query<&PlayerView>,
    ships: Query<&Transform>,
    known_contacts: KnownContacts,
    mut last_tracked: Local<HashMap<(Entity, Entity), f32>>,
    mut started: MessageWriter<TrackStarted>,
    mut notices: MessageWriter<HudNotice>,
) {
    let now = time.elapsed_secs();
    for view in &views {
        let Ok(transform) = ships.get(view.ship) else {
            continue;
        };
        let here = transform.translation.truncate();
        let tracked: Vec<ServerContact> = known_contacts
            .of(view.ship)
            .into_iter()
            .filter(|contact| is_tracked(contact, tick.0))
            .collect();
        let new: Vec<&ServerContact> = tracked
            .iter()
            .filter(|contact| {
                let last = last_tracked.insert((view.ship, contact.ship), now);
                last.is_none_or(|last| now - last > RETRACK_QUIET_SECS)
            })
            .collect();
        let Some(nearest) = new
            .iter()
            .map(|contact| contact.position.distance(here))
            .min_by(f32::total_cmp)
        else {
            continue;
        };
        started.write(TrackStarted {
            observer_position: here,
        });
        let nearest = units::length(nearest);
        let text = match new.len() {
            1 => format!("PROBE FOUND A SHIP / {nearest}"),
            count => format!("PROBE FOUND {count} SHIPS / NEAREST {nearest}"),
        };
        notices.write(HudNotice {
            ship: view.ship,
            text,
            color: TRACK_COLOR,
        });
    }
    last_tracked.retain(|_, last| now - *last <= RETRACK_QUIET_SECS);
}
