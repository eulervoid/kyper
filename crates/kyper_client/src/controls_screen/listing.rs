//! What the controls screen lists: every action of the ship and of its inventory overlay, and
//! what is fixed, by what it is for.

use bevy::prelude::*;

use crate::bindings::{BindingSet, BoundInput, Reeling, ShipAction, ShipBindings};
use crate::button_labels::{ButtonCap, ButtonLayout, MouseCap, PadButton, StickSide};
use crate::icons::DrawnPart;
use crate::input::SteeringScheme;
use crate::match_menu::{MENU_BUTTON, MENU_KEY};
use crate::prompt::{PromptText, prompt};
use crate::ui::{BACK_BUTTON, BACK_KEY, INTERACT_KEY};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlGroup {
    Fly,
    Fight,
    Collect,
    Leave,
    Inventory,
    Menus,
}

/// A row of the list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListedControl {
    Action(ShipAction),
    Fixed(FixedControl),
}

/// What always has the same input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FixedControl {
    /// With the stick; the keyboard has [`ShipAction`]s for it.
    Thrust,
    Aim,
    InventoryConfirm,
    /// On controllers only.
    InventoryBack,
    Menu,
    MenuConfirm,
    MenuBack,
}

impl ControlGroup {
    pub const ALL: [ControlGroup; 6] = [
        ControlGroup::Fly,
        ControlGroup::Fight,
        ControlGroup::Collect,
        ControlGroup::Leave,
        ControlGroup::Inventory,
        ControlGroup::Menus,
    ];

    pub fn caption(self) -> &'static str {
        match self {
            ControlGroup::Fly => "Fly",
            ControlGroup::Fight => "Fight",
            ControlGroup::Collect => "Collect",
            ControlGroup::Leave => "Leave",
            ControlGroup::Inventory => "Inventory",
            ControlGroup::Menus => "Menus",
        }
    }

    /// Its rows on a device with these bindings: the sticks first, the fixed buttons last.
    pub fn rows(self, bindings: &ShipBindings) -> Vec<ListedControl> {
        let (first, last): (&[FixedControl], &[FixedControl]) = match self {
            ControlGroup::Fly => (&[FixedControl::Thrust], &[]),
            ControlGroup::Fight => (&[FixedControl::Aim], &[]),
            ControlGroup::Collect | ControlGroup::Leave => (&[], &[]),
            ControlGroup::Inventory => (
                &[],
                &[FixedControl::InventoryConfirm, FixedControl::InventoryBack],
            ),
            ControlGroup::Menus => (
                &[],
                &[
                    FixedControl::Menu,
                    FixedControl::MenuConfirm,
                    FixedControl::MenuBack,
                ],
            ),
        };
        let fixed = |controls: &'static [FixedControl]| {
            let on_device = controls
                .iter()
                .filter(|control| !control.input(bindings.set()).is_empty());
            on_device.map(|&control| ListedControl::Fixed(control))
        };
        let actions = ShipAction::ALL
            .into_iter()
            .filter(|&action| group(action) == self && bindings.input(action).is_some())
            .map(ListedControl::Action);
        fixed(first).chain(actions).chain(fixed(last)).collect()
    }
}

impl ListedControl {
    /// With what it does on a device with these bindings, where its name doesn't say.
    pub fn name(self, bindings: &ShipBindings) -> &'static str {
        match self {
            ListedControl::Action(action) => match (action, bindings.reeling()) {
                (ShipAction::Interact, Reeling::WithInteractAndBack) => {
                    "INTERACT: TAKE / DRILL / REEL IN"
                }
                (ShipAction::Interact, Reeling::OnItsOwnButtons) => "INTERACT: TAKE / DRILL / DOCK",
                (ShipAction::Back, Reeling::WithInteractAndBack) => "BACK: LET GO / REEL OUT",
                (ShipAction::Back, Reeling::OnItsOwnButtons) => "BACK: LET GO",
                (action, _) => name(action),
            },
            ListedControl::Fixed(control) => control.name(),
        }
    }

    /// What a player presses for it.
    pub fn input(self, bindings: &ShipBindings) -> PromptText {
        match self {
            ListedControl::Action(action) => bindings
                .input(action)
                .map_or(ButtonCap::Unbound, |input| input.cap(bindings.layout()))
                .into(),
            ListedControl::Fixed(control) => control.input(bindings.set()),
        }
    }

    /// What it is on the drawing of its device.
    pub fn part(self, bindings: &ShipBindings) -> Option<DrawnPart> {
        match self {
            ListedControl::Action(action) => bindings.input(action).map(DrawnPart::Input),
            ListedControl::Fixed(control) => control.part(bindings.set()),
        }
    }
}

