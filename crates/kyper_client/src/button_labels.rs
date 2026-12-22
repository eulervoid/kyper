//! What prompts call a button. Controls are bound by position (South drills, East
//! brakes), but controllers print different letters on those positions, so prompts name
//! a button by the letters on the player's own controller.

use std::collections::BTreeSet;

use bevy::{ecs::system::SystemParam, prelude::*};

use crate::roster::InputDevice;

/// Controllers (by reported name) labelled Nintendo-style that report a non-Nintendo
/// vendor, like the 8BitDo Pro 2 in XInput mode (Microsoft's vendor id).
const NINTENDO_LABELLED: &[&str] = &["8BitDo Pro 2 (XInput mode)"];

const NINTENDO_VENDOR_ID: u16 = 0x057e;
const SONY_VENDOR_ID: u16 = 0x054c;

/// The letters (or shapes) printed on a controller's buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ButtonLayout {
    /// A bottom, B right, X left, Y top. The default.
    Xbox,
    /// B bottom, A right, Y left, X top.
    Nintendo,
    /// Cross, circle, square and triangle.
    PlayStation,
}

impl ButtonLayout {
    /// The layout of a controller by its reported name and vendor id.
    pub fn detect(name: &str, vendor_id: Option<u16>) -> Self {
        match vendor_id {
            Some(NINTENDO_VENDOR_ID) => ButtonLayout::Nintendo,
            Some(SONY_VENDOR_ID) => ButtonLayout::PlayStation,
            _ if NINTENDO_LABELLED.contains(&name) => ButtonLayout::Nintendo,
            _ => ButtonLayout::Xbox,
        }
    }

    /// What this layout prints on `button`.
    pub fn label(self, button: GamepadButton) -> &'static str {
        use ButtonLayout::{Nintendo, PlayStation, Xbox};
        match (button, self) {
            (GamepadButton::South, Xbox) | (GamepadButton::East, Nintendo) => "A",
            (GamepadButton::East, Xbox) | (GamepadButton::South, Nintendo) => "B",
            (GamepadButton::West, Xbox) | (GamepadButton::North, Nintendo) => "X",
            (GamepadButton::North, Xbox) | (GamepadButton::West, Nintendo) => "Y",
            (GamepadButton::South, PlayStation) => "CROSS",
            (GamepadButton::East, PlayStation) => "CIRCLE",
            (GamepadButton::West, PlayStation) => "SQUARE",
            (GamepadButton::North, PlayStation) => "TRIANGLE",
            (GamepadButton::LeftTrigger, Xbox) => "LB",
            (GamepadButton::LeftTrigger, Nintendo) => "L",
            (GamepadButton::LeftTrigger, PlayStation) => "L1",
            (GamepadButton::RightTrigger, Xbox) => "RB",
            (GamepadButton::RightTrigger, Nintendo) => "R",
            (GamepadButton::RightTrigger, PlayStation) => "R1",
            (GamepadButton::LeftTrigger2, Xbox) => "LT",
            (GamepadButton::LeftTrigger2, Nintendo) => "ZL",
            (GamepadButton::LeftTrigger2, PlayStation) => "L2",
            (GamepadButton::RightTrigger2, Xbox) => "RT",
            (GamepadButton::RightTrigger2, Nintendo) => "ZR",
            (GamepadButton::RightTrigger2, PlayStation) => "R2",
            (GamepadButton::LeftThumb, Xbox | Nintendo) => "LS",
            (GamepadButton::LeftThumb, PlayStation) => "L3",
            (GamepadButton::RightThumb, Xbox | Nintendo) => "RS",
            (GamepadButton::RightThumb, PlayStation) => "R3",
            (GamepadButton::Select, Xbox) => "VIEW",
            (GamepadButton::Select, Nintendo) => "MINUS",
            (GamepadButton::Select, PlayStation) => "CREATE",
            (GamepadButton::Start, Xbox) => "MENU",
            (GamepadButton::Start, Nintendo) => "PLUS",
            (GamepadButton::Start, PlayStation) => "OPTIONS",
            (GamepadButton::Mode, Xbox) => "GUIDE",
            (GamepadButton::Mode, Nintendo) => "HOME",
            (GamepadButton::Mode, PlayStation) => "PS",
            (GamepadButton::DPadUp, _) => "UP",
            (GamepadButton::DPadDown, _) => "DOWN",
            (GamepadButton::DPadLeft, _) => "LEFT",
            (GamepadButton::DPadRight, _) => "RIGHT",
            (GamepadButton::C, _) => "C",
            (GamepadButton::Z, _) => "Z",
            (GamepadButton::Other(_), _) => "?",
        }
    }
}

/// What a keycap shows for a button: its letters, or the shape a PlayStation controller
/// prints on a face button (its name is too long for a keycap).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonCap {
    Letters(&'static str),
    Shape(FaceShape),
}

/// The shapes on a PlayStation controller's face buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceShape {
    Cross,
    Circle,
    Square,
    Triangle,
}

