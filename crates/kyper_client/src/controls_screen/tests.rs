//! The screen at the base station with its real input: BEI, the focus, the button widgets and the
//! takeover of devices.

use std::time::Duration;

use bevy::input::{
    ButtonState, InputPlugin,
    gamepad::{
        GamepadConnection, GamepadConnectionEvent, RawGamepadButtonChangedEvent, RawGamepadEvent,
    },
    keyboard::{Key, KeyboardInput, NativeKey},
    mouse::MouseButtonInput,
};
use bevy::input_focus::{InputDispatchPlugin, InputFocusPlugin};
use bevy::state::app::StatesPlugin;
use bevy::time::TimeUpdateStrategy;
use bevy::ui_widgets::ButtonPlugin;
use bevy::window::PrimaryWindow;
use bevy_enhanced_input::prelude::EnhancedInputPlugin;

use super::*;
use crate::base_station::click::click;
use crate::bindings::{BoundInput, ShipAction, ShipBindings};
use crate::device_takeover;
use crate::match_menu::MatchMenu;

const KEYBOARD: InputDevice = InputDevice::KeyboardMouse;
const XBOX: BindingSet = BindingSet::Gamepad(ButtonLayout::Xbox);
const FRAME: Duration = Duration::from_millis(100);

/// How often a button without tabs around it was activated, and the back button pressed.
#[derive(Resource, Default)]
struct MenuPresses {
    confirmed: usize,
    back: usize,
}

/// How often the page was switched, and the tabs behind it.
#[derive(Resource, Default)]
struct TabSwitches(usize);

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
    .insert_resource(TimeUpdateStrategy::ManualDuration(FRAME))
    .init_asset::<Font>()
    .init_asset::<Image>()
    .insert_state(GameState::BaseStation)
    .insert_state(MatchState::Idle)
    .add_sub_state::<MatchMenu>()
    .init_resource::<SteeringByDevice>()
    .init_resource::<TabSwitches>()
    .add_observer(|_: On<ui::SwitchTab>, mut switches: ResMut<TabSwitches>| switches.0 += 1)
    .add_plugins((device_takeover::plugin, ui::plugin, plugin));
    app.world_mut().spawn((Window::default(), PrimaryWindow));
    app.finish();
    app.update();
    app
}

/// The screen opened by a player on a controller.
fn app_with_controller() -> (App, Entity) {
    let mut app = app();
    let gamepad = app.world_mut().spawn_empty().id();
    app.world_mut().write_message(GamepadConnectionEvent::new(
        gamepad,
        GamepadConnection::Connected {
            name: "test".into(),
            vendor_id: None,
            product_id: None,
        },
    ));
    app.update();
    tap(&mut app, gamepad, GamepadButton::DPadUp);
    open(&mut app, InputDevice::Gamepad(gamepad));
    (app, gamepad)
}

