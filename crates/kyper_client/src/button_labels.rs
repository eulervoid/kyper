//! How a controller's buttons are laid out: which one confirms, which one cancels, and what
//! prompts call them. Most controls are bound by position (West calls the evac), but
//! controllers print different letters there, so prompts draw a button as it looks on the
//! player's own controller ([`ButtonCap`]). What the menus use ([`PadButton`]) follows the letters
//! instead: A confirms, B cancels, X moves quickly and Y launches, on whichever side they are.

use std::collections::BTreeSet;
use std::fmt;

use bevy::{ecs::system::SystemParam, prelude::*};
use serde::{Deserialize, Serialize};

use crate::bindings::{BoundInput, DeviceBindings, ShipAction};
use crate::input::{key_label, mouse_label};
use crate::prompt::PromptText;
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
            (PadButton::QuickMove, ButtonLayout::Xbox | ButtonLayout::PlayStation)
            | (PadButton::Launch, ButtonLayout::Nintendo) => GamepadButton::West,
            (PadButton::QuickMove, ButtonLayout::Nintendo)
            | (PadButton::Launch, ButtonLayout::Xbox | ButtonLayout::PlayStation) => {
                GamepadButton::North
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

    /// How the button at a position looks on this layout.
    pub fn cap(self, button: GamepadButton) -> ButtonCap {
        use ButtonCap::{Bumper, DPad, Face, StickClick, System, Trigger};
        use ButtonLayout::{Nintendo, PlayStation, Xbox};
        match (button, self) {
            (GamepadButton::South, Xbox) | (GamepadButton::East, Nintendo) => {
                Face(FaceCap::Letter('A'))
            }
            (GamepadButton::East, Xbox) | (GamepadButton::South, Nintendo) => {
                Face(FaceCap::Letter('B'))
            }
            (GamepadButton::West, Xbox) | (GamepadButton::North, Nintendo) => {
                Face(FaceCap::Letter('X'))
            }
            (GamepadButton::North, Xbox) | (GamepadButton::West, Nintendo) => {
                Face(FaceCap::Letter('Y'))
            }
            (GamepadButton::South, PlayStation) => Face(FaceCap::Cross),
            (GamepadButton::East, PlayStation) => Face(FaceCap::Circle),
            (GamepadButton::West, PlayStation) => Face(FaceCap::Square),
            (GamepadButton::North, PlayStation) => Face(FaceCap::Triangle),
            (GamepadButton::LeftTrigger, Xbox) => Bumper("LB"),
            (GamepadButton::LeftTrigger, Nintendo) => Bumper("L"),
            (GamepadButton::LeftTrigger, PlayStation) => Bumper("L1"),
            (GamepadButton::RightTrigger, Xbox) => Bumper("RB"),
            (GamepadButton::RightTrigger, Nintendo) => Bumper("R"),
            (GamepadButton::RightTrigger, PlayStation) => Bumper("R1"),
            (GamepadButton::LeftTrigger2, Xbox) => Trigger("LT"),
            (GamepadButton::LeftTrigger2, Nintendo) => Trigger("ZL"),
            (GamepadButton::LeftTrigger2, PlayStation) => Trigger("L2"),
            (GamepadButton::RightTrigger2, Xbox) => Trigger("RT"),
            (GamepadButton::RightTrigger2, Nintendo) => Trigger("ZR"),
            (GamepadButton::RightTrigger2, PlayStation) => Trigger("R2"),
            (GamepadButton::LeftThumb, _) => StickClick(StickSide::Left),
            (GamepadButton::RightThumb, _) => StickClick(StickSide::Right),
            (GamepadButton::Select, Xbox) => System(SystemCap::View),
            (GamepadButton::Select, Nintendo) => System(SystemCap::Minus),
            (GamepadButton::Select, PlayStation) => System(SystemCap::Create),
            (GamepadButton::Start, Xbox) => System(SystemCap::Menu),
            (GamepadButton::Start, Nintendo) => System(SystemCap::Plus),
            (GamepadButton::Start, PlayStation) => System(SystemCap::Options),
            (GamepadButton::Mode, _) => System(SystemCap::Home),
            (GamepadButton::DPadUp, _) => DPad(DPadCap::Up),
            (GamepadButton::DPadDown, _) => DPad(DPadCap::Down),
            (GamepadButton::DPadLeft, _) => DPad(DPadCap::Left),
            (GamepadButton::DPadRight, _) => DPad(DPadCap::Right),
            (GamepadButton::C, _) => Face(FaceCap::Letter('C')),
            (GamepadButton::Z, _) => Face(FaceCap::Letter('Z')),
            (GamepadButton::Other(_), _) => Face(FaceCap::Letter('?')),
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
    /// The one that moves things quickly in the menus: X, or the square.
    QuickMove,
    /// The one that launches when held at the base station: Y, or the triangle.
    Launch,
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

/// What a player presses or moves, as prompts draw it (`icons::caps`): a controller's button in
/// its own shape, a key as a keycap. Written out ([`Display`](fmt::Display)), it is its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ButtonCap {
    Key(KeyCode),
    /// Several keys that read as one: `WASD`.
    Keys(&'static str),
    Mouse(MouseCap),
    Face(FaceCap),
    /// The upper shoulder button, by what is printed on it.
    Bumper(&'static str),
    /// The lower shoulder button, by what is printed on it.
    Trigger(&'static str),
    DPad(DPadCap),
    /// A stick, moved.
    Stick(StickSide),
    /// A stick, pressed.
    StickClick(StickSide),
    System(SystemCap),
    /// Nothing: the action has no input.
    Unbound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MouseCap {
    Button(MouseButton),
    Move,
    Wheel,
}

/// What a controller prints on a face button.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FaceCap {
    Letter(char),
    Cross,
    Circle,
    Square,
    Triangle,
}

/// Which part of the d-pad.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DPadCap {
    Up,
    Down,
    Left,
    Right,
    /// All four.
    Whole,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StickSide {
    Left,
    Right,
}

/// The small buttons in a controller's middle: Start and Select, as each controller names them,
/// and the one with its logo.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SystemCap {
    Menu,
    View,
    Options,
    Create,
    Plus,
    Minus,
    Home,
}

impl fmt::Display for ButtonCap {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        let name = match *self {
            ButtonCap::Key(key) => return formatter.write_str(&key_label(key)),
            ButtonCap::Mouse(MouseCap::Button(button)) => {
                return formatter.write_str(&mouse_label(button));
            }
            ButtonCap::Face(FaceCap::Letter(letter)) => return write!(formatter, "{letter}"),
            ButtonCap::Keys(name) | ButtonCap::Bumper(name) | ButtonCap::Trigger(name) => name,
            ButtonCap::Mouse(MouseCap::Move) => "MOUSE",
            ButtonCap::Mouse(MouseCap::Wheel) => "WHEEL",
            ButtonCap::Face(FaceCap::Cross) => "CROSS",
            ButtonCap::Face(FaceCap::Circle) => "CIRCLE",
            ButtonCap::Face(FaceCap::Square) => "SQUARE",
            ButtonCap::Face(FaceCap::Triangle) => "TRIANGLE",
            ButtonCap::DPad(DPadCap::Up) => "UP",
            ButtonCap::DPad(DPadCap::Down) => "DOWN",
            ButtonCap::DPad(DPadCap::Left) => "LEFT",
            ButtonCap::DPad(DPadCap::Right) => "RIGHT",
            ButtonCap::DPad(DPadCap::Whole) => "D-PAD",
            ButtonCap::Stick(StickSide::Left) => "LEFT STICK",
            ButtonCap::Stick(StickSide::Right) => "RIGHT STICK",
            ButtonCap::StickClick(StickSide::Left) => "LEFT STICK CLICK",
            ButtonCap::StickClick(StickSide::Right) => "RIGHT STICK CLICK",
            ButtonCap::System(SystemCap::Menu) => "MENU",
            ButtonCap::System(SystemCap::View) => "VIEW",
            ButtonCap::System(SystemCap::Options) => "OPTIONS",
            ButtonCap::System(SystemCap::Create) => "CREATE",
            ButtonCap::System(SystemCap::Plus) => "PLUS",
            ButtonCap::System(SystemCap::Minus) => "MINUS",
            ButtonCap::System(SystemCap::Home) => "HOME",
            ButtonCap::Unbound => "-",
        };
        formatter.write_str(name)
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

/// The buttons that the players' prompts show.
#[derive(SystemParam)]
pub struct ButtonCaps<'w, 's> {
    pub bindings: DeviceBindings<'w, 's>,
}

impl ButtonCaps<'_, '_> {
    /// What the player on `device` presses for what is fixed to `key` on the keyboard and
    /// `button` on a gamepad, as in the menus.
    pub fn fixed(
        &self,
        device: InputDevice,
        key: KeyCode,
        button: impl Into<PadButton>,
    ) -> ButtonCap {
        match device {
            InputDevice::KeyboardMouse => ButtonCap::Key(key),
            InputDevice::Gamepad(gamepad) => self.pad(gamepad, button),
        }
    }

    /// How `button` looks on the gamepad.
    pub fn pad(&self, gamepad: Entity, button: impl Into<PadButton>) -> ButtonCap {
        let layout = self.bindings.layouts.of_gamepad(gamepad);
        layout.cap(layout.position(button.into()))
    }

    /// What the player on `device` presses for the ship's action now.
    pub fn action(&self, device: InputDevice, action: ShipAction) -> ButtonCap {
        let bindings = self.bindings.of_device(device);
        match bindings.input(action) {
            Some(BoundInput::Pad(button)) => bindings.layout().cap(button),
            Some(BoundInput::Key(key)) => ButtonCap::Key(key),
            Some(BoundInput::Mouse(button)) => ButtonCap::Mouse(MouseCap::Button(button)),
            None => ButtonCap::Unbound,
        }
    }

    /// The button of the ship's action on each kind of connected gamepad, for prompts to
    /// whoever presses first.
    pub fn connected_action(&self, action: ShipAction) -> PromptText {
        let mut caps = Vec::new();
        for layout in self.bindings.layouts.connected() {
            if let Some(BoundInput::Pad(button)) = self.bindings.of_layout(layout).input(action) {
                let cap = layout.cap(button);
                if !caps.contains(&cap) {
                    caps.push(cap);
                }
            }
        }
        PromptText::joined(caps, " / ")
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::bindings::{BindingSet, SavedControls};
    use crate::prompt::prompt;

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
        let labels = |layout: ButtonLayout| face.map(|button| layout.cap(button).to_string());
        assert_eq!(labels(ButtonLayout::Xbox), ["A", "B", "X", "Y"]);
        // The 8BitDo Pro 2: A right, B bottom, X top, Y left.
        assert_eq!(labels(ButtonLayout::Nintendo), ["B", "A", "Y", "X"]);
        assert_eq!(
            labels(ButtonLayout::PlayStation),
            ["CROSS", "CIRCLE", "SQUARE", "TRIANGLE"]
        );
    }

    #[test]
    fn the_letters_say_what_the_menus_buttons_do() {
        use GamepadButton::{East, North, South, West};
        let buttons = [
            PadButton::Confirm,
            PadButton::Cancel,
            PadButton::QuickMove,
            PadButton::Launch,
        ];
        let letters = ["A", "B", "X", "Y"];
        let shapes = ["CROSS", "CIRCLE", "SQUARE", "TRIANGLE"];
        for (layout, positions, labels) in [
            (ButtonLayout::Xbox, [South, East, West, North], letters),
            (ButtonLayout::Nintendo, [East, South, North, West], letters),
            (
                ButtonLayout::PlayStation,
                [South, East, West, North],
                shapes,
            ),
        ] {
            assert_eq!(buttons.map(|button| layout.position(button)), positions);
            let caps = positions.map(|position| layout.cap(position).to_string());
            assert_eq!(caps, labels, "{layout:?}");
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
            .run_system_once(move |caps: ButtonCaps| {
                let label = |pad| caps.pad(pad, PadButton::Confirm).to_string();
                (
                    [detected, chosen].map(label),
                    caps.connected_action(ShipAction::HoldHeading).to_string(),
                )
            })
            .unwrap();
        assert_eq!(labels, ["A", "CROSS"]);
        assert_eq!(connected, "[B] / [CIRCLE]");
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
            .run_system_once(move |caps: ButtonCaps| {
                let attach = ShipAction::Attach;
                let key = caps.action(InputDevice::KeyboardMouse, attach);
                assert_eq!(key, ButtonCap::Key(KeyCode::KeyG));
                let triangle = ButtonCap::Face(FaceCap::Triangle);
                assert_eq!(caps.action(pad, attach), triangle);
                assert_eq!(caps.connected_action(attach), prompt![triangle]);
                let cross = ButtonCap::Face(FaceCap::Cross);
                assert_eq!(caps.action(pad, ShipAction::SwapWeapon), cross);
            })
            .unwrap();
    }
}
