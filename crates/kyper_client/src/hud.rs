//! Minimal HUD (Bevy UI): hull integrity, cargo, whether the ship is hidden, and respawn
//! countdown.

use avian2d::prelude::Position;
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
    config: Res<TransportConfig>,
    ship: Option<Single<(Entity, &Health, &Cargo, &Banked, &BeaconCharge, Option<&ShipInactive>), With<LocalShip>>>,
    observers: Query<&Sight, Without<ShipInactive>>,
    transports: Query<(&Transport, &Position)>,
    mut text: Single<&mut Text, With<HullText>>,
) {
    let Some(ship) = ship else { return };
    let (local, health, cargo, banked, charge, inactive) = *ship;
    let secs = |until: u64| until.saturating_sub(tick.0) as f64 / TICK_HZ;
    let transport = transports.iter().next();
    let status = match inactive {
        Some(ShipInactive::Destroyed { respawn_tick, .. }) => {
            format!("DESTROYED - respawn in {:.1}s", secs(*respawn_tick))
        }
        Some(ShipInactive::Aboard) => {
            let load = match transport.map(|(transport, _)| transport.state) {
                Some(TransportState::Departing { load }) => load,
                Some(TransportState::Inbound | TransportState::Waiting { .. } | TransportState::LeavingEmpty)
                | None => 0,
            };
            format!("ABOARD with {load} - leaving the arena")
        }
        Some(ShipInactive::Extracted { banked, respawn_tick }) => {
            format!("EXTRACTED +{banked} - next run in {:.1}s", secs(*respawn_tick))
        }
        None => {
            // From the sim's visibility, not the lighting: hidden means no other ship sees us.
            let seen = observers.iter().any(|sight| sight.visible.contains(&local));
            format!(
                "HULL {:>3.0}%   CARGO {}/{}   {}",
                health.fraction() * 100.0,
                cargo.units,
                cargo.capacity,
                if seen { "SEEN" } else { "HIDDEN" }
            )
        }
    };
    let evac = match transport {
        None if charge.held_ticks > 0 => format!(
            "CALLING EVAC {:.0}%",
            charge.held_ticks as f32 / config.beacon_hold_ticks as f32 * 100.0
        ),
        None => "EVAC READY - hold X to call".to_string(),
        Some((transport, position)) if transport.caller == local => match transport.state {
            TransportState::Inbound => {
                format!("EVAC INBOUND - {:.0} m out", position.distance(transport.beacon))
            }
            TransportState::Waiting { departs_tick } => {
                format!("EVAC WAITING - departs in {:.0}s", secs(departs_tick))
            }
            TransportState::Departing { .. } => "EVAC DEPARTING".to_string(),
            TransportState::LeavingEmpty => "EVAC MISSED".to_string(),
        },
        Some((transport, _)) => match transport.state {
            TransportState::Inbound => "ENEMY EVAC INBOUND".to_string(),
            TransportState::Waiting { .. } => "ENEMY EVAC LANDED - it's vulnerable".to_string(),
            TransportState::Departing { load } => format!("ENEMY EVAC DEPARTING with {load}"),
            TransportState::LeavingEmpty => "ENEMY EVAC LEAVING".to_string(),
        },
    };
    let content = format!("{evac}\n{status}   BANKED {}", banked.units);
    if text.0 != content {
        text.0 = content;
    }
}
