//! How a controller's buttons are laid out: which one confirms, which one cancels, and what
//! prompts call them. Most controls are bound by position (West calls the evac), but
//! controllers print different letters there, so prompts name a button by the letters on the
//! player's own controller. Confirm and cancel ([`PadButton`]) follow the letters instead: A
//! confirms and B cancels, on whichever side they are.

use std::collections::BTreeSet;

use bevy::{ecs::system::SystemParam, prelude::*};
use serde::{Deserialize, Serialize};

use crate::bindings::{BoundInput, DeviceBindings, ShipAction};
use crate::input::{key_label, mouse_label};
use crate::roster::InputDevice;

/// Controllers (by reported name) labelled Nintendo-style that report a non-Nintendo
/// vendor, like the 8BitDo Pro 2 in XInput mode (Microsoft's vendor id).
const NINTENDO_LABELLED: &[&str] = &["8BitDo Pro 2 (XInput mode)"];

const NINTENDO_VENDOR_ID: u16 = 0x057e;
const SONY_VENDOR_ID: u16 = 0x054c;

/// The letters (or shapes) printed on a controller's buttons. A controller of a local player
/// carries the one its actions are bound for.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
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

    /// Where `button` is on this layout.
    pub fn position(self, button: PadButton) -> GamepadButton {
        match (button, self) {
            (PadButton::At(position), _) => position,
            (PadButton::Confirm, ButtonLayout::Xbox | ButtonLayout::PlayStation)
            | (PadButton::Cancel, ButtonLayout::Nintendo) => GamepadButton::South,
            (PadButton::Confirm, ButtonLayout::Nintendo)
            | (PadButton::Cancel, ButtonLayout::Xbox | ButtonLayout::PlayStation) => {
                GamepadButton::East
            }
        }
    }

    /// What the settings call this type of controller.
    pub fn name(self) -> &'static str {
        match self {
            ButtonLayout::Xbox => "XBOX",
            ButtonLayout::Nintendo => "SWITCH",
            ButtonLayout::PlayStation => "PLAYSTATION",
        }
    }

    /// What this layout prints on the button at a position.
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

/// A button that an action is bound to, on whichever controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadButton {
    /// The one at this position.
    At(GamepadButton),
    /// The one that confirms: A, or the cross.
    Confirm,
    /// The one that cancels: B, or the circle.
    Cancel,
}

impl From<GamepadButton> for PadButton {
    fn from(position: GamepadButton) -> Self {
        PadButton::At(position)
    }
}

/// Which layout a gamepad has, as its player set it. On the gamepad's entity, so it also stays
/// while the gamepad is disconnected; without one, it is detected.
#[derive(Component, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum LayoutChoice {
    #[default]
    Detected,
    Chosen(ButtonLayout),
}

impl LayoutChoice {
    const ALL: [LayoutChoice; 4] = [
        LayoutChoice::Detected,
        LayoutChoice::Chosen(ButtonLayout::Xbox),
        LayoutChoice::Chosen(ButtonLayout::PlayStation),
        LayoutChoice::Chosen(ButtonLayout::Nintendo),
    ];

    /// The choice `by` places further, round and round.
    pub fn stepped(self, by: i32) -> Self {
        let index = Self::ALL.iter().position(|&choice| choice == self);
        let next = index.unwrap_or(0) as i32 + by;
        Self::ALL[next.rem_euclid(Self::ALL.len() as i32) as usize]
    }
}

/// What a keycap shows for a button: its letters, or the shape a PlayStation controller
/// prints on a face button (its name is too long for a keycap).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ButtonCap {
    Letters(String),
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
        shape.map_or(
            ButtonCap::Letters(self.label(button).into()),
            ButtonCap::Shape,
        )
    }
}

/// The layouts of the connected gamepads.
#[derive(SystemParam)]
pub struct ButtonLayouts<'w, 's> {
    gamepads: Query<
        'w,
        's,
        (
            &'static Name,
            &'static Gamepad,
            Option<&'static LayoutChoice>,
        ),
    >,
}

