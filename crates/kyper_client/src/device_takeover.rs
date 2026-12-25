//! Which device a local player plays with, wherever they are in the game: alone, whichever
//! they used last. Picking up a gamepad takes over from keyboard and mouse, and a key takes
//! over from the gamepad. While a second player is being added, the next other device is
//! theirs instead; with two, each keeps their own (`Roster`). Only if one of two loses their
//! gamepad in a match, the next free gamepad used is theirs ([`DeviceReplaced`]): most often the
//! same one, which may come back as a new entity.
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
use crate::bindings::{ControllerModel, SavedControls};
use crate::button_labels::{ButtonLayouts, PadButton};
use crate::controls_screen;
use crate::debug;
use crate::roster::{InputDevice, LocalPlayers, Roster};
use crate::ui;

pub fn plugin(app: &mut App) {
    app.init_resource::<Roster>()
        .init_resource::<SavedControls>()
        .add_message::<DeviceReplaced>()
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
                remember_models,
                leave_disconnected_gamepads,
                // Screenshots don't depend on who plays on this machine meanwhile.
                follow_used_device
                    .run_if(|| !debug::screenshot_requested())
                    .run_if(not(controls_screen::captures_input)),
                despawn_gone_gamepads.run_if(|| NEW_ENTITY_ON_RECONNECT),
            )
                .chain()
                .in_set(DeviceTakeover),
        );
}

/// The [`Roster`] gets the devices the local players use now.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct DeviceTakeover;

/// Of two players, the one on `lost` goes on with `replacement`. Whatever holds on to the device
/// of a player follows it.
#[derive(Message, Debug, Clone, Copy)]
pub(crate) struct DeviceReplaced {
    pub(crate) lost: InputDevice,
    pub(crate) replacement: InputDevice,
}

impl DeviceReplaced {
    /// What the player on `device` plays with after this.
    pub(crate) fn follow(&self, device: InputDevice) -> InputDevice {
        if device == self.lost {
            self.replacement
        } else {
            device
        }
    }
}

/// Whether a gamepad that reconnects gets a new entity, and never its old one: gilrs gives it a
/// new id on macOS only, and so does `dualsense`. Elsewhere `bevy_gilrs` goes on with the old
/// entity, which therefore has to stay.
const NEW_ENTITY_ON_RECONNECT: bool = cfg!(target_os = "macos");

/// The keys of the menus. They and the ship's keys take over: those the game has a use for, so
/// no volume key or shortcut does.
const MENU_KEYS: [KeyCode; 15] = [
    KeyCode::KeyW,
    KeyCode::KeyA,
    KeyCode::KeyS,
    KeyCode::KeyD,
    ui::BACK_KEY,
    ui::INTERACT_KEY,
    KeyCode::KeyX,
    KeyCode::KeyP,
    KeyCode::KeyF,
    KeyCode::ArrowUp,
    KeyCode::ArrowDown,
    KeyCode::ArrowLeft,
    KeyCode::ArrowRight,
    KeyCode::Enter,
    CANCEL_KEY,
];

/// Stops adding a second player, on any device.
pub(crate) const CANCEL_KEY: KeyCode = KeyCode::Escape;
pub(crate) const CANCEL_BUTTON: PadButton = PadButton::Cancel;

/// How far a stick is pushed to count as used, and how far it has to come back before it
/// counts again: one that drifts, or is held or lies pushed over, doesn't take over.
const STICK_PUSHED: f32 = 0.6;
const STICK_RELEASED: f32 = 0.3;

pub(crate) fn takes_over(controls: &SavedControls, key: KeyCode) -> bool {
    MENU_KEYS.contains(&key) || controls.uses_key(key)
}

