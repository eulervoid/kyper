//! The in-match menu, opened with Start on a gamepad or Escape on the keyboard, one page:
//! Continue, Exit (to the base station, without results; a player who joined another game
//! leaves it, and their ship stays behind as a derelict), the preferences and the way to the
//! controls screen, which shows the opener's device (`controls_screen`).
//!
//! Either local player opens it with their own device; it covers every view, and whoever
//! opened it navigates it. Start or Escape on any local device closes it again, as does
//! the cancel button or Q. While it is open the ships get neutral input, and once it closes
//! their buttons stay off until released ([`ShipInputGate`]).
//!
//! A local match pauses under the menu: virtual time stops, and with it the fixed-step
//! sim (timer and deadlines are ticks), physics, effects and sound. A networked match
//! can't pause: the menu only overlays it ([`MenuMode`]).

use bevy::{
    input_focus::{FocusCause, InputFocus},
    prelude::*,
    ui_widgets::Activate,
};
use kyper_sim::prelude::*;

use crate::button_labels::{ButtonCaps, ButtonLayout, ButtonLayouts};
use crate::controls_screen::{self, ControlsButton, ControlsHost, ControlsScreen};
use crate::device_takeover::{DeviceReplaced, DeviceTakeover};
use crate::headline::{HeadlineKind, HeadlineSize, headline};
use crate::input::{PlayerController, ShipInputGate};
use crate::key_hints::{KeyHint, hint_line};
use crate::preferences::spawn_preference_rows;
use crate::prompt::PromptText;
use crate::roster::{InputDevice, LocalPlayers, Roster};
use crate::ui::{self, DefaultFocus, GAP, Stepper, TEXT_SIZE, UiFont, colors};
use crate::{GameState, net};

/// Opens and closes the menu.
pub const MENU_KEY: KeyCode = KeyCode::Escape;
pub const MENU_BUTTON: GamepadButton = GamepadButton::Start;
const MENU_WIDTH: f32 = 640.0;
const ACTIONS_WIDTH: f32 = 250.0;

pub fn plugin(app: &mut App) {
    app.add_sub_state::<MatchMenu>()
        .add_systems(
            Update,
            toggle_menu
                // The controls screen closes first.
                .run_if(not(controls_screen::is_open))
                .run_if(in_state(GameState::Match))
                .run_if(in_state(MatchState::Running)),
        )
        .add_systems(
            PreUpdate,
            follow_takeover
                .run_if(resource_changed::<Roster>)
                .run_if(resource_exists::<State<MatchMenu>>)
                .after(DeviceTakeover),
        )
        .add_systems(
            Update,
            (show_menu.run_if(state_changed::<MatchMenu>), restore_focus)
                .chain()
                .before(ui::focus_default_item),
        )
        .add_systems(
            Update,
            show_key_hints.run_if(resource_exists::<State<MatchMenu>>),
        )
        .add_systems(OnEnter(MatchState::Running), open_from_env)
        .add_systems(Update, pause_local_match);
}

/// The in-match menu. Exists only while a match is running.
#[derive(SubStates, Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
#[source(MatchState = MatchState::Running)]
pub enum MatchMenu {
    #[default]
    Closed,
    Open {
        /// The device of the player who opened it, who navigates it.
        opener: InputDevice,
        mode: MenuMode,
    },
}

/// What the open menu does to the match.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuMode {
    /// A local match (the sim runs here) pauses under the menu.
    Pause,
    /// A networked match goes on under the menu; the local ships fly on with neutral input.
    Overlay,
}

impl MenuMode {
    fn for_session(session: net::Session) -> Self {
        match session {
            net::Session::Local => MenuMode::Pause,
            net::Session::Join { .. } => MenuMode::Overlay,
        }
    }
}

/// A menu press from a local player's device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MenuPress {
    /// Start / Escape: opens the menu, or closes it.
    Menu,
    /// The cancel button / Q: closes it.
    Back,
}

impl MatchMenu {
    fn after(self, press: MenuPress, device: InputDevice, mode: MenuMode) -> Self {
        match (self, press) {
            (MatchMenu::Closed, MenuPress::Menu) => MatchMenu::Open {
                opener: device,
                mode,
            },
            (MatchMenu::Closed, MenuPress::Back)
            | (MatchMenu::Open { .. }, MenuPress::Menu | MenuPress::Back) => MatchMenu::Closed,
        }
    }
}