impl ButtonLayouts<'_, '_> {
    /// The gamepad's layout; Xbox for one that is not connected (like the quickstart AI's).
    pub fn of_gamepad(&self, gamepad: Entity) -> ButtonLayout {
        self.gamepads
            .get(gamepad)
            .map_or(ButtonLayout::Xbox, Self::layout)
    }

    /// The layout to bind the actions of the player on `device` for. The keyboard has none and
    /// ignores the gamepad's bindings, so there it doesn't matter.
    pub fn of_device(&self, device: InputDevice) -> ButtonLayout {
        match device {
            InputDevice::KeyboardMouse => ButtonLayout::Xbox,
            InputDevice::Gamepad(gamepad) => self.of_gamepad(gamepad),
        }
    }

    /// What the gamepad's player chose.
    pub fn choice(&self, gamepad: Entity) -> LayoutChoice {
        self.gamepads
            .get(gamepad)
            .ok()
            .and_then(|(.., choice)| choice.copied())
            .unwrap_or_default()
    }

    /// The layouts of all connected gamepads, Xbox if none is.
    fn connected(&self) -> BTreeSet<ButtonLayout> {
        let layouts: BTreeSet<ButtonLayout> = self.gamepads.iter().map(Self::layout).collect();
        if layouts.is_empty() {
            BTreeSet::from([ButtonLayout::Xbox])
        } else {
            layouts
        }
    }

    fn layout((name, pad, choice): (&Name, &Gamepad, Option<&LayoutChoice>)) -> ButtonLayout {
        match choice.copied().unwrap_or_default() {
            LayoutChoice::Detected => ButtonLayout::detect(name.as_str(), pad.vendor_id()),
            LayoutChoice::Chosen(layout) => layout,
        }
    }
}

/// Names buttons for the connected controllers.
#[derive(SystemParam)]
pub struct ButtonLabels<'w, 's> {
    pub bindings: DeviceBindings<'w, 's>,
}