fn open(app: &mut App, viewer: InputDevice) {
    app.world_mut()
        .resource_mut::<ControlsScreen>()
        .open(viewer);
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

fn tap(app: &mut App, gamepad: Entity, button: GamepadButton) {
    set_button(app, gamepad, button, 1.0);
    set_button(app, gamepad, button, 0.0);
}

fn set_key(app: &mut App, key_code: KeyCode, state: ButtonState) {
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

fn tap_key(app: &mut App, key: KeyCode) {
    set_key(app, key, ButtonState::Pressed);
    set_key(app, key, ButtonState::Released);
}

fn focus_on(app: &mut App, action: ShipAction) {
    let world = app.world_mut();
    let row = world
        .query::<(Entity, &ControlRow)>()
        .iter(world)
        .find(|(_, row)| row.0 == ListedControl::Action(action))
        .map(|(row, _)| row)
        .expect("the action is listed");
    world
        .resource_mut::<InputFocus>()
        .set(row, FocusCause::Navigated);
    app.update();
}

fn focused(app: &App) -> Option<ListedControl> {
    let focused = app.world().resource::<InputFocus>().get()?;
    Some(app.world().get::<ControlRow>(focused)?.0)
}

fn input(app: &App, set: BindingSet, action: ShipAction) -> Option<BoundInput> {
    app.world()
        .resource::<SavedControls>()
        .bindings(set)
        .input(action)
}

fn opened(app: &App) -> &OpenControls {
    let screen = app.world().resource::<ControlsScreen>();
    screen.opened().expect("the screen is open")
}

fn waits(app: &App) -> bool {
    matches!(opened(app).capture, Capture::Waiting { .. })
}

fn is_default(app: &App, set: BindingSet) -> bool {
    app.world().resource::<SavedControls>().bindings(set) == ShipBindings::defaults(set)
}

#[test]
fn it_opens_on_the_page_of_the_device_in_use() {
    let (app, _) = app_with_controller();
    assert_eq!(opened(&app).page, ControlsPage::Controller);
    // The first row that can be changed.
    let first = ListedControl::Action(ShipAction::HoldHeading);
    assert_eq!(focused(&app), Some(first));

    let mut app = self::app();
    open(&mut app, KEYBOARD);
    assert_eq!(opened(&app).page, ControlsPage::KeyboardMouse);
    tap_key(&mut app, ui::NEXT_TAB_KEY);
    assert_eq!(opened(&app).page, ControlsPage::Controller);
}

#[test]
fn the_next_button_takes_the_action() {
    let (mut app, gamepad) = app_with_controller();
    focus_on(&mut app, ShipAction::Brake);
    tap(&mut app, gamepad, GamepadButton::South);
    assert!(waits(&app));
    // Nothing else has it.
    tap(&mut app, gamepad, GamepadButton::Mode);
    let mode = BoundInput::Pad(GamepadButton::Mode);
    assert_eq!(input(&app, XBOX, ShipAction::Brake), Some(mode));
    assert_eq!(opened(&app).capture, Capture::Off);
    let news = opened(&app).news.to_string();
    assert_eq!(news, "BRAKE IS ON [HOME] NOW. ");
}

/// Confirm, cancel, the d-pad and the shoulder buttons are assigned like any other, and none of
/// them works the menu as well.
#[test]
fn the_press_that_assigns_does_nothing_else() {
    for button in [
        GamepadButton::South,
        GamepadButton::East,
        GamepadButton::DPadDown,
        GamepadButton::RightTrigger,
        GamepadButton::West,
        GamepadButton::North,
    ] {
        let (mut app, gamepad) = app_with_controller();
        focus_on(&mut app, ShipAction::Fire);
        tap(&mut app, gamepad, GamepadButton::South);
        assert!(waits(&app));
        set_button(&mut app, gamepad, button, 1.0);
        assert_eq!(
            input(&app, XBOX, ShipAction::Fire),
            Some(BoundInput::Pad(button))
        );
        // Also not while it is held on.
        for _ in 0..10 {
            app.update();
        }
        set_button(&mut app, gamepad, button, 0.0);
        app.update();
        assert_eq!(opened(&app).capture, Capture::Off, "{button:?}");
        let fire = ListedControl::Action(ShipAction::Fire);
        assert_eq!(focused(&app), Some(fire), "{button:?}");
        assert_eq!(app.world().resource::<TabSwitches>().0, 0, "{button:?}");
        // From then on it works the menu again.
        tap(&mut app, gamepad, GamepadButton::South);
        assert!(waits(&app), "{button:?}");
    }
}

#[test]
fn an_input_in_use_swaps_and_the_screen_says_so() {
    let (mut app, gamepad) = app_with_controller();
    focus_on(&mut app, ShipAction::Fire);
    tap(&mut app, gamepad, GamepadButton::South);
    tap(&mut app, gamepad, GamepadButton::LeftThumb);
    let right_trigger = BoundInput::Pad(GamepadButton::RightTrigger2);
    assert_eq!(input(&app, XBOX, ShipAction::Brake), Some(right_trigger));
    assert_eq!(
        opened(&app).news.to_string(),
        "FIRE IS ON [LEFT STICK CLICK] NOW. SWAPPED WITH BRAKE, NOW ON [RT]."
    );
    // Old news once the focus moves on.
    tap(&mut app, gamepad, GamepadButton::DPadDown);
    focus_on(&mut app, ShipAction::Interact);
    assert!(opened(&app).news.is_empty());
}

#[test]
fn a_row_and_the_page_reset() {
    let (mut app, gamepad) = app_with_controller();
    for (action, button) in [
        (ShipAction::Fire, GamepadButton::LeftThumb),
        (ShipAction::Beam, GamepadButton::RightThumb),
    ] {
        focus_on(&mut app, action);
        tap(&mut app, gamepad, GamepadButton::South);
        tap(&mut app, gamepad, button);
    }
    focus_on(&mut app, ShipAction::Fire);
    // The quick move button.
    tap(&mut app, gamepad, GamepadButton::West);
    let bindings = app.world().resource::<SavedControls>().bindings(XBOX);
    assert!(!bindings.is_changed(ShipAction::Fire) && !bindings.is_changed(ShipAction::Brake));
    assert!(bindings.is_changed(ShipAction::Beam));

    let world = app.world_mut();
    let button = world
        .query_filtered::<Entity, With<ResetAllButton>>()
        .single(world)
        .unwrap();
    world
        .resource_mut::<InputFocus>()
        .set(button, FocusCause::Navigated);
    tap(&mut app, gamepad, GamepadButton::South);
    assert!(is_default(&app, XBOX));
}

/// Start, Escape and time end the wait, and leave the screen open.
#[test]
fn the_wait_ends_without_a_change() {
    let (mut app, gamepad) = app_with_controller();
    let wait = |app: &mut App| {
        // The key took over.
        tap(app, gamepad, GamepadButton::Mode);
        focus_on(app, ShipAction::Fire);
        tap(app, gamepad, GamepadButton::South);
        assert!(waits(app));
    };
    wait(&mut app);
    tap(&mut app, gamepad, MENU_BUTTON);
    assert_eq!(opened(&app).capture, Capture::Off);
    wait(&mut app);
    tap_key(&mut app, MENU_KEY);
    app.update();
    assert_eq!(opened(&app).capture, Capture::Off);
    wait(&mut app);
    for _ in 0..(capture::WAIT_SECS / FRAME.as_secs_f32()) as usize {
        app.update();
    }
    assert_eq!(opened(&app).capture, Capture::Off);
    assert!(is_default(&app, XBOX));

    // Now that it doesn't wait, cancel leaves the screen.
    tap(&mut app, gamepad, GamepadButton::East);
    assert!(app.world().resource::<ControlsScreen>().opened().is_none());
    let world = app.world_mut();
    assert_eq!(world.query::<&ControlsRoot>().iter(world).count(), 0);
}

/// A player on the keyboard changes the controller's buttons, and stays on the keyboard.
#[test]
fn the_press_takes_no_device_over() {
    let (mut app, gamepad) = app_with_controller();
    tap_key(&mut app, KeyCode::KeyW);
    let players = |app: &App| app.world().resource::<Roster>().local_players();
    assert_eq!(players(&app), LocalPlayers::One(KEYBOARD));
    focus_on(&mut app, ShipAction::Beacon);
    tap_key(&mut app, KeyCode::Enter);
    assert!(waits(&app));
    // A key is for the other page.
    tap_key(&mut app, KeyCode::KeyG);
    assert!(waits(&app));
    tap(&mut app, gamepad, GamepadButton::Select);
    let select = BoundInput::Pad(GamepadButton::Select);
    assert_eq!(input(&app, XBOX, ShipAction::Beacon), Some(select));
    assert_eq!(players(&app), LocalPlayers::One(KEYBOARD));
}

#[test]
fn keys_and_mouse_buttons_take_actions() {
    let mut app = app();
    open(&mut app, KEYBOARD);
    for key in [KeyCode::KeyG, KeyCode::Enter] {
        focus_on(&mut app, ShipAction::Brake);
        tap_key(&mut app, KeyCode::Enter);
        assert!(waits(&app), "{key:?}");
        tap_key(&mut app, key);
        app.update();
        let brake = input(&app, BindingSet::KeyboardMouse, ShipAction::Brake);
        assert_eq!(brake, Some(BoundInput::Key(key)));
        assert_eq!(opened(&app).capture, Capture::Off, "{key:?}");
    }
    tap_key(&mut app, KeyCode::Enter);
    for state in [ButtonState::Pressed, ButtonState::Released] {
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Back,
            state,
            window: Entity::PLACEHOLDER,
        });
        app.update();
    }
    let brake = input(&app, BindingSet::KeyboardMouse, ShipAction::Brake);
    assert_eq!(brake, Some(BoundInput::Mouse(MouseButton::Back)));
    assert_eq!(opened(&app).capture, Capture::Off);
}

