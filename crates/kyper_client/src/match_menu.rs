//! The in-match menu, opened with Start on a gamepad or Escape on the keyboard: Continue,
//! Controls and Exit (to the lobby, without results, keeping the roster and settings; a
//! player who joined another game leaves it, and their ship stays behind as a derelict).
//!
//! Either local player opens it with their own device; it covers every view, and whoever
//! opened it navigates it. Start or Escape on any local device closes it again, East
//! goes back a page. While it is open the ships get neutral input, and once it closes
//! their buttons stay off until released ([`ShipInputGate`]).
//!
//! A local match pauses under the menu: virtual time stops, and with it the fixed-step
//! sim (timer and deadlines are ticks), physics, effects and sound. A networked match
//! can't pause: the menu only overlays it ([`MenuMode`]).

use bevy::{
    prelude::*,
    ui_widgets::{Activate, ScrollArea},
};
use kyper_sim::prelude::*;

use crate::button_labels::ButtonLabels;
use crate::input::{PlayerController, ShipControls, ShipInputGate, key_label};
use crate::roster::{InputDevice, Roster};
use crate::ui::{self, DIM, DefaultFocus, GAP, PAPER, TAN, TEXT, TITLE, UiFont};
use crate::{GameState, net};

/// Opens and closes the menu.
const MENU_KEY: KeyCode = KeyCode::Escape;
const MENU_BUTTON: GamepadButton = GamepadButton::Start;
/// Goes back a page (and closes the menu from its first page).
const BACK_BUTTON: GamepadButton = GamepadButton::East;
/// The menu's size on every page, in shares of the window (with a floor in px for small
/// windows), so it doesn't jump between pages; what doesn't fit scrolls.
const MENU_WIDTH_VW: f32 = 36.0;
const MENU_MIN_WIDTH: f32 = 440.0;
const MENU_HEIGHT_VH: f32 = 64.0;
/// How fast (px/s) the right stick scrolls the menu at full tilt.
const STICK_SCROLL_SPEED: f32 = 900.0;