/// `KYPER_MENU=1` opens the menu as the match starts, for screenshots.
fn open_from_env(
    session: Res<net::Session>,
    roster: Res<Roster>,
    mut next_menu: ResMut<NextState<MatchMenu>>,
) {
    if std::env::var("KYPER_MENU").is_ok_and(|value| value == "1") {
        next_menu.set(MatchMenu::Open {
            opener: roster.first_device(),
            mode: MenuMode::for_session(*session),
        });
    }
}

/// A player who is alone goes on in the menu with the device they took over with, one of two with
/// the gamepad that replaced their lost one.
fn follow_takeover(
    roster: Res<Roster>,
    mut replaced: MessageReader<DeviceReplaced>,
    menu: Res<State<MatchMenu>>,
    mut next_menu: ResMut<NextState<MatchMenu>>,
) {
    let MatchMenu::Open { opener, mode } = *menu.get() else {
        return;
    };
    let device = match roster.local_players() {
        LocalPlayers::One(device) => device,
        LocalPlayers::AddingSecond { .. } => opener,
        LocalPlayers::Two { .. } => replaced
            .read()
            .fold(opener, |device, replaced| replaced.follow(device)),
    };
    if device != opener {
        next_menu.set(MatchMenu::Open {
            opener: device,
            mode,
        });
    }
}

/// Start / Escape and the cancel button / Q from the local players' devices. That is the one their
/// ships' actions are bound for: the press that changes a gamepad's type still counts as what it
/// was, so it doesn't also close the menu.
pub(crate) fn toggle_menu(
    keys: Res<ButtonInput<KeyCode>>,
    gamepads: Query<&Gamepad>,
    controllers: Query<(&InputDevice, &ButtonLayout), With<PlayerController>>,
    session: Res<net::Session>,
    menu: Res<State<MatchMenu>>,
    mut next_menu: ResMut<NextState<MatchMenu>>,
) {
    let press = |device: InputDevice, layout: ButtonLayout| match device {
        InputDevice::KeyboardMouse if keys.just_pressed(MENU_KEY) => Some(MenuPress::Menu),
        InputDevice::KeyboardMouse => keys.just_pressed(ui::BACK_KEY).then_some(MenuPress::Back),
        InputDevice::Gamepad(gamepad) => {
            let gamepad = gamepads.get(gamepad).ok()?;
            if gamepad.just_pressed(MENU_BUTTON) {
                Some(MenuPress::Menu)
            } else {
                gamepad
                    .just_pressed(layout.position(ui::BACK_BUTTON))
                    .then_some(MenuPress::Back)
            }
        }
    };
    let mut current = *menu.get();
    for (&device, &layout) in &controllers {
        if let Some(press) = press(device, layout) {
            current = current.after(press, device, MenuMode::for_session(*session));
        }
    }
    if current != *menu.get() {
        next_menu.set(current);
    }
}

/// Everything shown while the menu is open: the screen, which covers all views (on the
/// composite camera), and the opener's menu controller.
#[derive(Component)]
struct MenuScreen;

/// The line that names the buttons.
#[derive(Component)]
struct KeyHintLine;

/// The place among the menu's items that had the focus before the menu was put up anew for
/// another device.
#[derive(Component)]
struct FocusedBefore(usize);

