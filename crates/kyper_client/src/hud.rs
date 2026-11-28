//! Minimal HUD (Bevy UI): hull integrity, cargo and respawn countdown.

use bevy::prelude::*;
use kyper_sim::{TICK_HZ, prelude::*};

use crate::LocalShip;

pub fn plugin(app: &mut App) {
    app.add_systems(Startup, spawn_hud)
        .add_systems(Update, update_hud);
}

#[derive(Component)]
struct HullText;

fn spawn_hud(mut commands: Commands) {
    commands.spawn((
        Node {
            position_type: PositionType::Absolute,
            left: px(16),
            bottom: px(12),
            ..default()
        },
        Text::new(""),
        TextFont::from_font_size(18.0),
        TextColor(Color::srgb(0.7, 0.9, 1.0)),
        HullText,
    ));
}

fn update_hud(
    tick: Res<SimTick>,
    ship: Option<Single<(&Health, &Cargo, &Banked, Option<&ShipInactive>), With<LocalShip>>>,
    holes: Query<&BlackHole>,
    mut text: Single<&mut Text, With<HullText>>,
) {
    let Some(ship) = ship else { return };
    let (health, cargo, banked, inactive) = *ship;
    let status = match inactive {
        Some(inactive) => {
            let secs = inactive.respawn_tick.saturating_sub(tick.0) as f64 / TICK_HZ;
            match inactive.reason {
                InactiveReason::Destroyed { .. } => format!("DESTROYED - respawn in {secs:.1}s"),
                InactiveReason::Extracted { banked } => {
                    format!("EXTRACTED +{banked} - next run in {secs:.1}s")
                }
            }
        }
        None => format!(
            "HULL {:>3.0}%   CARGO {}/{}",
            health.fraction() * 100.0,
            cargo.units,
            cargo.capacity
        ),
    };
    let secs = |ticks: u64| ticks.saturating_sub(tick.0) as f64 / TICK_HZ;
    let open = holes
        .iter()
        .filter_map(|hole| match hole.state {
            BlackHoleState::Open { closes_tick } => Some(closes_tick),
            BlackHoleState::Closed { .. } => None,
        })
        .max();
    let evac = match open {
        Some(closes_tick) => format!("EVAC OPEN - closes in {:.0}s", secs(closes_tick)),
        None => {
            let next = holes.iter().filter_map(|hole| match hole.state {
                BlackHoleState::Closed { opens_tick } => Some(opens_tick),
                BlackHoleState::Open { .. } => None,
            });
            match next.min() {
                Some(opens_tick) => format!("EVAC CLOSED - opens in {:.0}s", secs(opens_tick)),
                None => String::new(),
            }
        }
    };
    let content = format!("{evac}\n{status}   BANKED {}", banked.units);
    if text.0 != content {
        text.0 = content;
    }
}
