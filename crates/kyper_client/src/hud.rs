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
    ship: Option<Single<(&Health, &Cargo, Option<&ShipDestroyed>), With<LocalShip>>>,
    mut text: Single<&mut Text, With<HullText>>,
) {
    let Some(ship) = ship else { return };
    let (health, cargo, destroyed) = *ship;
    let content = match destroyed {
        Some(d) => {
            let secs = d.respawn_tick.saturating_sub(tick.0) as f64 / TICK_HZ;
            format!("DESTROYED - respawn in {secs:.1}s")
        }
        None => format!(
            "HULL {:>3.0}%   CARGO {}/{}",
            health.fraction() * 100.0,
            cargo.units,
            cargo.capacity
        ),
    };
    if text.0 != content {
        text.0 = content;
    }
}