pub fn plugin(app: &mut App) {
    app.add_sub_state::<MatchMenu>()
        .add_systems(
            Update,
            toggle_menu
                .run_if(in_state(GameState::Match))
                .run_if(in_state(MatchState::Running)),
        )
        .add_systems(Update, show_menu.run_if(state_changed::<MatchMenu>))
        .add_systems(Update, scroll_with_right_stick)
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
        page: MenuPage,
        mode: MenuMode,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MenuPage {
    /// Continue, Controls, Exit.
    Main,
    /// The opener's controls.
    Controls,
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
    /// Start / Escape: opens the menu, or closes it from any page.
    Menu,
    /// East: back a page.
    Back,
}

impl MatchMenu {
    fn after(self, press: MenuPress, device: InputDevice, mode: MenuMode) -> Self {
        match (self, press) {
            (MatchMenu::Closed, MenuPress::Menu) => MatchMenu::Open {
                opener: device,
                page: MenuPage::Main,
                mode,
            },
            (MatchMenu::Closed, MenuPress::Back)
            | (MatchMenu::Open { .. }, MenuPress::Menu)
            | (
                MatchMenu::Open {
                    page: MenuPage::Main,
                    ..
                },
                MenuPress::Back,
            ) => MatchMenu::Closed,
            (
                MatchMenu::Open {
                    opener,
                    page: MenuPage::Controls,
                    mode,
                },
                MenuPress::Back,
            ) => MatchMenu::Open {
                opener,
                page: MenuPage::Main,
                mode,
            },
        }
    }

    fn with_page(self, page: MenuPage) -> Self {
        match self {
            MatchMenu::Closed => MatchMenu::Closed,
            MatchMenu::Open { opener, mode, .. } => MatchMenu::Open { opener, page, mode },
        }
    }
}

/// `KYPER_MENU=main|controls` opens the menu on that page as the match starts, for
/// screenshots.
fn open_from_env(session: Res<net::Session>, mut next_menu: ResMut<NextState<MatchMenu>>) {
    let page = match std::env::var("KYPER_MENU").as_deref() {
        Ok("main") => MenuPage::Main,
        Ok("controls") => MenuPage::Controls,
        Ok(other) => {
            warn!("KYPER_MENU={other}: expected main or controls");
            return;
        }
        Err(_) => return,
    };
    next_menu.set(MatchMenu::Open {
        opener: InputDevice::KeyboardMouse,
        page,
        mode: MenuMode::for_session(*session),
    });
}

/// Start / Escape and East from the local players' devices.
fn toggle_menu(
    keys: Res<ButtonInput<KeyCode>>,
    gamepads: Query<&Gamepad>,
    controllers: Query<&InputDevice, With<PlayerController>>,
    session: Res<net::Session>,
    menu: Res<State<MatchMenu>>,
    mut next_menu: ResMut<NextState<MatchMenu>>,
) {
    let press = |device: InputDevice| match device {
        InputDevice::KeyboardMouse => keys.just_pressed(MENU_KEY).then_some(MenuPress::Menu),
        InputDevice::Gamepad(gamepad) => {
            let gamepad = gamepads.get(gamepad).ok()?;
            if gamepad.just_pressed(MENU_BUTTON) {
                Some(MenuPress::Menu)
            } else {
                gamepad.just_pressed(BACK_BUTTON).then_some(MenuPress::Back)
            }
        }
    };
    let mut current = *menu.get();
    for &device in &controllers {
        if let Some(press) = press(device) {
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

/// Rebuilds the menu for its new page (or takes it down), and gates the ships' input.
fn show_menu(
    mut commands: Commands,
    menu: Option<Res<State<MatchMenu>>>,
    font: Res<UiFont>,
    roster: Res<Roster>,
    screens: Query<Entity, With<MenuScreen>>,
    mut gates: Query<&mut ShipInputGate>,
    controls: ShipControls,
    labels: ButtonLabels,
) {
    for screen in &screens {
        commands.entity(screen).despawn();
    }
    let Some(menu) = menu else { return };
    let MatchMenu::Open { opener, page, mode } = *menu.get() else {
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

    ui::spawn_menu_controller(&mut commands, opener)
        .insert((MenuScreen, DespawnOnExit(MatchState::Running)));

    let font = &*font;
    let player = roster
        .local_devices()
        .position(|device| device == opener)
        .map_or(1, |index| index + 1);
    let who = format!("P{player} / {}", ui::device_name(opener));
    let menu_label = match opener {
        InputDevice::KeyboardMouse => key_label(MENU_KEY),
        InputDevice::Gamepad(gamepad) => labels.layout(gamepad).label(MENU_BUTTON).to_string(),
    };
    // The keyboard has no back key: Escape closes.
    let hint = match opener {
        InputDevice::KeyboardMouse => format!("CLOSE: {menu_label}"),
        InputDevice::Gamepad(gamepad) => {
            format!(
                "CLOSE: {menu_label}   BACK: {}",
                labels.layout(gamepad).label(BACK_BUTTON)
            )
        }
    };
    commands
        .spawn((
            Name::new("Match menu"),
            MenuScreen,
            DespawnOnExit(MatchState::Running),
            ui::screen(),
            // Dims the game.
            BackgroundColor(Color::srgba(0.0, 0.0, 0.0, 0.5)),
        ))
        .with_children(|screen| match page {
            MenuPage::Main => {
                let title = match mode {
                    MenuMode::Pause => "PAUSED",
                    MenuMode::Overlay => "MENU",
                };
                menu_panel(screen, font).with_children(|panel| {
                    panel.spawn(header(font, title, &who));
                    panel.spawn(ui::rule());
                    panel
                        .spawn(scrolling_body(GAP / 2.0))
                        .with_children(|buttons| {
                            buttons
                                .spawn((DefaultFocus, ui::menu_button(font, "Continue")))
                                .observe(close_menu);
                            buttons
                                .spawn(ui::menu_button(font, "Controls"))
                                .observe(show_controls);
                            buttons
                                .spawn(ui::menu_button(font, "Exit to lobby"))
                                .observe(exit_match);
                        });
                    panel.spawn(ui::rule());
                    let hint = match mode {
                        MenuMode::Pause => hint.clone(),
                        MenuMode::Overlay => format!("THE MATCH GOES ON\n{hint}"),
                    };
                    panel.spawn(font.text(hint, TEXT, DIM));
                });
            }
            MenuPage::Controls => {
                menu_panel(screen, font).with_children(|panel| {
                    panel.spawn(header(font, "CONTROLS", &who));
                    panel.spawn(ui::rule());
                    panel.spawn(control_row(font, "ACTION", "INPUT".into(), DIM, DIM));
                    panel.spawn(scrolling_body(0.0)).with_children(|rows| {
                        for (action, input) in controls.rows(opener) {
                            rows.spawn(control_row(font, action, input, PAPER, TAN));
                        }
                        rows.spawn(control_row(font, "MENU", menu_label.clone(), PAPER, TAN));
                    });
                    panel.spawn(ui::rule());
                    panel
                        .spawn(Node {
                            justify_content: JustifyContent::SpaceBetween,
                            align_items: AlignItems::Center,
                            ..default()
                        })
                        .with_children(|footer| {
                            footer.spawn(font.text(hint.clone(), TEXT, DIM));
                            footer
                                .spawn((DefaultFocus, ui::menu_button(font, "Back")))
                                .observe(back_to_main);
                        });
                });
            }
        });
}

/// The menu's panel, the same size on every page (`MENU_WIDTH_VW`, `MENU_HEIGHT_VH`).
fn menu_panel<'a>(screen: &'a mut ChildSpawnerCommands, font: &UiFont) -> EntityCommands<'a> {
    let mut panel = screen.spawn(ui::panel(font, MENU_MIN_WIDTH));
    panel.entry::<Node>().and_modify(|mut node| {
        node.width = vw(MENU_WIDTH_VW);
        node.min_width = px(MENU_MIN_WIDTH);
        node.height = vh(MENU_HEIGHT_VH);
    });
    panel
}

/// The part of a page between its header and footer: takes the panel's free height and
/// scrolls what doesn't fit (mouse wheel, trackpad, the right stick).
#[derive(Component)]
struct MenuBody;

fn scrolling_body(row_gap: f32) -> impl Bundle {
    (
        MenuBody,
        ScrollArea,
        Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(row_gap),
            flex_grow: 1.0,
            // Lets it shrink below its content, which then scrolls.
            min_height: px(0),
            overflow: Overflow::scroll_y(),
            ..default()
        },
    )
}

/// The opener's right stick scrolls the open page, in real time (the menu pauses virtual
/// time).
fn scroll_with_right_stick(
    menu: Option<Res<State<MatchMenu>>>,
    gamepads: Query<&Gamepad>,
    time: Res<Time<Real>>,
    mut bodies: Query<(&ComputedNode, &mut ScrollPosition), With<MenuBody>>,
) {
    let Some(MatchMenu::Open {
        opener: InputDevice::Gamepad(gamepad),
        ..
    }) = menu.map(|menu| *menu.get())
    else {
        return;
    };
    let Ok(gamepad) = gamepads.get(gamepad) else {
        return;
    };
    let tilt = gamepad.right_stick().y;
    if tilt.abs() < 0.2 {
        return;
    }
    for (computed, mut scroll) in &mut bodies {
        let visible = computed.size().y * computed.inverse_scale_factor;
        let content = computed.content_size().y * computed.inverse_scale_factor;
        let max = (content - visible).max(0.0);
        // Stick up scrolls up.
        scroll.y = (scroll.y - tilt * STICK_SCROLL_SPEED * time.delta_secs()).clamp(0.0, max);
    }
}

fn header(font: &UiFont, title: &str, who: &str) -> impl Bundle {
    (
        Node {
            justify_content: JustifyContent::SpaceBetween,
            align_items: AlignItems::End,
            ..default()
        },
        children![font.text(title, TITLE, PAPER), font.label(who)],
    )
}

fn control_row(
    font: &UiFont,
    action: &str,
    input: String,
    action_color: Color,
    input_color: Color,
) -> impl Bundle {
    (
        Node {
            align_items: AlignItems::Baseline,
            padding: UiRect::vertical(px(2)),
            ..default()
        },
        children![
            (
                font.text(action, TEXT, action_color),
                Node {
                    width: px(198),
                    ..default()
                }
            ),
            font.text(input, TEXT, input_color),
        ],
    )
}

fn close_menu(_: On<Activate>, mut next_menu: ResMut<NextState<MatchMenu>>) {
    next_menu.set(MatchMenu::Closed);
}

fn show_controls(
    _: On<Activate>,
    menu: Res<State<MatchMenu>>,
    mut next_menu: ResMut<NextState<MatchMenu>>,
) {
    next_menu.set(menu.get().with_page(MenuPage::Controls));
}

fn back_to_main(
    _: On<Activate>,
    menu: Res<State<MatchMenu>>,
    mut next_menu: ResMut<NextState<MatchMenu>>,
) {
    next_menu.set(menu.get().with_page(MenuPage::Main));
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
    next_state.set(GameState::Lobby);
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
    use super::*;

    const PAD: InputDevice = InputDevice::Gamepad(Entity::PLACEHOLDER);

    fn open(page: MenuPage) -> MatchMenu {
        MatchMenu::Open {
            opener: PAD,
            page,
            mode: MenuMode::Pause,
        }
    }

    #[test]
    fn menu_press_opens_and_closes_from_any_page() {
        let opened = MatchMenu::Closed.after(MenuPress::Menu, PAD, MenuMode::Pause);
        assert_eq!(opened, open(MenuPage::Main));
        let other = InputDevice::KeyboardMouse;
        assert_eq!(
            open(MenuPage::Controls).after(MenuPress::Menu, other, MenuMode::Pause),
            MatchMenu::Closed
        );
    }

    #[test]
    fn back_goes_up_a_page() {
        assert_eq!(
            open(MenuPage::Controls).after(MenuPress::Back, PAD, MenuMode::Pause),
            open(MenuPage::Main)
        );
        assert_eq!(
            open(MenuPage::Main).after(MenuPress::Back, PAD, MenuMode::Pause),
            MatchMenu::Closed
        );
        assert_eq!(
            MatchMenu::Closed.after(MenuPress::Back, PAD, MenuMode::Pause),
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
}
