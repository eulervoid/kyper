//! Docking on the client (`docs/PLAN.md` §6.5): what to do next to get aboard, and why a
//! press of the attach button did nothing.
//!
//! Presentation only: the sim's [`TransportState`] and [`dock_spot`] say what happens.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::button_labels::ButtonLabels;
use crate::camera::{PlayerView, ViewUi};
use crate::hud::{HudNotice, HudPrompts};
use crate::input::{ATTACH_BUTTON, ATTACH_KEY, AttachPressed, ControlledShip};
use crate::render::evac_color;
use crate::roster::InputDevice;
use crate::ui::{self, UiFont, colors};

pub fn plugin(app: &mut App) {
    app.add_systems(
        OnEnter(GameState::Match),
        spawn_prompts.after(crate::hud::spawn_huds),
    )
    .add_systems(
        Update,
        (update_prompts, tell_broken_off).run_if(in_state(GameState::Match)),
    );
}

/// What to say about a press of the attach button by a ship whose beam is on a transport it
/// can't dock with. `None` if its beam is on no transport.
pub fn refusal_text(refusal: DockRefusal) -> Option<&'static str> {
    match refusal {
        DockRefusal::NoTransportOnBeam => None,
        DockRefusal::NotTheCaller => Some("NOT YOUR TRANSPORT"),
        DockRefusal::NotWaiting => Some("IT TAKES NOBODY IN NOW"),
        DockRefusal::NotTheStern => Some("BEAM ITS REAR END TO DOCK"),
    }
}

#[derive(Component)]
struct DockingPrompt;

/// One prompt per view, in its HUD's prompt slot.
fn spawn_prompts(
    mut commands: Commands,
    font: Res<UiFont>,
    slots: Query<Entity, With<HudPrompts>>,
) {
    for slot in &slots {
        commands.spawn((
            DockingPrompt,
            font.text("", ui::TEXT_SIZE, evac_color(true)),
            ChildOf(slot),
        ));
    }
}

/// While the view's ship's transport waits for it or takes it in: the next step.
fn update_prompts(
    config: Res<TransportConfig>,
    labels: ButtonLabels,
    views: Query<&PlayerView>,
    controllers: Query<(&InputDevice, &ControlledShip)>,
    ships: Query<(&TractorBeam, &Clamp), Without<ShipInactive>>,
    transports: Query<&Transport>,
    mut prompts: Query<(&mut Text, &ViewUi), With<DockingPrompt>>,
) {
    for (mut text, camera) in &mut prompts {
        let content = views
            .get(camera.0)
            .ok()
            .and_then(|view| {
                let (beam, clamp) = ships.get(view.ship).ok()?;
                let transport = transports.iter().find(|transport| {
                    transport.caller == view.ship && transport.is_coming_for_caller()
                })?;
                let button = controllers
                    .iter()
                    .find(|(_, controlled)| controlled.0 == view.ship)
                    .map_or(ATTACH_KEY, |(device, _)| {
                        labels.label(*device, ATTACH_KEY, ATTACH_BUTTON)
                    });
                match transport.state {
                    TransportState::Waiting { .. } => {
                        if *clamp != Clamp::Open {
                            return Some(format!(
                                "TRANSPORT WAITS / {button} TO LET GO OF THE ROCK"
                            ));
                        }
                        let spot = dock_spot(&config, view.ship, beam, |target| {
                            transports.get(target).ok()
                        });
                        Some(match spot {
                            Ok(_) => format!("{button} TO DOCK"),
                            Err(DockRefusal::NotTheStern) => {
                                "NOT THERE / BEAM ITS REAR END".to_string()
                            }
                            Err(
                                DockRefusal::NoTransportOnBeam
                                | DockRefusal::NotTheCaller
                                | DockRefusal::NotWaiting,
                            ) => format!("BEAM YOUR TRANSPORT'S REAR END, THEN {button}"),
                        })
                    }
                    TransportState::Docking {
                        stage: DockingStage::ReelingIn { .. },
                        ..
                    } => Some(format!("REELING IN / {button} TO LET GO")),
                    TransportState::Docking {
                        stage: DockingStage::Gripping { .. },
                        ..
                    } => Some(format!("ARMS CLOSING / {button} TO LET GO")),
                    TransportState::WarpingIn { .. }
                    | TransportState::Aborted { .. }
                    | TransportState::Loading { .. }
                    | TransportState::Berthing { .. }
                    | TransportState::Departing { .. }
                    | TransportState::Hauling { .. }
                    | TransportState::LeavingEmpty { .. } => None,
                }
            })
            .unwrap_or_default();
        if text.0 != content {
            text.0 = content;
        }
    }
}

/// A press of the attach button breaks docking off within this time (s), if it does.
const PRESS_MEMORY_SECS: f32 = 0.5;

/// Says so when docking breaks off without a press of the player's own: the beam snapped, or
/// the way in is blocked.
fn tell_broken_off(
    time: Res<Time>,
    mut presses: MessageReader<AttachPressed>,
    mut notices: MessageWriter<HudNotice>,
    views: Query<&PlayerView>,
    active_ships: Query<(), (With<Ship>, Without<ShipInactive>)>,
    transports: Query<&Transport>,
    mut pressed_secs: Local<bevy::ecs::entity::EntityHashMap<f32>>,
    mut docking: Local<bevy::ecs::entity::EntityHashSet>,
) {
    let now = time.elapsed_secs();
    for press in presses.read() {
        pressed_secs.insert(press.ship, now);
    }
    for ship in views.iter().map(|view| view.ship) {
        let own = |matches: fn(TransportState) -> bool| {
            transports
                .iter()
                .any(|transport| transport.caller == ship && matches(transport.state))
        };
        if own(|state| matches!(state, TransportState::Docking { .. })) {
            docking.insert(ship);
            continue;
        }
        if !docking.remove(&ship) || own(TransportState::carries_caller) {
            continue;
        }
        let let_go = pressed_secs
            .get(&ship)
            .is_some_and(|pressed| now - pressed < PRESS_MEMORY_SECS);
        if !let_go && active_ships.contains(ship) {
            notices.write(HudNotice {
                ship,
                text: "DOCKING BROKEN OFF".to_string(),
                color: colors::REFUSAL,
            });
        }
    }
}
