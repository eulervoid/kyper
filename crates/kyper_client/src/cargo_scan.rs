//! News of cargo scans (PLAN §4): when a scan by a local ship's scanner bow is done, and when
//! a local ship was scanned itself, of which its pilot gets a notice. `crate::audio` plays both;
//! what a scan found shows in `crate::hud`.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::hud::HudNotice;
use crate::ui::colors;
use crate::{GameState, LocalShip};

pub fn plugin(app: &mut App) {
    app.add_message::<ScanNews>().add_systems(
        Update,
        (tell_of_finished_scans, warn_of_scans).run_if(in_state(GameState::Match)),
    );
}

#[derive(Message, Debug, Clone, Copy)]
pub enum ScanNews {
    /// The scanner of the local ship at `at` found out what it was after.
    Finished { at: Vec2 },
    /// The cargo of the local ship at `at` was scanned.
    Scanned { at: Vec2 },
}

fn tell_of_finished_scans(
    ships: Query<(&CargoScan, &Transform), (With<LocalShip>, Changed<CargoScan>)>,
    mut news: MessageWriter<ScanNews>,
) {
    for (scan, transform) in &ships {
        match scan {
            CargoScan::Done { .. } => {
                let at = transform.translation.truncate();
                news.write(ScanNews::Finished { at });
            }
            CargoScan::Idle | CargoScan::Scanning { .. } => {}
        }
    }
}

fn warn_of_scans(
    ships: Query<(Entity, &LastScanned, &Transform), (With<LocalShip>, Changed<LastScanned>)>,
    mut news: MessageWriter<ScanNews>,
    mut notices: MessageWriter<HudNotice>,
) {
    for (ship, scanned, transform) in &ships {
        if scanned.0.is_none() {
            continue;
        }
        news.write(ScanNews::Scanned {
            at: transform.translation.truncate(),
        });
        notices.write(HudNotice {
            ship,
            text: "YOUR CARGO WAS SCANNED".into(),
            color: colors::HUD_HIGHLIGHT,
        });
    }
}