/// The devices that a player uses in this frame.
#[derive(SystemParam)]
struct UsedDevices<'w, 's> {
    keys: Res<'w, ButtonInput<KeyCode>>,
    gamepads: Query<'w, 's, (Entity, &'static Gamepad)>,
    layouts: ButtonLayouts<'w, 's>,
    controls: Res<'w, SavedControls>,
    /// The gamepads with a pushed stick.
    pushed: Local<'s, EntityHashSet>,
}

impl UsedDevices<'_, '_> {
    fn key_pressed(&self) -> bool {
        self.keys
            .get_just_pressed()
            .any(|&key| takes_over(&self.controls, key))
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
            || self.gamepads.iter().any(|(entity, gamepad)| {
                let layout = self.layouts.of_gamepad(entity);
                gamepad.just_pressed(layout.position(CANCEL_BUTTON))
            })
    }
}

/// Once a gamepad is gone, its model still tells which one takes its place best.
fn remember_models(
    mut commands: Commands,
    connected: Query<(Entity, &Name, &Gamepad), Added<Gamepad>>,
) {
    for (entity, name, gamepad) in &connected {
        commands
            .entity(entity)
            .insert(ControllerModel::new(name, gamepad));
    }
}

/// A player who is alone goes on with keyboard and mouse when their gamepad disconnects. Two
/// players keep their places through a match, so whoever lost theirs plays on once it is back
/// ([`replacements`]); at the base station, they leave.
fn leave_disconnected_gamepads(
    gamepads: Query<(), With<Gamepad>>,
    state: Res<State<GameState>>,
    mut roster: ResMut<Roster>,
) {
    let keep = match (roster.local_players(), state.get()) {
        (LocalPlayers::Two { .. }, GameState::Match | GameState::Results) => true,
        (LocalPlayers::Two { .. }, GameState::WarmUp | GameState::BaseStation)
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

/// The gamepads in `used` that go to players whose gamepad is gone: first to those who lost one
/// of the same model, then to whoever is still without.
fn replacements(
    roster: &Roster,
    used: &[InputDevice],
    models: &Query<(&ControllerModel, Has<Gamepad>)>,
) -> Vec<DeviceReplaced> {
    let model = |device| match device {
        InputDevice::Gamepad(gamepad) => models.get(gamepad).ok(),
        InputDevice::KeyboardMouse => None,
    };
    // The made-up device of the quickstart's AI player never was a gamepad, so it isn't lost.
    let mut lost: Vec<_> = roster
        .local_devices()
        .filter_map(|device| match model(device)? {
            (model, false) => Some((device, model)),
            (_, true) => None,
        })
        .collect();
    let mut free: Vec<_> = used
        .iter()
        .filter(|&&device| !roster.local_devices().any(|taken| taken == device))
        .filter_map(|&device| Some((device, model(device)?.0)))
        .collect();
    let mut replaced = Vec::new();
    for same_model in [true, false] {
        lost.retain(|&(lost, lost_model)| {
            let Some(index) = free
                .iter()
                .position(|&(_, model)| !same_model || model == lost_model)
            else {
                return true;
            };
            let (replacement, _) = free.remove(index);
            replaced.push(DeviceReplaced { lost, replacement });
            false
        });
    }
    replaced
}

/// Without this, every reconnect would leave an entity behind. A player's lost gamepad stays
/// until another takes its place or they leave.
fn despawn_gone_gamepads(
    mut commands: Commands,
    gone: Query<Entity, (With<ControllerModel>, Without<Gamepad>)>,
    roster: Res<Roster>,
) {
    for gamepad in &gone {
        if !roster
            .local_devices()
            .any(|device| device == InputDevice::Gamepad(gamepad))
        {
            commands.entity(gamepad).despawn();
        }
    }
}

fn follow_used_device(
    mut used: UsedDevices,
    models: Query<(&ControllerModel, Has<Gamepad>)>,
    mut replaced: MessageWriter<DeviceReplaced>,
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
        LocalPlayers::Two { .. } => {
            devices.extend(pushed);
            for replacement in replacements(&roster, &devices, &models) {
                updated.replace_device(replacement.lost, replacement.replacement);
                replaced.write(replacement);
            }
        }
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

#[cfg(test)]
mod tests {
    use bevy::input::{
        ButtonState, InputPlugin,
        gamepad::{
            GamepadConnection, GamepadConnectionEvent, RawGamepadAxisChangedEvent,
            RawGamepadButtonChangedEvent, RawGamepadEvent,
        },
        keyboard::{Key, NativeKey},
        mouse::{MouseButtonInput, MouseMotion},
    };
    use bevy::input_focus::{FocusCause, InputDispatchPlugin, InputFocusPlugin};
    use bevy::state::app::StatesPlugin;
    use bevy::ui_widgets::{Activate, ButtonPlugin};
    use bevy::window::PrimaryWindow;
    use bevy_enhanced_input::prelude::EnhancedInputPlugin;

    use super::*;
    use crate::button_labels::{ButtonLayout, LayoutChoice};
    use crate::ui;

    const KEYBOARD: InputDevice = InputDevice::KeyboardMouse;

    /// The menus' input at the base station, with one player on the keyboard.
    fn app() -> App {
        let mut app = App::new();
        app.add_plugins((
            MinimalPlugins,
            StatesPlugin,
            AssetPlugin::default(),
            bevy::scene::ScenePlugin,
            InputPlugin,
            InputFocusPlugin,
            InputDispatchPlugin,
            ButtonPlugin,
            EnhancedInputPlugin,
        ))
        .init_asset::<Font>()
        .insert_state(GameState::BaseStation)
        .add_plugins((plugin, ui::plugin));
        app.world_mut().spawn((Window::default(), PrimaryWindow));
        app.finish();
        app.update();
        app
    }

    fn connect(app: &mut App, gamepad: Entity, name: &str) {
        app.world_mut().write_message(GamepadConnectionEvent::new(
            gamepad,
            GamepadConnection::Connected {
                name: name.into(),
                vendor_id: None,
                product_id: None,
            },
        ));
        app.update();
    }

    fn connect_gamepad(app: &mut App) -> Entity {
        connect_model(app, "test")
    }

    fn connect_model(app: &mut App, name: &str) -> Entity {
        let gamepad = app.world_mut().spawn_empty().id();
        connect(app, gamepad, name);
        gamepad
    }

    fn disconnect(app: &mut App, gamepad: Entity) {
        app.world_mut().write_message(GamepadConnectionEvent::new(
            gamepad,
            GamepadConnection::Disconnected,
        ));
        app.update();
        app.update();
    }

    fn set_button(app: &mut App, gamepad: Entity, button: GamepadButton, value: f32) {
        app.world_mut()
            .write_message(RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(
                gamepad, button, value,
            )));
        app.update();
        app.update();
    }

    fn press_button(app: &mut App, gamepad: Entity, button: GamepadButton) {
        set_button(app, gamepad, button, 1.0);
        set_button(app, gamepad, button, 0.0);
    }

    fn set_stick(app: &mut App, gamepad: Entity, x: f32) {
        app.world_mut()
            .write_message(RawGamepadEvent::Axis(RawGamepadAxisChangedEvent::new(
                gamepad,
                GamepadAxis::LeftStickX,
                x,
            )));
        app.update();
    }

    fn press_key(app: &mut App, key_code: KeyCode) {
        for state in [ButtonState::Pressed, ButtonState::Released] {
            app.world_mut().write_message(KeyboardInput {
                key_code,
                logical_key: Key::Unidentified(NativeKey::Unidentified),
                state,
                text: None,
                repeat: false,
                window: Entity::PLACEHOLDER,
            });
            app.update();
        }
    }

    /// A key the player gave to the ship is one the game uses.
    #[test]
    fn a_remapped_key_takes_over() {
        use crate::bindings::{BindingSet, BoundInput, ShipAction};
        let mut app = app();
        let gamepad = connect_gamepad(&mut app);
        press_button(&mut app, gamepad, GamepadButton::South);
        let pad = LocalPlayers::One(InputDevice::Gamepad(gamepad));
        press_key(&mut app, KeyCode::KeyB);
        assert_eq!(players(&app), pad);
        app.world_mut()
            .resource_mut::<SavedControls>()
            .assign(
                BindingSet::KeyboardMouse,
                ShipAction::Brake,
                BoundInput::Key(KeyCode::KeyB),
            )
            .unwrap();
        press_key(&mut app, KeyCode::Space);
        assert_eq!(players(&app), pad, "the brake has left it");
        press_key(&mut app, KeyCode::KeyB);
        assert_eq!(players(&app), LocalPlayers::One(KEYBOARD));
    }

    fn players(app: &App) -> LocalPlayers {
        app.world().resource::<Roster>().local_players()
    }

    fn change_roster(app: &mut App, change: impl FnOnce(&mut Roster)) {
        change(&mut app.world_mut().resource_mut::<Roster>());
        app.update();
    }

    #[test]
    fn the_device_used_last_plays() {
        let mut app = app();
        let first = connect_gamepad(&mut app);
        let second = connect_gamepad(&mut app);
        assert_eq!(players(&app), LocalPlayers::One(KEYBOARD));
        press_button(&mut app, first, GamepadButton::DPadUp);
        assert_eq!(
            players(&app),
            LocalPlayers::One(InputDevice::Gamepad(first))
        );
        set_stick(&mut app, second, 0.9);
        assert_eq!(
            players(&app),
            LocalPlayers::One(InputDevice::Gamepad(second))
        );
        press_key(&mut app, KeyCode::KeyW);
        assert_eq!(players(&app), LocalPlayers::One(KEYBOARD));
    }

    #[test]
    fn drift_and_a_resting_trigger_take_nothing_over() {
        let mut app = app();
        let gamepad = connect_gamepad(&mut app);
        for x in [0.2, 0.4, 0.1, 0.5] {
            set_stick(&mut app, gamepad, x);
        }
        set_button(&mut app, gamepad, GamepadButton::RightTrigger2, 0.3);
        assert_eq!(players(&app), LocalPlayers::One(KEYBOARD));
    }

    /// A gamepad put down with its stick pushed over, and one whose stick shakes there.
    #[test]
    fn a_stick_that_stays_pushed_takes_over_only_once() {
        let mut app = app();
        let gamepad = connect_gamepad(&mut app);
        set_stick(&mut app, gamepad, 0.9);
        press_key(&mut app, KeyCode::KeyW);
        for x in [0.55, 0.65, 0.5, 0.9] {
            set_stick(&mut app, gamepad, x);
            assert_eq!(players(&app), LocalPlayers::One(KEYBOARD));
        }
        set_stick(&mut app, gamepad, 0.0);
        set_stick(&mut app, gamepad, 0.9);
        assert_eq!(
            players(&app),
            LocalPlayers::One(InputDevice::Gamepad(gamepad))
        );
    }

    #[test]
    fn the_mouse_takes_nothing_over() {
        let mut app = app();
        let gamepad = connect_gamepad(&mut app);
        press_button(&mut app, gamepad, GamepadButton::South);
        app.world_mut().write_message(MouseMotion {
            delta: Vec2::splat(500.0),
        });
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Left,
            state: ButtonState::Pressed,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        assert_eq!(
            players(&app),
            LocalPlayers::One(InputDevice::Gamepad(gamepad))
        );
    }

    #[derive(Resource, Default)]
    struct Activations(usize);

    /// The press that takes over doesn't press the focused button, the next one does, and the
    /// focus stays.
    #[test]
    fn the_first_press_only_takes_over() {
        let mut app = app_with_counting_button();
        let button = app.world().resource::<InputFocus>().get();
        let gamepad = connect_gamepad(&mut app);
        press_button(&mut app, gamepad, GamepadButton::South);
        assert_eq!(activations(&app), 0);
        press_button(&mut app, gamepad, GamepadButton::South);
        assert_eq!(activations(&app), 1);
        press_key(&mut app, KeyCode::Enter);
        assert_eq!(activations(&app), 1);
        press_key(&mut app, KeyCode::Enter);
        assert_eq!(activations(&app), 2);
        assert_eq!(app.world().resource::<InputFocus>().get(), button);
    }

    #[test]
    fn a_disconnected_gamepad_leaves_the_player_the_keyboard() {
        for state in [GameState::BaseStation, GameState::Match] {
            let mut app = app();
            app.insert_state(state);
            let gamepad = connect_gamepad(&mut app);
            press_button(&mut app, gamepad, GamepadButton::South);
            disconnect(&mut app, gamepad);
            assert_eq!(players(&app), LocalPlayers::One(KEYBOARD), "{state:?}");
        }
    }

    /// Only asked for, a second device is a second player's; then both keep theirs.
    #[test]
    fn a_second_player_is_added_by_choice() {
        let mut app = app();
        let gamepad = connect_gamepad(&mut app);
        let other = connect_gamepad(&mut app);
        change_roster(&mut app, Roster::start_adding_second);
        press_key(&mut app, KeyCode::ArrowDown);
        set_stick(&mut app, gamepad, 0.9);
        let waiting = LocalPlayers::AddingSecond { first: KEYBOARD };
        assert_eq!(players(&app), waiting, "a press, not a stick");
        press_button(&mut app, gamepad, GamepadButton::South);
        let two = LocalPlayers::Two {
            first: KEYBOARD,
            second: InputDevice::Gamepad(gamepad),
        };
        assert_eq!(players(&app), two);
        press_button(&mut app, other, GamepadButton::South);
        press_button(&mut app, gamepad, GamepadButton::East);
        press_key(&mut app, KeyCode::Escape);
        assert_eq!(players(&app), two, "nothing takes over, nobody leaves");
        change_roster(&mut app, Roster::remove_second);
        assert_eq!(players(&app), LocalPlayers::One(KEYBOARD));
    }

    #[test]
    fn adding_a_second_player_can_be_cancelled_on_any_device() {
        let mut app = app();
        let gamepad = connect_gamepad(&mut app);
        change_roster(&mut app, Roster::start_adding_second);
        press_key(&mut app, KeyCode::Escape);
        assert_eq!(players(&app), LocalPlayers::One(KEYBOARD));
        change_roster(&mut app, Roster::start_adding_second);
        press_button(&mut app, gamepad, GamepadButton::East);
        assert_eq!(players(&app), LocalPlayers::One(KEYBOARD));
    }

    /// In a match both keep their places, so a gamepad that comes back plays on: as itself, or as
    /// a new entity once it is used. (`input` tests that it flies the ship.)
    #[test]
    fn a_second_players_lost_gamepad_ends_split_screen_only_at_the_base_station() {
        let mut app = app();
        app.insert_state(GameState::Match);
        let gamepad = connect_gamepad(&mut app);
        change_roster(&mut app, |roster| {
            roster.add_second(InputDevice::Gamepad(gamepad))
        });
        let two = players(&app);
        disconnect(&mut app, gamepad);
        assert_eq!(players(&app), two);
        connect(&mut app, gamepad, "test");
        assert_eq!(players(&app), two);
        disconnect(&mut app, gamepad);

        let returned = connect_gamepad(&mut app);
        press_key(&mut app, KeyCode::KeyW);
        assert_eq!(players(&app), two, "not used yet");
        press_button(&mut app, returned, GamepadButton::South);
        assert_eq!(
            players(&app),
            LocalPlayers::Two {
                first: KEYBOARD,
                second: InputDevice::Gamepad(returned),
            }
        );
        let old_is_gone = app.world().get_entity(gamepad).is_err();
        assert_eq!(old_is_gone, NEW_ENTITY_ON_RECONNECT);

        disconnect(&mut app, returned);
        app.insert_state(GameState::BaseStation);
        app.update();
        app.update();
        assert_eq!(players(&app), LocalPlayers::One(KEYBOARD));
    }

    /// Two players on gamepads of different models in a match, who both lost theirs.
    fn app_with_two_lost_gamepads() -> (App, [Entity; 2]) {
        let mut app = app();
        app.insert_state(GameState::Match);
        let gamepads = ["one", "other"].map(|name| connect_model(&mut app, name));
        let [first, second] = gamepads.map(InputDevice::Gamepad);
        change_roster(&mut app, |roster| {
            roster.take_over(first);
            roster.add_second(second);
        });
        for gamepad in gamepads {
            disconnect(&mut app, gamepad);
        }
        (app, gamepads)
    }

    #[test]
    fn a_gamepad_goes_to_the_player_who_lost_one_of_its_model() {
        let (mut app, [first, _]) = app_with_two_lost_gamepads();
        let other = connect_model(&mut app, "other");
        set_stick(&mut app, other, 0.9);
        let [first, other] = [first, other].map(InputDevice::Gamepad);
        let two = LocalPlayers::Two {
            first,
            second: other,
        };
        assert_eq!(players(&app), two);
        let third = connect_model(&mut app, "third");
        press_button(&mut app, third, GamepadButton::South);
        let two = LocalPlayers::Two {
            first: InputDevice::Gamepad(third),
            second: other,
        };
        assert_eq!(players(&app), two, "any model, if none fits");
        let fourth = connect_model(&mut app, "one");
        press_button(&mut app, fourth, GamepadButton::South);
        assert_eq!(players(&app), two, "nobody is without");
    }

    fn choose_layout(app: &mut App, gamepad: Entity, layout: ButtonLayout) {
        app.world_mut()
            .entity_mut(gamepad)
            .insert(LayoutChoice::Chosen(layout));
        app.update();
    }

    /// A menu with one focused button that counts how often it was activated.
    fn app_with_counting_button() -> App {
        let mut app = app();
        app.init_resource::<Activations>();
        let button = app
            .world_mut()
            .spawn(ui::MenuItem)
            .observe(|_: On<Activate>, mut count: ResMut<Activations>| count.0 += 1)
            .id();
        app.world_mut()
            .resource_mut::<InputFocus>()
            .set(button, FocusCause::Navigated);
        app
    }

    fn activations(app: &App) -> usize {
        app.world().resource::<Activations>().0
    }

    #[test]
    fn confirm_and_cancel_act_in_a_menu_on_each_layout() {
        for layout in [
            ButtonLayout::Xbox,
            ButtonLayout::Nintendo,
            ButtonLayout::PlayStation,
        ] {
            let mut app = app_with_counting_button();
            let gamepad = connect_gamepad(&mut app);
            choose_layout(&mut app, gamepad, layout);
            let confirm = layout.position(PadButton::Confirm);
            let cancel = layout.position(PadButton::Cancel);
            press_button(&mut app, gamepad, confirm);
            assert_eq!(activations(&app), 0, "{layout:?} only takes over");
            press_button(&mut app, gamepad, cancel);
            assert_eq!(activations(&app), 0, "{layout:?}");
            press_button(&mut app, gamepad, confirm);
            assert_eq!(activations(&app), 1, "{layout:?}");

            change_roster(&mut app, Roster::start_adding_second);
            let player = InputDevice::Gamepad(gamepad);
            press_button(&mut app, gamepad, confirm);
            assert_eq!(
                players(&app),
                LocalPlayers::AddingSecond { first: player },
                "{layout:?}"
            );
            press_button(&mut app, gamepad, cancel);
            assert_eq!(players(&app), LocalPlayers::One(player), "{layout:?}");
        }
    }

    #[test]
    fn a_button_held_as_it_becomes_confirm_waits_for_its_release() {
        let mut app = app_with_counting_button();
        let gamepad = connect_gamepad(&mut app);
        press_button(&mut app, gamepad, GamepadButton::South);
        set_button(&mut app, gamepad, GamepadButton::East, 1.0);
        choose_layout(&mut app, gamepad, ButtonLayout::Nintendo);
        app.update();
        assert_eq!(activations(&app), 0);
        set_button(&mut app, gamepad, GamepadButton::East, 0.0);
        press_button(&mut app, gamepad, GamepadButton::East);
        assert_eq!(activations(&app), 1);
    }
}
