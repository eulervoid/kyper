//! The key hints of the menus: one line in the bottom left corner of the window, like
//! `[ENTER] SELL   [X] SELL ALL`, with the buttons drawn.
//!
//! They name only what the buttons do right now with what has the focus, in a word or two. How
//! to move the focus is never among them, and what a thing is belongs into its details.

use bevy::prelude::*;

use crate::button_labels::{ButtonCaps, PadButton};
use crate::match_menu::{BACK_BUTTON, MENU_KEY};
use crate::prompt::{PromptText, prompt};
use crate::roster::InputDevice;
use crate::ui::{self, Stepper};

/// A button, and what pressing it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyHint {
    /// Enter, or the gamepad's confirm button.
    Confirm(&'static str),
    /// X or West ([`ui::QuickMove`]).
    QuickMove(&'static str),
    /// Escape, or the gamepad's cancel button.
    Back(&'static str),
}

/// The hints as the line that shows them, with the buttons of the player on `device`.
pub fn hint_line(
    hints: impl IntoIterator<Item = KeyHint>,
    device: InputDevice,
    caps: &ButtonCaps,
) -> PromptText {
    let hints = hints.into_iter().map(|hint| {
        let (key, button, action) = match hint {
            KeyHint::Confirm(action) => (KeyCode::Enter, PadButton::Confirm, action),
            KeyHint::QuickMove(action) => {
                (ui::QUICK_MOVE_KEY, ui::QUICK_MOVE_BUTTON.into(), action)
            }
            KeyHint::Back(action) => (MENU_KEY, BACK_BUTTON, action),
        };
        prompt![caps.fixed(device, key, button), " ", action]
    });
    PromptText::joined(hints, "   ")
}

impl Stepper {
    /// What confirming on the row does.
    pub fn hint(self) -> KeyHint {
        KeyHint::Confirm(match self {
            Stepper::Direct => "CHANGE",
            Stepper::Settled => "ADJUST",
            Stepper::Adjusting => "DONE",
        })
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    #[test]
    fn the_line_names_the_players_own_buttons() {
        let mut world = World::new();
        world.init_resource::<crate::bindings::SavedControls>();
        let pad = Name::new("8BitDo Pro 2 (XInput mode)");
        let pad = world.spawn((pad, Gamepad::default())).id();
        let mut line = |device, hints: &'static [KeyHint]| {
            let hints = hints.iter().copied();
            world
                .run_system_once(move |caps: ButtonCaps| {
                    hint_line(hints.clone(), device, &caps).to_string()
                })
                .unwrap()
        };
        const HINTS: &[KeyHint] = &[KeyHint::Confirm("SELL"), KeyHint::QuickMove("SELL ALL")];
        let keyboard = InputDevice::KeyboardMouse;
        assert_eq!(line(keyboard, HINTS), "[ENTER] SELL   [X] SELL ALL");
        assert_eq!(
            line(InputDevice::Gamepad(pad), HINTS),
            "[A] SELL   [Y] SELL ALL"
        );
        assert_eq!(
            line(keyboard, &[KeyHint::Back("CONTINUE")]),
            "[ESC] CONTINUE"
        );
        let back = line(InputDevice::Gamepad(pad), &[KeyHint::Back("CONTINUE")]);
        assert_eq!(back, "[B] CONTINUE");
        assert_eq!(line(keyboard, &[]), "");
    }
}