/// With the mouse alone: a click on a row, a click as its new input, and one on RESET. The shield
/// keeps the second one off the row under it.
#[test]
fn the_mouse_changes_and_resets() {
    let mut app = app();
    open(&mut app, KEYBOARD);
    focus_on(&mut app, ShipAction::Brake);
    let row = app.world().resource::<InputFocus>().get().unwrap();
    let shield = |app: &mut App| {
        let world = app.world_mut();
        let mut shields = world.query_filtered::<&Node, With<MouseShield>>();
        shields.single(world).unwrap().display
    };
    assert_eq!(shield(&mut app), Display::None);
    click(&mut app, row);
    app.update();
    assert!(waits(&app));
    assert_eq!(shield(&mut app), Display::Flex);
    for (state, display) in [
        (ButtonState::Pressed, Display::Flex),
        (ButtonState::Released, Display::None),
    ] {
        app.world_mut().write_message(MouseButtonInput {
            button: MouseButton::Left,
            state,
            window: Entity::PLACEHOLDER,
        });
        app.update();
        assert_eq!(shield(&mut app), display);
    }
    let keyboard = BindingSet::KeyboardMouse;
    let left = BoundInput::Mouse(MouseButton::Left);
    assert_eq!(input(&app, keyboard, ShipAction::Brake), Some(left));

    let children = app.world().get::<Children>(row).unwrap();
    let reset = children
        .iter()
        .find(|&part| app.world().get::<RowPart>(part) == Some(&RowPart::Reset))
        .unwrap();
    click(&mut app, reset);
    app.update();
    assert!(!waits(&app));
    assert!(is_default(&app, keyboard));
}

