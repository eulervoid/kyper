//! Which device a local player plays with, wherever they are in the game: alone, whichever
//! they used last. Picking up a gamepad takes over from keyboard and mouse, and a key takes
//! over from the gamepad. While a second player is being added, the next other device is
//! theirs instead; with two, each keeps their own (`Roster`).
//!
//! Only deliberate use counts ([`UsedDevices`]). Nothing the mouse does takes over: it lies
//! next to the player, and its clicks work in the menus whatever they play with.
//!
//! The first press only takes over, so that it never launches a match, sells something or
//! fires: the menus' and the ship's actions start on the new device and wait for its buttons
//! to be released, and a key doesn't reach the focused button. Sticks and the keys that steer
//! work straight away, and so do the buttons that open and close the in-match menu.

use bevy::{
    ecs::{entity::EntityHashSet, system::SystemParam},
    input::{InputSystems, keyboard::KeyboardInput},
    input_focus::{InputFocus, InputFocusSystems},
    prelude::*,
    ui_widgets::TextInput,
};
use bevy_enhanced_input::prelude::EnhancedInputSystems;

use crate::GameState;
use crate::debug;
use crate::roster::{InputDevice, LocalPlayers, Roster};

pub fn plugin(app: &mut App) {
    app.init_resource::<Roster>()
        .configure_sets(
            PreUpdate,
            DeviceTakeover
                .after(InputSystems)
                // So the key that takes over doesn't also press the focused button.
                .before(InputFocusSystems::Dispatch)
                .before(EnhancedInputSystems::Prepare),
        )
        .add_systems(
            PreUpdate,
            (
                leave_disconnected_gamepads,
                // Screenshots don't depend on who plays on this machine meanwhile.
                follow_used_device.run_if(|| !debug::screenshot_requested()),
            )
                .chain()
                .in_set(DeviceTakeover),
        );
}

/// The [`Roster`] gets the devices the local players use now.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct DeviceTakeover;

/// The keys that take over: those the game has a use for, so no volume key or shortcut does.
pub(crate) const TAKEOVER_KEYS: [KeyCode; 23] = [
    KeyCode::KeyW,
    KeyCode::KeyA,
    KeyCode::KeyS,
    KeyCode::KeyD,
    KeyCode::KeyQ,
    KeyCode::KeyE,
    KeyCode::KeyZ,
    KeyCode::KeyX,
    KeyCode::KeyC,
    KeyCode::KeyR,
    KeyCode::KeyF,
    KeyCode::KeyL,
    KeyCode::KeyI,
    KeyCode::KeyP,
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::ShiftLeft,
    KeyCode::Space,
    KeyCode::Enter,
    KeyCode::Backspace,
    KeyCode::Tab,
];

/// Stops adding a second player, on any device.
const CANCEL_KEY: KeyCode = KeyCode::Escape;
pub(crate) const CANCEL_KEY_LABEL: &str = "ESC";
pub(crate) const CANCEL_BUTTON: GamepadButton = GamepadButton::East;

/// How far a stick is pushed to count as used, and how far it has to come back before it
/// counts again: one that drifts, or is held or lies pushed over, doesn't take over.
const STICK_PUSHED: f32 = 0.6;
const STICK_RELEASED: f32 = 0.3;

/// The devices that a player uses in this frame.
#[derive(SystemParam)]
struct UsedDevices<'w, 's> {
    keys: Res<'w, ButtonInput<KeyCode>>,
    gamepads: Query<'w, 's, (Entity, &'static Gamepad)>,
    /// The gamepads with a pushed stick.
    pushed: Local<'s, EntityHashSet>,
}

impl UsedDevices<'_, '_> {
    fn key_pressed(&self) -> bool {
        self.keys.any_just_pressed(TAKEOVER_KEYS) || self.keys.just_pressed(CANCEL_KEY)
    }

    /// Devices with a button that went down. A trigger is one, once it is pulled most of the
    /// way (Bevy's `ButtonSettings`), so not one at rest.
    fn pressed(&self) -> Vec<InputDevice> {
        let gamepads = self
            .gamepads
            .iter()
            .filter(|(_, gamepad)| gamepad.get_just_pressed().next().is_some())
            .map(|(entity, _)| InputDevice::Gamepad(entity));
        let keyboard = self.key_pressed().then_some(InputDevice::KeyboardMouse);
        keyboard.into_iter().chain(gamepads).collect()
    }

    /// Gamepads with a stick that was pushed over just now. Call it every frame.
    fn stick_pushed(&mut self) -> Vec<InputDevice> {
        let mut newly_pushed = Vec::new();
        for (entity, gamepad) in &self.gamepads {
            let deflection = gamepad
                .left_stick()
                .length()
                .max(gamepad.right_stick().length());
            if deflection > STICK_PUSHED {
                if self.pushed.insert(entity) {
                    newly_pushed.push(InputDevice::Gamepad(entity));
                }
            } else if deflection < STICK_RELEASED {
                self.pushed.remove(&entity);
            }
        }
        newly_pushed
    }

    fn cancelled(&self) -> bool {
        self.keys.just_pressed(CANCEL_KEY)
            || self
                .gamepads
                .iter()
                .any(|(_, gamepad)| gamepad.just_pressed(CANCEL_BUTTON))
    }
}

/// A player who is alone goes on with keyboard and mouse when their gamepad disconnects. Two
/// players keep their devices through a match, so a gamepad that comes back plays on; at the
/// base station, whoever lost theirs leaves.
fn leave_disconnected_gamepads(
    gamepads: Query<(), With<Gamepad>>,
    state: Res<State<GameState>>,
    mut roster: ResMut<Roster>,
) {
    let keep = match (roster.local_players(), state.get()) {
        (LocalPlayers::Two { .. }, GameState::Match | GameState::Results) => true,
        (LocalPlayers::Two { .. }, GameState::BaseStation)
        | (LocalPlayers::One(_) | LocalPlayers::AddingSecond { .. }, _) => false,
    };
    if keep {
        return;
    }
    let mut updated = *roster;
    for device in roster.local_devices() {
        if let InputDevice::Gamepad(gamepad) = device
            && !gamepads.contains(gamepad)
        {
            updated.lose_device(device);
        }
    }
    roster.set_if_neq(updated);
}

fn follow_used_device(
    mut used: UsedDevices,
    mut roster: ResMut<Roster>,
    mut key_messages: ResMut<Messages<KeyboardInput>>,
    focus: Option<Res<InputFocus>>,
    text_inputs: Query<(), With<TextInput>>,
) {
    let mut devices = used.pressed();
    let pushed = used.stick_pushed();
    let mut updated = *roster;
    match roster.local_players() {
        LocalPlayers::One(current) => {
            devices.extend(pushed);
            // Of two devices used at once, the player stays on theirs.
            if !devices.contains(&current)
                && let Some(&device) = devices.first()
            {
                updated.take_over(device);
            }
        }
        LocalPlayers::AddingSecond { .. } if used.cancelled() => updated.remove_second(),
        LocalPlayers::AddingSecond { first } => {
            if let Some(&device) = devices.iter().find(|&&device| device != first) {
                updated.add_second(device);
            }
        }
        LocalPlayers::Two { .. } => {}
    }
    if !roster.set_if_neq(updated) {
        return;
    }
    // Typing goes on in a text field, where a key presses no button.
    let typing = focus
        .and_then(|focus| focus.get())
        .is_some_and(|focused| text_inputs.contains(focused));
    if used.key_pressed() && !typing {
        key_messages.clear();
    }
}
