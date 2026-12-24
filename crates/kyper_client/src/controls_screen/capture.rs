//! Waiting for the input that an action of the controls screen gets.
//!
//! The press that assigns does nothing else: from the moment the screen waits until what was
//! pressed is let go, the menus and the takeover of devices don't listen
//! ([`captures_input`]), and the mouse is kept off the screen by its shield.

use bevy::input::keyboard::KeyboardInput;
use bevy::prelude::*;

use super::{ControlsPage, ControlsScreen, OpenControls, controller_of, listing};
use crate::bindings::{AssignError, BoundInput, SavedControls, ShipAction};
use crate::button_labels::ButtonLayouts;
use crate::match_menu::{MENU_BUTTON, MENU_KEY};
use crate::prompt::{PromptText, prompt};

/// How long the screen waits for a press.
pub const WAIT_SECS: f32 = 6.0;

/// What the screen does with the next press.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub enum Capture {
    /// It works the menu.
    #[default]
    Off,
    /// `action` gets it, if it comes within `secs_left`.
    Waiting { action: ShipAction, secs_left: f32 },
    /// It came, and has to be let go before anything counts again.
    Spent(Press),
}

/// What was pressed, on which device.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Press {
    Key(KeyCode),
    Mouse(MouseButton),
    Pad(Entity, GamepadButton),
}

impl Press {
    fn input(self) -> BoundInput {
        match self {
            Press::Key(key) => BoundInput::Key(key),
            Press::Mouse(button) => BoundInput::Mouse(button),
            Press::Pad(_, button) => BoundInput::Pad(button),
        }
    }
}

/// Whether a press now is for the controls screen alone.
pub fn captures_input(screen: Option<Res<ControlsScreen>>) -> bool {
    screen.is_some_and(|screen| match &*screen {
        ControlsScreen::Closed => false,
        ControlsScreen::Open(open) => open.capture != Capture::Off,
    })
}

pub(super) fn capture_input(
    time: Res<Time<Real>>,
    keys: Res<ButtonInput<KeyCode>>,
    mouse: Res<ButtonInput<MouseButton>>,
    gamepads: Query<(Entity, &Gamepad)>,
    layouts: ButtonLayouts,
    mut screen: ResMut<ControlsScreen>,
    mut controls: ResMut<SavedControls>,
    mut key_messages: ResMut<Messages<KeyboardInput>>,
) {
    let ControlsScreen::Open(open) = &*screen else {
        return;
    };
    let (viewer, page) = (open.viewer, open.page);
    let (capture, news) = match open.capture {
        Capture::Off => return,
        Capture::Spent(press) => {
            let is_held = match press {
                Press::Key(key) => keys.pressed(key),
                Press::Mouse(button) => mouse.pressed(button),
                Press::Pad(gamepad, button) => gamepads
                    .get(gamepad)
                    .is_ok_and(|(_, gamepad)| gamepad.pressed(button)),
            };
            key_messages.clear();
            if is_held {
                return;
            }
            (Capture::Off, None)
        }
        Capture::Waiting { action, secs_left } => {
            key_messages.clear();
            let ends_wait = keys
                .just_pressed(MENU_KEY)
                .then_some(Press::Key(MENU_KEY))
                .or_else(|| {
                    let mut starts = gamepads
                        .iter()
                        .filter(|(_, gamepad)| gamepad.just_pressed(MENU_BUTTON));
                    starts
                        .next()
                        .map(|(entity, _)| Press::Pad(entity, MENU_BUTTON))
                });
            let pressed = || match page {
                ControlsPage::KeyboardMouse => {
                    let known = |key: &&KeyCode| !matches!(key, KeyCode::Unidentified(_));
                    let key = keys.get_just_pressed().find(known).copied();
                    let button = || mouse.get_just_pressed().next().copied();
                    key.map(Press::Key).or_else(|| button().map(Press::Mouse))
                }
                ControlsPage::Controller => {
                    let entity = controller_of(viewer, gamepads.iter().map(|(entity, _)| entity))?;
                    let (_, gamepad) = gamepads.get(entity).ok()?;
                    let button = gamepad.get_just_pressed().next().copied()?;
                    Some(Press::Pad(entity, button))
                }
            };
            if let Some(press) = ends_wait {
                (Capture::Spent(press), Some(prompt!["NOTHING CHANGED."]))
            } else if let Some(press) = pressed() {
                let controller = controller_of(viewer, gamepads.iter().map(|(entity, _)| entity));
                let set = page.bindings(controller, &layouts);
                let before = controls.bindings(set);
                // Pressing what it already has is no change to save.
                let moved = match before.input(action) == Some(press.input()) {
                    true => Ok(Vec::new()),
                    false => controls.assign(set, action, press.input()),
                };
                let now = controls.bindings(set);
                let cap = press.input().cap(now.layout());
                let news = match moved {
                    Ok(moved) => prompt![
                        listing::name(action),
                        " IS ON ",
                        cap,
                        " NOW. ",
                        swap_news(&moved, &now)
                    ],
                    Err(AssignError::Reserved) => prompt![
                        listing::name(action),
                        " CAN'T BE ON ",
                        cap,
                        ": IT IS FIXED TO SOMETHING ELSE. NOTHING CHANGED."
                    ],
                    Err(AssignError::NotOnDevice) => prompt!["NOTHING CHANGED."],
                };
                (Capture::Spent(press), Some(news))
            } else if secs_left <= time.delta_secs() {
                (Capture::Off, Some(prompt!["NOTHING CHANGED."]))
            } else {
                let secs_left = secs_left - time.delta_secs();
                (Capture::Waiting { action, secs_left }, None)
            }
        }
    };
    if let ControlsScreen::Open(open) = &mut *screen {
        open.capture = capture;
        if let Some(news) = news {
            open.news = news;
        }
    }
}

/// Which actions swapped along, and what they are on now. Empty if none did.
pub(super) fn swap_news(moved: &[ShipAction], now: &crate::bindings::ShipBindings) -> PromptText {
    if moved.is_empty() {
        return PromptText::default();
    }
    let swapped = moved.iter().filter_map(|&action| {
        let cap = now.input(action)?.cap(now.layout());
        Some(prompt![listing::name(action), ", NOW ON ", cap])
    });
    prompt!["SWAPPED WITH ", PromptText::joined(swapped, " AND "), "."]
}

impl OpenControls {
    /// Starts to wait for the input of `action`.
    pub(super) fn wait_for_input(&mut self, action: ShipAction) {
        self.news = PromptText::default();
        self.capture = Capture::Waiting {
            action,
            secs_left: WAIT_SECS,
        };
    }
}