/// Puts the menu up or takes it down, and gates the ships' input.
fn show_menu(
    mut commands: Commands,
    menu: Option<Res<State<MatchMenu>>>,
    font: Res<UiFont>,
    layouts: ButtonLayouts,
    roster: Res<Roster>,
    screens: Query<Entity, With<MenuScreen>>,
    mut gates: Query<&mut ShipInputGate>,
    focus: Res<InputFocus>,
    children: Query<&Children>,
    items: Query<(), With<ui::MenuItem>>,
) {
    let focused_before = screens.iter().find_map(|screen| {
        children
            .iter_descendants_depth_first(screen)
            .filter(|&descendant| items.contains(descendant))
            .position(|item| focus.get() == Some(item))
    });
    for screen in &screens {
        commands.entity(screen).despawn();
    }
    let Some(menu) = menu else { return };
    let MatchMenu::Open { opener, mode } = *menu.get() else {
        for mut gate in &mut gates {
            if *gate == ShipInputGate::Blocked {
                *gate = ShipInputGate::AwaitingRelease;
            }
        }
        return;
    };
    for mut gate in &mut gates {
        gate.set_if_neq(ShipInputGate::Blocked);
    }

    ui::spawn_menu_controller(&mut commands, opener, layouts.of_device(opener))
        .insert((MenuScreen, DespawnOnExit(MatchState::Running)));

    let font = &*font;
    let player = roster
        .local_devices()
        .position(|device| device == opener)
        .map_or(1, |index| index + 1);
    // Leaving gives a local loadout back, as there are no results; a server keeps the ship.
    let (title, exit_note) = match mode {
        MenuMode::Pause => (
            "PAUSED",
            "YOU GET YOUR SHIP AND WHAT YOU TOOK IN BACK, BUT NOT WHAT YOU FOUND.",
        ),
        MenuMode::Overlay => (
            "MENU",
            "THE MATCH GOES ON. LEAVE IT AND YOU LOSE YOUR SHIP AND WHAT IT CARRIES.",
        ),
    };
    let mut screen = commands.spawn_empty();
    if let Some(place) = focused_before {
        screen.insert(FocusedBefore(place));
    }
    screen
        .insert((
            Name::new("Match menu"),
            MenuScreen,
            ControlsHost,
            DespawnOnExit(MatchState::Running),
            ui::screen(),
            // Dims the game.
            BackgroundColor(colors::GAME_DIMMER),
        ))
        .with_children(|screen| {
            screen.spawn(ui::panel(MENU_WIDTH)).with_children(|panel| {
                panel.spawn((
                    Node {
                        justify_content: JustifyContent::SpaceBetween,
                        align_items: AlignItems::Center,
                        ..default()
                    },
                    children![
                        headline(
                            title,
                            HeadlineKind::Words,
                            HeadlineSize::Title,
                            colors::TEXT
                        ),
                        font.text(
                            format!("P{player} {}", ui::device_name(opener)),
                            TEXT_SIZE,
                            colors::LOCAL_PLAYER
                        ),
                    ],
                ));
                panel.spawn(ui::rule());
                panel
                    .spawn(Node {
                        column_gap: px(GAP * 4.0),
                        ..default()
                    })
                    .with_children(|body| {
                        body.spawn(Node {
                            width: px(ACTIONS_WIDTH),
                            flex_shrink: 0.0,
                            flex_direction: FlexDirection::Column,
                            row_gap: px(GAP),
                            ..default()
                        })
                        .with_children(|actions| {
                            actions
                                .spawn((DefaultFocus, ui::menu_button(font, "Continue")))
                                .observe(close_menu);
                            actions
                                .spawn(ui::menu_button(font, "Exit to base station"))
                                .observe(exit_match);
                            actions.spawn(font.text(exit_note, TEXT_SIZE, colors::SECONDARY_TEXT));
                        });
                        body.spawn(Node {
                            flex_grow: 1.0,
                            flex_basis: px(0),
                            flex_direction: FlexDirection::Column,
                            row_gap: px(GAP),
                            ..default()
                        })
                        .with_children(|settings| {
                            settings.spawn(font.label("Settings"));
                            settings
                                .spawn(Node {
                                    flex_direction: FlexDirection::Column,
                                    ..default()
                                })
                                .with_children(|rows| spawn_preference_rows(rows, font));
                            settings
                                .spawn((ControlsButton, ui::menu_button(font, "Controls")))
                                .observe(open_controls);
                        });
                    });
                panel.spawn(ui::rule());
                panel.spawn((
                    KeyHintLine,
                    PromptText::default(),
                    font.text("", TEXT_SIZE, colors::EMPHASIS),
                ));
            });
        });
}

/// Names what the buttons do with what has the focus, and what closes the menu.
fn show_key_hints(
    menu: Res<State<MatchMenu>>,
    focus: Res<InputFocus>,
    steppers: Query<&Stepper>,
    caps: ButtonCaps,
    mut lines: Query<&mut PromptText, With<KeyHintLine>>,
) {
    let MatchMenu::Open { opener, .. } = *menu.get() else {
        return;
    };
    let stepper = focus.get().and_then(|focused| steppers.get(focused).ok());
    let hints = stepper.map(|stepper| stepper.hint()).into_iter();
    let shown = hint_line(hints.chain([KeyHint::Back("CONTINUE")]), opener, &caps);
    for mut line in &mut lines {
        line.set_if_neq(shown.clone());
    }
}

