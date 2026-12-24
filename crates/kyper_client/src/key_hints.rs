//! The key hints of the menus: one line in the bottom left corner of the window, like
//! `[ENTER] SELL   [X] SELL ALL`, with the buttons drawn.
//!
//! They name only what the buttons do right now with what has the focus, in a word or two. How
//! to move the focus is never among them, and what a thing is belongs into its details.

use bevy::prelude::*;

use crate::button_labels::{ButtonCaps, PadButton};
use crate::match_menu::MENU_KEY;
use crate::prompt::{PromptText, prompt};
use crate::roster::InputDevice;
use crate::ui::{self, Stepper};

/// A button, and what pressing it does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyHint {
    /// Enter, or E on a screen without tabs, or the gamepad's confirm button.
    Confirm(&'static str),
    /// X, or the gamepad's quick move button ([`ui::QuickMove`]).
    QuickMove(&'static str),
    /// Escape, or Q on a screen without tabs, or the gamepad's cancel button.
    Back(&'static str),
    /// Q and E, or the shoulder buttons ([`ui::SwitchTab`]).
    Tabs,
    /// P, or the gamepad's launch button pressed shortly ([`ui::SwitchPlayer`]).
    SwitchPlayer,
}

/// The hints as the line that shows them, with the buttons of the player on `device`. Where Q and
/// E switch tabs, they are among the hints; elsewhere they confirm and go back.
pub fn hint_line(
    hints: impl IntoIterator<Item = KeyHint>,
    device: InputDevice,
    caps: &ButtonCaps,
) -> PromptText {
    let hints: Vec<KeyHint> = hints.into_iter().collect();
    let (confirm_key, back_key) = match hints.contains(&KeyHint::Tabs) {
        true => (KeyCode::Enter, MENU_KEY),
        false => (ui::INTERACT_KEY, ui::BACK_KEY),
    };
    let hints = hints.into_iter().map(|hint| {
        let (key, button, action) = match hint {
            KeyHint::Confirm(action) => (confirm_key, PadButton::Confirm, action),
            KeyHint::QuickMove(action) => (ui::QUICK_MOVE_KEY, PadButton::QuickMove, action),
            KeyHint::Back(action) => (back_key, ui::BACK_BUTTON, action),
            KeyHint::SwitchPlayer => {
                let action = "OTHER PLAYER";
                (ui::SWITCH_PLAYER_KEY, ui::SWITCH_PLAYER_BUTTON, action)
            }
            KeyHint::Tabs => {
                let previous = caps.fixed(device, ui::PREVIOUS_TAB_KEY, ui::PREVIOUS_TAB_BUTTON);
                let next = caps.fixed(device, ui::NEXT_TAB_KEY, ui::NEXT_TAB_BUTTON);
                return prompt![previous, " ", next, " TABS"];
            }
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
        assert_eq!(line(keyboard, HINTS), "[E] SELL   [X] SELL ALL");
        assert_eq!(
            line(InputDevice::Gamepad(pad), HINTS),
            "[A] SELL   [X] SELL ALL"
        );
        let shortcuts = &[KeyHint::Tabs, KeyHint::SwitchPlayer];
        let on_keyboard = line(keyboard, shortcuts);
        assert_eq!(on_keyboard, "[Q] [E] TABS   [P] OTHER PLAYER");
        let on_pad = line(InputDevice::Gamepad(pad), shortcuts);
        assert_eq!(on_pad, "[L] [R] TABS   [Y] OTHER PLAYER");
        assert_eq!(line(keyboard, &[KeyHint::Back("CONTINUE")]), "[Q] CONTINUE");
        // Q and E are taken.
        let tabbed = &[
            KeyHint::Tabs,
            KeyHint::Confirm("CHANGE"),
            KeyHint::Back("BACK"),
        ];
        assert_eq!(
            line(keyboard, tabbed),
            "[Q] [E] TABS   [ENTER] CHANGE   [ESC] BACK"
        );
        let back = line(InputDevice::Gamepad(pad), &[KeyHint::Back("CONTINUE")]);
        assert_eq!(back, "[B] CONTINUE");
        assert_eq!(line(keyboard, &[]), "");
    }
}
