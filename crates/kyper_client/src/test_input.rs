//! What tests feed in as the player's devices. These only write the messages: how many updates
//! they take to show differs from test to test.

use bevy::input::{
    ButtonState,
    gamepad::{
        GamepadConnection, GamepadConnectionEvent, RawGamepadAxisChangedEvent,
        RawGamepadButtonChangedEvent, RawGamepadEvent,
    },
    keyboard::{Key, KeyboardInput, NativeKey},
};
use bevy::prelude::*;

/// Connects a gamepad called `name` as the entity `gamepad`.
pub(crate) fn send_connected(world: &mut World, gamepad: Entity, name: &str) {
    let connection = GamepadConnection::Connected {
        name: name.into(),
        vendor_id: None,
        product_id: None,
    };
    world.write_message(GamepadConnectionEvent::new(gamepad, connection));
}

pub(crate) fn send_disconnected(world: &mut World, gamepad: Entity) {
    let connection = GamepadConnection::Disconnected;
    world.write_message(GamepadConnectionEvent::new(gamepad, connection));
}

/// `value` is 1 for a button pressed all the way, 0 for one let go.
pub(crate) fn send_button(world: &mut World, gamepad: Entity, button: GamepadButton, value: f32) {
    let change = RawGamepadButtonChangedEvent::new(gamepad, button, value);
    world.write_message(RawGamepadEvent::Button(change));
}

pub(crate) fn send_axis(world: &mut World, gamepad: Entity, axis: GamepadAxis, value: f32) {
    let change = RawGamepadAxisChangedEvent::new(gamepad, axis, value);
    world.write_message(RawGamepadEvent::Axis(change));
}

pub(crate) fn send_key(world: &mut World, key_code: KeyCode, state: ButtonState) {
    world.write_message(KeyboardInput {
        key_code,
        logical_key: Key::Unidentified(NativeKey::Unidentified),
        state,
        text: None,
        repeat: false,
        window: Entity::PLACEHOLDER,
    });
}