fn restore_focus(
    mut commands: Commands,
    screens: Query<(Entity, &FocusedBefore)>,
    children: Query<&Children>,
    items: Query<(), With<ui::MenuItem>>,
    mut focus: ResMut<InputFocus>,
) {
    for (screen, &FocusedBefore(place)) in &screens {
        let item = children
            .iter_descendants_depth_first(screen)
            .filter(|&descendant| items.contains(descendant))
            .nth(place);
        if let Some(item) = item {
            focus.set(item, FocusCause::Navigated);
        }
        commands.entity(screen).remove::<FocusedBefore>();
    }
}

fn open_controls(
    _: On<Activate>,
    menu: Res<State<MatchMenu>>,
    mut controls: ResMut<ControlsScreen>,
) {
    if let MatchMenu::Open { opener, .. } = *menu.get() {
        controls.open(opener);
    }
}

fn close_menu(_: On<Activate>, mut next_menu: ResMut<NextState<MatchMenu>>) {
    next_menu.set(MatchMenu::Closed);
}

/// Leaves the match without results: the sim ends it without writing `MatchResults`. A
/// game that joined leaves the server too (and stops it if it started it).
fn exit_match(
    _: On<Activate>,
    mut session: ResMut<net::Session>,
    mut next_match: ResMut<NextState<MatchState>>,
    mut next_state: ResMut<NextState<GameState>>,
    mut commands: Commands,
) {
    if let net::Session::Join { .. } = *session {
        net::leave(&mut commands, &mut session);
    }
    next_match.set(MatchState::Idle);
    next_state.set(GameState::BaseStation);
}

/// Virtual time stops while the menu pauses the match; sound follows it (`audio`).
fn pause_local_match(menu: Option<Res<State<MatchMenu>>>, mut time: ResMut<Time<Virtual>>) {
    let paused = matches!(
        menu.map(|menu| *menu.get()),
        Some(MatchMenu::Open {
            mode: MenuMode::Pause,
            ..
        })
    );
    match (paused, time.is_paused()) {
        (true, false) => time.pause(),
        (false, true) => time.unpause(),
        (true, true) | (false, false) => {}
    }
}

#[cfg(test)]
mod tests {
    use bevy::input::{
        InputPlugin,
        gamepad::{
            GamepadConnection, GamepadConnectionEvent, RawGamepadButtonChangedEvent,
            RawGamepadEvent,
        },
    };
    use bevy::state::app::StatesPlugin;

    use super::*;
    use crate::button_labels::{LayoutChoice, PadButton};

    const PAD: InputDevice = InputDevice::Gamepad(Entity::PLACEHOLDER);

    const OPEN: MatchMenu = MatchMenu::Open {
        opener: PAD,
        mode: MenuMode::Pause,
    };

    #[test]
    fn either_player_opens_and_closes_the_menu() {
        let press = |menu: MatchMenu, press, device| menu.after(press, device, MenuMode::Pause);
        assert_eq!(press(MatchMenu::Closed, MenuPress::Menu, PAD), OPEN);
        let other = InputDevice::KeyboardMouse;
        assert_eq!(press(OPEN, MenuPress::Menu, other), MatchMenu::Closed);
        assert_eq!(press(OPEN, MenuPress::Back, PAD), MatchMenu::Closed);
        // The cancel button holds the heading in a match, it doesn't open the menu.
        assert_eq!(
            press(MatchMenu::Closed, MenuPress::Back, PAD),
            MatchMenu::Closed
        );
    }

    #[test]
    fn only_a_local_match_pauses() {
        assert_eq!(MenuMode::for_session(net::Session::Local), MenuMode::Pause);
        assert_eq!(
            MenuMode::for_session(net::Session::Join {
                client: Entity::PLACEHOLDER
            }),
            MenuMode::Overlay
        );
    }