impl ButtonLabels<'_, '_> {
    /// What the player on `device` presses for what is fixed to `key` on the keyboard and
    /// `button` on a gamepad, as in the menus.
    pub fn label(
        &self,
        device: InputDevice,
        key: &'static str,
        button: impl Into<PadButton>,
    ) -> &'static str {
        match device {
            InputDevice::KeyboardMouse => key,
            InputDevice::Gamepad(gamepad) => {
                let layout = self.bindings.layouts.of_gamepad(gamepad);
                layout.label(layout.position(button.into()))
            }
        }
    }

    /// What the player on `device` presses for the ship's action now.
    pub fn action(&self, device: InputDevice, action: ShipAction) -> String {
        let bindings = self.bindings.of_device(device);
        match bindings.input(action) {
            Some(BoundInput::Pad(button)) => bindings.layout().label(button).into(),
            Some(BoundInput::Key(key)) => key_label(key),
            Some(BoundInput::Mouse(button)) => mouse_label(button),
            None => "-".into(),
        }
    }

    /// What a keycap shows for the ship's action, for the player on `device`.
    pub fn action_cap(&self, device: InputDevice, action: ShipAction) -> ButtonCap {
        let bindings = self.bindings.of_device(device);
        match bindings.input(action) {
            Some(BoundInput::Pad(button)) => bindings.layout().cap(button),
            Some(BoundInput::Key(_) | BoundInput::Mouse(_)) | None => {
                ButtonCap::Letters(self.action(device, action))
            }
        }
    }

    /// What the connected gamepads print on `button`, for prompts to whoever presses first:
    /// `(A) / (CROSS)`.
    pub fn connected(&self, button: PadButton) -> String {
        self.on_connected(|layout| Some(layout.position(button)))
    }

    /// What the connected gamepads print on the button of the ship's action, like
    /// [`Self::connected`].
    pub fn connected_action(&self, action: ShipAction) -> String {
        self.on_connected(
            |layout| match self.bindings.of_layout(layout).input(action) {
                Some(BoundInput::Pad(button)) => Some(button),
                Some(BoundInput::Key(_) | BoundInput::Mouse(_)) | None => None,
            },
        )
    }

    fn on_connected(&self, button: impl Fn(ButtonLayout) -> Option<GamepadButton>) -> String {
        let labels: BTreeSet<&str> = self
            .bindings
            .layouts
            .connected()
            .into_iter()
            .filter_map(|layout| Some(layout.label(button(layout)?)))
            .collect();
        labels
            .into_iter()
            .map(|label| format!("({label})"))
            .collect::<Vec<_>>()
            .join(" / ")
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::bindings::{BindingSet, SavedControls};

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
            ButtonCap::Letters("R1".into())
        );
        assert_eq!(
            ButtonLayout::Xbox.cap(GamepadButton::South),
            ButtonCap::Letters("A".into())
        );
    }

    #[test]
    fn the_letters_say_what_confirms_and_cancels() {
        use ButtonLayout::{Nintendo, PlayStation, Xbox};
        for (layout, confirm, cancel) in [
            (
                Xbox,
                (GamepadButton::South, "A"),
                (GamepadButton::East, "B"),
            ),
            (
                Nintendo,
                (GamepadButton::East, "A"),
                (GamepadButton::South, "B"),
            ),
            (
                PlayStation,
                (GamepadButton::South, "CROSS"),
                (GamepadButton::East, "CIRCLE"),
            ),
        ] {
            for (button, (position, label)) in
                [(PadButton::Confirm, confirm), (PadButton::Cancel, cancel)]
            {
                assert_eq!(layout.position(button), position, "{layout:?} {button:?}");
                assert_eq!(layout.label(position), label, "{layout:?} {button:?}");
            }
        }
    }

    /// Two pads can differ, and the one's choice leaves the other alone.
    #[test]
    fn a_choice_overrides_the_detection_of_its_own_gamepad() {
        let mut world = World::new();
        world.init_resource::<SavedControls>();
        let mut pad = |choice: LayoutChoice| {
            let name = Name::new("8BitDo Pro 2 (XInput mode)");
            world.spawn((name, Gamepad::default(), choice)).id()
        };
        let detected = pad(LayoutChoice::Detected);
        let chosen = pad(LayoutChoice::Chosen(ButtonLayout::PlayStation));
        let (labels, connected) = world
            .run_system_once(move |labels: ButtonLabels| {
                let label = |pad| labels.label(InputDevice::Gamepad(pad), "", PadButton::Confirm);
                (
                    [detected, chosen].map(label),
                    labels.connected(PadButton::Cancel),
                )
            })
            .unwrap();
        assert_eq!(labels, ["A", "CROSS"]);
        assert_eq!(connected, "(B) / (CIRCLE)");
    }

    #[test]
    fn prompts_name_the_changed_input() {
        let mut world = World::new();
        world.init_resource::<SavedControls>();
        let pad = (Name::new("DualSense"), Gamepad::default());
        let choice = LayoutChoice::Chosen(ButtonLayout::PlayStation);
        let pad = InputDevice::Gamepad(world.spawn((pad, choice)).id());
        let mut controls = world.resource_mut::<SavedControls>();
        for (set, input) in [
            (BindingSet::KeyboardMouse, BoundInput::Key(KeyCode::KeyG)),
            (
                BindingSet::Gamepad(ButtonLayout::PlayStation),
                BoundInput::Pad(GamepadButton::North),
            ),
        ] {
            controls.assign(set, ShipAction::Attach, input).unwrap();
        }
        world
            .run_system_once(move |labels: ButtonLabels| {
                let attach = ShipAction::Attach;
                assert_eq!(labels.action(InputDevice::KeyboardMouse, attach), "G");
                assert_eq!(labels.action(pad, attach), "TRIANGLE");
                let cap = labels.action_cap(pad, attach);
                assert_eq!(cap, ButtonCap::Shape(FaceShape::Triangle));
                assert_eq!(labels.connected_action(attach), "(TRIANGLE)");
                assert_eq!(labels.action(pad, ShipAction::SwapWeapon), "CROSS");
            })
            .unwrap();
    }
}