impl FixedControl {
    fn name(self) -> &'static str {
        match self {
            FixedControl::Thrust => "THRUST / TURN",
            FixedControl::Aim => "AIM",
            FixedControl::InventoryConfirm => "TAKE / USE / EQUIP / SWAP",
            FixedControl::InventoryBack => "BACK / CLOSE",
            FixedControl::Menu => "OPEN / CLOSE MENU",
            FixedControl::MenuConfirm => "CONFIRM",
            FixedControl::MenuBack => "BACK",
        }
    }

    /// Empty if the device has nothing for it.
    fn input(self, set: BindingSet) -> PromptText {
        let pad =
            |button: PadButton, layout: ButtonLayout| prompt![layout.cap(layout.position(button))];
        match (self, set) {
            (FixedControl::Thrust | FixedControl::InventoryBack, BindingSet::KeyboardMouse) => {
                PromptText::default()
            }
            (FixedControl::Aim, BindingSet::KeyboardMouse) => {
                prompt![ButtonCap::Mouse(MouseCap::Move)]
            }
            // The interact key does it too, which has a row of its own.
            (FixedControl::InventoryConfirm, BindingSet::KeyboardMouse) => prompt![
                ButtonCap::Key(KeyCode::Enter),
                " / ",
                ButtonCap::Mouse(MouseCap::Button(MouseButton::Left))
            ],
            (FixedControl::MenuConfirm, BindingSet::KeyboardMouse) => prompt![
                ButtonCap::Key(KeyCode::Enter),
                " / ",
                ButtonCap::Key(INTERACT_KEY)
            ],
            (FixedControl::MenuBack, BindingSet::KeyboardMouse) => {
                prompt![ButtonCap::Key(MENU_KEY), " / ", ButtonCap::Key(BACK_KEY)]
            }
            (FixedControl::Menu, BindingSet::KeyboardMouse) => prompt![ButtonCap::Key(MENU_KEY)],
            (FixedControl::Thrust, BindingSet::Gamepad(_)) => {
                prompt![ButtonCap::Stick(StickSide::Left)]
            }
            (FixedControl::Aim, BindingSet::Gamepad(_)) => {
                prompt![ButtonCap::Stick(StickSide::Right)]
            }
            (
                FixedControl::InventoryConfirm | FixedControl::MenuConfirm,
                BindingSet::Gamepad(layout),
            ) => pad(PadButton::Confirm, layout),
            (FixedControl::InventoryBack | FixedControl::MenuBack, BindingSet::Gamepad(layout)) => {
                pad(BACK_BUTTON, layout)
            }
            (FixedControl::Menu, BindingSet::Gamepad(layout)) => pad(MENU_BUTTON.into(), layout),
        }
    }

    fn part(self, set: BindingSet) -> Option<DrawnPart> {
        let input = match set {
            BindingSet::KeyboardMouse => match self {
                FixedControl::Thrust | FixedControl::InventoryBack => return None,
                FixedControl::Aim => return Some(DrawnPart::Mouse),
                FixedControl::InventoryConfirm | FixedControl::MenuConfirm => {
                    BoundInput::Key(KeyCode::Enter)
                }
                FixedControl::Menu | FixedControl::MenuBack => BoundInput::Key(MENU_KEY),
            },
            BindingSet::Gamepad(layout) => BoundInput::Pad(match self {
                FixedControl::Thrust => GamepadButton::LeftThumb,
                FixedControl::Aim => GamepadButton::RightThumb,
                FixedControl::InventoryConfirm | FixedControl::MenuConfirm => {
                    layout.position(PadButton::Confirm)
                }
                FixedControl::InventoryBack | FixedControl::MenuBack => {
                    layout.position(BACK_BUTTON)
                }
                FixedControl::Menu => MENU_BUTTON,
            }),
        };
        Some(DrawnPart::Input(input))
    }
}