    /// The menu open in a match for a player on a gamepad, whose confirm button is pressed on
    /// a row that changes the type of their controller in the same frame. Returns the app and the pad.
    fn app_with_open_menu(bound: ButtonLayout, chosen: ButtonLayout) -> (App, Entity) {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, StatesPlugin, InputPlugin))
            .insert_state(GameState::Match)
            .insert_state(MatchState::Running)
            .insert_resource(net::Session::Local)
            .add_sub_state::<MatchMenu>()
            .add_systems(Update, toggle_menu);
        let gamepad = app.world_mut().spawn_empty().id();
        app.world_mut().write_message(GamepadConnectionEvent::new(
            gamepad,
            GamepadConnection::Connected {
                name: "test".into(),
                vendor_id: None,
                product_id: None,
            },
        ));
        let device = InputDevice::Gamepad(gamepad);
        app.world_mut().spawn((PlayerController, device, bound));
        app.world_mut()
            .resource_mut::<NextState<MatchMenu>>()
            .set(MatchMenu::Open {
                opener: device,
                mode: MenuMode::Pause,
            });
        app.update();
        app.world_mut()
            .entity_mut(gamepad)
            .insert(LayoutChoice::Chosen(chosen));
        (app, gamepad)
    }

    fn closes_with(app: &mut App, gamepad: Entity, button: GamepadButton) -> bool {
        app.world_mut()
            .write_message(RawGamepadEvent::Button(RawGamepadButtonChangedEvent::new(
                gamepad, button, 1.0,
            )));
        app.update();
        app.update();
        *app.world().resource::<State<MatchMenu>>().get() == MatchMenu::Closed
    }

    #[test]
    fn only_cancel_closes_the_menu_on_each_layout() {
        for layout in [
            ButtonLayout::Xbox,
            ButtonLayout::Nintendo,
            ButtonLayout::PlayStation,
        ] {
            let (mut app, gamepad) = app_with_open_menu(layout, layout);
            let confirm = layout.position(PadButton::Confirm);
            assert!(!closes_with(&mut app, gamepad, confirm), "{layout:?}");
            let cancel = layout.position(PadButton::Cancel);
            assert!(closes_with(&mut app, gamepad, cancel), "{layout:?}");
        }
    }

    #[test]
    fn the_menu_follows_the_gamepad_that_replaced_its_openers() {
        let (mut app, lost) = app_with_open_menu(ButtonLayout::Xbox, ButtonLayout::Xbox);
        let replacement = InputDevice::Gamepad(app.world_mut().spawn_empty().id());
        let mut roster = Roster::default();
        roster.add_second(replacement);
        app.insert_resource(roster)
            .add_message::<DeviceReplaced>()
            .add_systems(PreUpdate, follow_takeover);
        app.world_mut().write_message(DeviceReplaced {
            lost: InputDevice::Gamepad(lost),
            replacement,
        });
        app.update();
        let menu = *app.world().resource::<State<MatchMenu>>().get();
        let mode = MenuMode::Pause;
        assert_eq!(
            menu,
            MatchMenu::Open {
                opener: replacement,
                mode
            }
        );
    }

    /// Q closes the menu, but doesn't open it; Escape does both.
    #[test]
    fn the_back_key_only_closes_the_menu() {
        let (mut app, _) = app_with_open_menu(ButtonLayout::Xbox, ButtonLayout::Xbox);
        let device = InputDevice::KeyboardMouse;
        app.world_mut()
            .spawn((PlayerController, device, ButtonLayout::Xbox));
        let mut open_after = |key| {
            let mut keys = app.world_mut().resource_mut::<ButtonInput<KeyCode>>();
            keys.reset_all();
            keys.press(key);
            app.world_mut().run_schedule(Update);
            app.world_mut().run_schedule(StateTransition);
            *app.world().resource::<State<MatchMenu>>().get() != MatchMenu::Closed
        };
        assert!(!open_after(ui::BACK_KEY));
        assert!(!open_after(ui::BACK_KEY));
        assert!(open_after(MENU_KEY));
    }

    /// The press that steps the type from SWITCH to XBOX is East, which cancels from then on.
    #[test]
    fn the_press_that_changes_the_type_leaves_the_menu_open() {
        let (mut app, gamepad) = app_with_open_menu(ButtonLayout::Nintendo, ButtonLayout::Xbox);
        assert!(!closes_with(&mut app, gamepad, GamepadButton::East));
    }
}