/// Fixed rows have the focus, but nothing to change.
#[test]
fn a_fixed_row_doesnt_wait() {
    let (mut app, gamepad) = app_with_controller();
    let world = app.world_mut();
    let row = world
        .query::<(Entity, &ControlRow)>()
        .iter(world)
        .find(|(_, row)| matches!(row.0, ListedControl::Fixed(_)))
        .map(|(row, _)| row)
        .unwrap();
    world
        .resource_mut::<InputFocus>()
        .set(row, FocusCause::Navigated);
    app.update();
    tap(&mut app, gamepad, GamepadButton::South);
    assert_eq!(opened(&app).capture, Capture::Off);
}

/// Without tabs on the screen, E confirms and Q goes back, once a press; with them, they switch.
#[test]
fn e_and_q_confirm_and_go_back_where_there_are_no_tabs() {
    let mut app = app();
    app.init_resource::<MenuPresses>()
        .add_observer(|_: On<ui::GoBack>, mut presses: ResMut<MenuPresses>| presses.back += 1);
    let button = app
        .world_mut()
        .spawn(ui::MenuItem)
        .observe(|_: On<Activate>, mut presses: ResMut<MenuPresses>| presses.confirmed += 1)
        .id();
    app.world_mut()
        .resource_mut::<InputFocus>()
        .set(button, FocusCause::Navigated);
    app.update();
    let presses = |app: &App| {
        let presses = app.world().resource::<MenuPresses>();
        let switches = app.world().resource::<TabSwitches>().0;
        (presses.confirmed, presses.back, switches)
    };
    tap_key(&mut app, ui::INTERACT_KEY);
    assert_eq!(presses(&app), (1, 0, 0));
    tap_key(&mut app, ui::BACK_KEY);
    assert_eq!(presses(&app), (1, 1, 0));
    app.world_mut().spawn(ui::Tabbed);
    tap_key(&mut app, ui::INTERACT_KEY);
    tap_key(&mut app, ui::BACK_KEY);
    assert_eq!(presses(&app), (1, 1, 2));
}
