//! Minimal HUD (Bevy UI): match clock, hull integrity, cargo, whether the ship is hidden,
//! and respawn countdown. Lives as long as the match.

use avian2d::prelude::Position;
use bevy::prelude::*;
use kyper_sim::{TICK_HZ, prelude::*};

use crate::{GameState, ViewedShip};
use crate::ui::{self, UiFont};

pub fn plugin(app: &mut App) {
    app.add_systems(OnEnter(GameState::Match), spawn_hud)
        .add_systems(Update, update_hud.run_if(in_state(GameState::Match)));
}

#[derive(Component)]
struct HullText;

fn spawn_hud(mut commands: Commands, font: Res<UiFont>) {
    commands.spawn((
        DespawnOnExit(GameState::Match),
        Node {
            position_type: PositionType::Absolute,
            left: px(16),
            bottom: px(12),
            ..default()
        },
        font.text("", ui::BODY, ui::PAPER),
        HullText,
    ));
}

fn update_hud(
    tick: Res<SimTick>,
    running: Option<Res<RunningMatch>>,
    config: Res<TransportConfig>,
    ship: Option<Single<(Entity, &Health, &Cargo, &Banked, &BeaconCharge, Option<&ShipInactive>), With<ViewedShip>>>,
    observers: Query<&Sight, Without<ShipInactive>>,
    transports: Query<(&Transport, &Position)>,
    mut text: Single<&mut Text, With<HullText>>,
) {
    let Some(ship) = ship else { return };
    let (local, health, cargo, banked, charge, inactive) = *ship;
    let secs = |until: u64| until.saturating_sub(tick.0) as f64 / TICK_HZ;
    let transport = transports.iter().next();
    let status = match inactive {
        Some(ShipInactive::Destroyed { respawn_tick: Some(respawn_tick), .. }) => {
            format!("DESTROYED - respawn in {:.1}s", secs(*respawn_tick))
        }
        Some(ShipInactive::Destroyed { respawn_tick: None, .. }) => "DESTROYED - out until the next match".to_string(),
        Some(ShipInactive::Aboard) => {
            let load = match transport.map(|(transport, _)| transport.state) {
                Some(TransportState::Departing { load }) => load,
                Some(TransportState::Inbound | TransportState::Waiting { .. } | TransportState::LeavingEmpty)
                | None => 0,
            };
            format!("ABOARD with {load} - leaving the arena")
        }
        Some(ShipInactive::Extracted { banked, respawn_tick: Some(respawn_tick) }) => {
            format!("EXTRACTED +{banked} - next run in {:.1}s", secs(*respawn_tick))
        }
        Some(ShipInactive::Extracted { banked, respawn_tick: None }) => {
            format!("EXTRACTED +{banked} - out until the next match")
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
    let clock = running.map_or_else(String::new, |running| ui::clock(secs(running.end_tick)));
    let content = format!("T-{clock}   {evac}\n{status}   BANKED {}", banked.units);
    if text.0 != content {
        text.0 = content;
    }
}