impl ButtonLayout {
    /// What a keycap shows for `button` on this layout.
    pub fn cap(self, button: GamepadButton) -> ButtonCap {
        let shape = match (self, button) {
            (ButtonLayout::PlayStation, GamepadButton::South) => Some(FaceShape::Cross),
            (ButtonLayout::PlayStation, GamepadButton::East) => Some(FaceShape::Circle),
            (ButtonLayout::PlayStation, GamepadButton::West) => Some(FaceShape::Square),
            (ButtonLayout::PlayStation, GamepadButton::North) => Some(FaceShape::Triangle),
            (ButtonLayout::PlayStation | ButtonLayout::Xbox | ButtonLayout::Nintendo, _) => None,
        };
        shape.map_or(ButtonCap::Letters(self.label(button)), ButtonCap::Shape)
    }
}

/// Names buttons for the connected controllers.
#[derive(SystemParam)]
pub struct ButtonLabels<'w, 's> {
    gamepads: Query<'w, 's, (&'static Name, &'static Gamepad)>,
}

impl ButtonLabels<'_, '_> {
    /// What the player on `device` presses for an action bound to `key` on the keyboard
    /// and `button` on a gamepad.
    pub fn label(
        &self,
        device: InputDevice,
        key: &'static str,
        button: GamepadButton,
    ) -> &'static str {
        match device {
            InputDevice::KeyboardMouse => key,
            InputDevice::Gamepad(gamepad) => self.layout(gamepad).label(button),
        }
    }

    /// What a keycap shows for an action bound to `key` on the keyboard and `button` on a
    /// gamepad, for the player on `device`.
    pub fn cap(&self, device: InputDevice, key: &'static str, button: GamepadButton) -> ButtonCap {
        match device {
            InputDevice::KeyboardMouse => ButtonCap::Letters(key),
            InputDevice::Gamepad(gamepad) => self.layout(gamepad).cap(button),
        }
    }

    /// What the connected gamepads print on `button`, for prompts to whoever presses first:
    /// `(A) / (CROSS)`.
    pub fn connected(&self, button: GamepadButton) -> String {
        self.connected_layouts()
            .iter()
            .map(|layout| format!("({})", layout.label(button)))
            .collect::<Vec<_>>()
            .join(" / ")
    }

    /// The gamepad's layout; Xbox for one that is not connected (like the quickstart AI's).
    pub fn layout(&self, gamepad: Entity) -> ButtonLayout {
        self.gamepads
            .get(gamepad)
            .map_or(ButtonLayout::Xbox, |(name, pad)| {
                ButtonLayout::detect(name.as_str(), pad.vendor_id())
            })
    }

    /// The layouts of all connected gamepads, Xbox if none is.
    pub fn connected_layouts(&self) -> BTreeSet<ButtonLayout> {
        let layouts: BTreeSet<ButtonLayout> = self
            .gamepads
            .iter()
            .map(|(name, pad)| ButtonLayout::detect(name.as_str(), pad.vendor_id()))
            .collect();
        if layouts.is_empty() {
            BTreeSet::from([ButtonLayout::Xbox])
        } else {
            layouts
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XBOX_VENDOR_ID: u16 = 0x045e;

    #[test]
    fn detects_layout_by_name_and_vendor() {
        assert_eq!(
            ButtonLayout::detect("8BitDo Pro 2 (XInput mode)", Some(XBOX_VENDOR_ID)),
            ButtonLayout::Nintendo
        );
        assert_eq!(
            ButtonLayout::detect("Xbox Wireless Controller", Some(XBOX_VENDOR_ID)),
            ButtonLayout::Xbox
        );
        assert_eq!(
            ButtonLayout::detect("Pro Controller", Some(NINTENDO_VENDOR_ID)),
            ButtonLayout::Nintendo
        );
        assert_eq!(
            ButtonLayout::detect("DualSense Wireless Controller", Some(SONY_VENDOR_ID)),
            ButtonLayout::PlayStation
        );
        assert_eq!(
            ButtonLayout::detect("Unknown pad", None),
            ButtonLayout::Xbox
        );
    }

    #[test]
    fn face_buttons_are_named_by_the_printed_letters() {
        let face = [
            GamepadButton::South,
            GamepadButton::East,
            GamepadButton::West,
            GamepadButton::North,
        ];
        let labels = |layout: ButtonLayout| face.map(|button| layout.label(button));
        assert_eq!(labels(ButtonLayout::Xbox), ["A", "B", "X", "Y"]);
        // The 8BitDo Pro 2: A right, B bottom, X top, Y left.
        assert_eq!(labels(ButtonLayout::Nintendo), ["B", "A", "Y", "X"]);
        assert_eq!(
            labels(ButtonLayout::PlayStation),
            ["CROSS", "CIRCLE", "SQUARE", "TRIANGLE"]
        );
    }

    #[test]
    fn playstation_face_buttons_show_their_shapes() {
        assert_eq!(
            ButtonLayout::PlayStation.cap(GamepadButton::South),
            ButtonCap::Shape(FaceShape::Cross)
        );
        assert_eq!(
            ButtonLayout::PlayStation.cap(GamepadButton::RightTrigger),
            ButtonCap::Letters("R1")
        );
        assert_eq!(
            ButtonLayout::Xbox.cap(GamepadButton::South),
            ButtonCap::Letters("A")
        );
    }
}