fn group(action: ShipAction) -> ControlGroup {
    match action {
        ShipAction::ThrustUp
        | ShipAction::ThrustLeft
        | ShipAction::ThrustDown
        | ShipAction::ThrustRight
        | ShipAction::StrafeLeft
        | ShipAction::StrafeRight
        | ShipAction::HoldHeading
        | ShipAction::Brake
        | ShipAction::ToggleLights => ControlGroup::Fly,
        ShipAction::Fire | ShipAction::ItemButton | ShipAction::SwapWeapon => ControlGroup::Fight,
        ShipAction::Beam
        | ShipAction::ReelIn
        | ShipAction::ReelOut
        | ShipAction::Interact
        | ShipAction::Back => ControlGroup::Collect,
        ShipAction::Beacon => ControlGroup::Leave,
        ShipAction::ToggleInventory
        | ShipAction::InventoryUp
        | ShipAction::InventoryLeft
        | ShipAction::InventoryDown
        | ShipAction::InventoryRight
        | ShipAction::InventoryThrow => ControlGroup::Inventory,
    }
}

pub fn name(action: ShipAction) -> &'static str {
    match action {
        ShipAction::ThrustUp => "THRUST / TURN: UP",
        ShipAction::ThrustLeft => "THRUST / TURN: LEFT",
        ShipAction::ThrustDown => "THRUST / TURN: DOWN",
        ShipAction::ThrustRight => "THRUST / TURN: RIGHT",
        ShipAction::StrafeLeft => "STRAFE LEFT",
        ShipAction::StrafeRight => "STRAFE RIGHT",
        ShipAction::HoldHeading => "HOLD HEADING TO STRAFE",
        ShipAction::Fire => "FIRE",
        ShipAction::Beam => "TRACTOR BEAM / SALVAGE",
        ShipAction::ReelIn => "REEL IN",
        ShipAction::ReelOut => "REEL OUT",
        ShipAction::Brake => "BRAKE",
        ShipAction::Interact => "INTERACT",
        ShipAction::Back => "BACK",
        ShipAction::Beacon => "CALL EVAC (HOLD)",
        ShipAction::ItemButton => "USE ITEM (TAP) / ITEM MENU (HOLD)",
        ShipAction::SwapWeapon => "SWAP WEAPON",
        ShipAction::ToggleLights => "LIGHTS",
        ShipAction::ToggleInventory => "OPEN / CLOSE INVENTORY",
        ShipAction::InventoryUp => "MOVE UP",
        ShipAction::InventoryLeft => "MOVE LEFT",
        ShipAction::InventoryDown => "MOVE DOWN",
        ShipAction::InventoryRight => "MOVE RIGHT",
        ShipAction::InventoryThrow => "THROW OUT",
    }
}

/// What the drawing's leaders call the action, in two words; `None` if it does nothing in flight.
fn name_in_flight(action: ShipAction) -> Option<&'static str> {
    Some(match action {
        ShipAction::ItemButton => "USE ITEM",
        ShipAction::Beam => "TRACTOR BEAM",
        ShipAction::HoldHeading => "HOLD HEADING",
        ShipAction::Interact => "INTERACT",
        ShipAction::Back => "BACK",
        ShipAction::Beacon => "CALL EVAC",
        ShipAction::ToggleInventory => "INVENTORY",
        ShipAction::ThrustUp
        | ShipAction::ThrustLeft
        | ShipAction::ThrustDown
        | ShipAction::ThrustRight
        | ShipAction::StrafeLeft
        | ShipAction::StrafeRight
        | ShipAction::Fire
        | ShipAction::ReelIn
        | ShipAction::ReelOut
        | ShipAction::Brake
        | ShipAction::SwapWeapon
        | ShipAction::ToggleLights => name(action),
        ShipAction::InventoryUp
        | ShipAction::InventoryLeft
        | ShipAction::InventoryDown
        | ShipAction::InventoryRight
        | ShipAction::InventoryThrow => return None,
    })
}

/// Whether the action does something with this steering.
pub fn is_used(action: ShipAction, scheme: SteeringScheme) -> bool {
    match (action, scheme) {
        (ShipAction::StrafeLeft | ShipAction::StrafeRight, scheme) => {
            scheme == SteeringScheme::Relative
        }
        (ShipAction::HoldHeading, scheme) => scheme != SteeringScheme::Absolute,
        _ => true,
    }
}

/// What a part of the drawing does in flight, for its leader's label. Empty if nothing.
pub fn use_in_flight(part: DrawnPart, bindings: &ShipBindings, scheme: SteeringScheme) -> String {
    let fixed = match part {
        DrawnPart::Mouse => Some("AIM"),
        DrawnPart::Input(BoundInput::Pad(GamepadButton::LeftThumb)) => Some("THRUST / TURN"),
        DrawnPart::Input(BoundInput::Pad(GamepadButton::RightThumb)) => Some("AIM"),
        DrawnPart::Input(BoundInput::Pad(MENU_BUTTON)) => Some("MENU"),
        DrawnPart::Input(_) => None,
    };
    let actions: Vec<&str> = ShipAction::ALL
        .into_iter()
        .filter(|&action| bindings.input(action).map(DrawnPart::Input) == Some(part))
        .filter(|&action| is_used(action, scheme))
        .filter_map(name_in_flight)
        .collect();
    let actions = actions.join(" / ");
    match (fixed, actions.is_empty()) {
        (Some(fixed), true) => fixed.into(),
        // A stick, moved and pressed.
        (Some(fixed), false) => format!("{fixed}\nCLICK: {actions}"),
        (None, _) => actions,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every action that the device has is in the list, once.
    #[test]
    fn every_action_is_listed_once() {
        for set in [
            BindingSet::KeyboardMouse,
            BindingSet::Gamepad(ButtonLayout::Nintendo),
        ] {
            let bindings = ShipBindings::defaults(set);
            let rows: Vec<ListedControl> = ControlGroup::ALL
                .into_iter()
                .flat_map(|group| group.rows(&bindings))
                .collect();
            for action in ShipAction::ALL {
                let row = ListedControl::Action(action);
                let listed = rows.iter().filter(|&&listed| listed == row).count();
                let expected = usize::from(bindings.input(action).is_some());
                assert_eq!(listed, expected, "{set:?} {action:?}");
            }
            for row in rows {
                assert!(!row.input(&bindings).is_empty(), "{set:?} {row:?}");
                assert!(row.part(&bindings).is_some(), "{set:?} {row:?}");
            }
        }
    }

    #[test]
    fn leaders_say_what_a_button_does_in_flight() {
        let bindings = ShipBindings::defaults(BindingSet::Gamepad(ButtonLayout::Xbox));
        let use_of = |button, scheme| {
            let part = DrawnPart::Input(BoundInput::Pad(button));
            use_in_flight(part, &bindings, scheme)
        };
        let absolute = SteeringScheme::Absolute;
        assert_eq!(use_of(GamepadButton::West, absolute), "CALL EVAC");
        assert_eq!(
            use_of(GamepadButton::LeftThumb, absolute),
            "THRUST / TURN\nCLICK: BRAKE"
        );
        assert_eq!(use_of(GamepadButton::DPadLeft, absolute), "");
        assert_eq!(use_of(GamepadButton::East, absolute), "BACK");
        let relative = SteeringScheme::Relative;
        assert_eq!(use_of(GamepadButton::East, relative), "HOLD HEADING / BACK");
    }
}
