//! The controls screen: what every button and key does, and changing it. One page is for
//! controllers, of the type picked there, and one for keyboard and mouse; each has a drawing of
//! the device ([`icons::devices`](crate::icons)) beside the list of its actions
//! ([`listing`]).
//!
//! It lies over the screen it was opened from, the base station's SETTINGS tab or the in-match
//! menu ([`ControlsHost`]), which is hidden and doesn't listen meanwhile. Whoever opened it works
//! it, with their own device; alone, with whichever they used last. Activating a row waits for the
//! input that its action gets ([`capture`]).

mod capture;
mod drawing;
mod listing;

use bevy::{
    input::InputSystems,
    input_focus::{
        AcquireFocus, FocusCause, InputFocus, directional_navigation::DirectionalNavigationMap,
    },
    math::CompassOctant,
    prelude::*,
    ui_widgets::{Activate, Button},
};
use bevy_enhanced_input::prelude::EnhancedInputSystems;
use kyper_sim::prelude::MatchState;

use crate::GameState;
use crate::base_station;
use crate::bindings::{BindingSet, ControllerTypes, DeviceBindings, SavedControls, ShipBindings};
use crate::button_labels::{ButtonCaps, ButtonLayout, ButtonLayouts, LayoutChoice};
use crate::device_takeover::{DeviceReplaced, DeviceTakeover};
use crate::headline::{HeadlineKind, HeadlineSize, headline};
use crate::input::{PlayerController, SteeringByDevice, SteeringScheme};
use crate::key_hints::{KeyHint, hint_line};
use crate::match_menu::{self, MENU_BUTTON, MENU_KEY};
use crate::prompt::{PromptText, prompt};
use crate::roster::{InputDevice, LocalPlayers, Roster};
use crate::scroll_list::{DOWN_TO_RULE, ListedRows, lead, spawn_scroll_list};
use crate::ui::{self, GAP, MenuItem, OwnHighlight, RowButton, Step, TEXT_SIZE, UiFont, colors};
use capture::{Capture, capture_input, captures_input as capturing, swap_news};
use listing::{ControlGroup, ListedControl};

pub use capture::captures_input;

pub fn plugin(app: &mut App) {
    app.init_resource::<ControlsScreen>()
        .add_observer(switch_page)
        .add_systems(
            PreUpdate,
            (follow_player, capture_input)
                .chain()
                .after(InputSystems)
                .before(DeviceTakeover)
                .before(EnhancedInputSystems::Prepare),
        )
        .add_systems(
            Update,
            (
                go_back
                    .run_if(not(capturing))
                    .after(match_menu::toggle_menu),
                show_screen,
                hide_hosts,
                focus_screen,
                link_items,
                (
                    show_viewer,
                    show_controller_type,
                    show_rows,
                    show_reset_all,
                    show_news,
                    show_key_hints,
                    drawing::draw_device,
                    drawing::label_leaders,
                ),
            )
                .chain()
                .before(ui::focus_default_item),
        )
        .add_systems(OnExit(MatchState::Running), close)
        .add_systems(OnExit(GameState::BaseStation), close);
}

/// Whether the screen is open, and what it shows.
#[derive(Resource, Debug, Default)]
pub enum ControlsScreen {
    #[default]
    Closed,
    Open(OpenControls),
}

#[derive(Debug)]
pub struct OpenControls {
    /// The device of the player who works it.
    viewer: InputDevice,
    page: ControlsPage,
    capture: Capture,
    /// What the last change did, until the focus moves on.
    news: PromptText,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ControlsPage {
    Controller,
    KeyboardMouse,
}

impl ControlsScreen {
    /// Opens it on the page of the device in use.
    pub fn open(&mut self, viewer: InputDevice) {
        *self = ControlsScreen::Open(OpenControls {
            viewer,
            page: match viewer {
                InputDevice::Gamepad(_) => ControlsPage::Controller,
                InputDevice::KeyboardMouse => ControlsPage::KeyboardMouse,
            },
            capture: Capture::Off,
            news: PromptText::default(),
        });
    }

    fn opened(&self) -> Option<&OpenControls> {
        match self {
            ControlsScreen::Closed => None,
            ControlsScreen::Open(open) => Some(open),
        }
    }

    fn opened_mut(&mut self) -> Option<&mut OpenControls> {
        match self {
            ControlsScreen::Closed => None,
            ControlsScreen::Open(open) => Some(open),
        }
    }
}

pub fn is_open(screen: Option<Res<ControlsScreen>>) -> bool {
    screen.is_some_and(|screen| screen.opened().is_some())
}

impl ControlsPage {
    const ALL: [ControlsPage; 2] = [ControlsPage::Controller, ControlsPage::KeyboardMouse];

    fn caption(self) -> &'static str {
        match self {
            ControlsPage::Controller => "CONTROLLER",
            ControlsPage::KeyboardMouse => "KEYBOARD & MOUSE",
        }
    }

    fn other(self) -> Self {
        match self {
            ControlsPage::Controller => ControlsPage::KeyboardMouse,
            ControlsPage::KeyboardMouse => ControlsPage::Controller,
        }
    }

    /// Whose inputs the page changes: with a controller, those of its type.
    fn bindings(self, controller: Option<Entity>, layouts: &ButtonLayouts) -> BindingSet {
        match self {
            ControlsPage::Controller => BindingSet::Gamepad(
                controller.map_or(ButtonLayout::Xbox, |gamepad| layouts.of_gamepad(gamepad)),
            ),
            ControlsPage::KeyboardMouse => BindingSet::KeyboardMouse,
        }
    }

    fn scheme(self, steering: &SteeringByDevice) -> SteeringScheme {
        match self {
            ControlsPage::Controller => steering.gamepad,
            ControlsPage::KeyboardMouse => steering.keyboard_mouse,
        }
    }
}

/// The controller that the CONTROLLER page is about: the viewer's, or while they are on the
/// keyboard, the first that is connected.
fn controller_of(
    viewer: InputDevice,
    connected: impl IntoIterator<Item = Entity>,
) -> Option<Entity> {
    match viewer {
        InputDevice::Gamepad(gamepad) => Some(gamepad),
        InputDevice::KeyboardMouse => connected.into_iter().min(),
    }
}

/// What the open page is about.
#[derive(bevy::ecs::system::SystemParam)]
struct PageDevice<'w, 's> {
    screen: Res<'w, ControlsScreen>,
    gamepads: Query<'w, 's, Entity, With<Gamepad>>,
    bindings: DeviceBindings<'w, 's>,
}

impl PageDevice<'_, '_> {
    fn controller(&self) -> Option<Entity> {
        controller_of(self.screen.opened()?.viewer, self.gamepads)
    }

    fn set(&self) -> Option<BindingSet> {
        let page = self.screen.opened()?.page;
        Some(page.bindings(self.controller(), &self.bindings.layouts))
    }
}

/// The root of a screen that the controls screen was opened from, and hides.
#[derive(Component)]
#[require(Visibility)]
pub struct ControlsHost;

/// The button that opens the controls screen; the focus comes back to it.
#[derive(Component)]
pub struct ControlsButton;

/// The whole screen, for one page.
#[derive(Component)]
struct ControlsRoot(ControlsPage);

/// Switches to its page when clicked.
#[derive(Component)]
struct PageButton(ControlsPage);

/// Steps the controller's type.
#[derive(Component)]
struct ControllerTypeRow;

#[derive(Component)]
struct ControllerTypeValue;

#[derive(Component)]
struct ResetAllButton;

#[derive(Component)]
struct BackItem;

/// The scrolling list of [`ControlRow`]s.
#[derive(Component)]
struct ControlRows;

#[derive(Component, Debug, Clone, Copy)]
struct ControlRow(ListedControl);

/// What is in a [`ControlRow`].
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum RowPart {
    /// Marks a row that was changed.
    Mark,
    Name,
    /// Gives a changed row its default back, for the mouse.
    Reset,
    Input,
}

/// The line that says what happened, or explains what has the focus.
#[derive(Component)]
struct NewsLine;

#[derive(Component)]
struct KeyHintLine;

/// Names the player who works the screen, and their device.
#[derive(Component)]
struct ViewerLine;

/// Keeps the mouse off everything while the screen waits for a press.
#[derive(Component)]
struct MouseShield;

/// The panel is where the base station's is, and as large.
const PANEL_SIZE: Vec2 = base_station::PANEL_SIZE;
const NEWS_HEIGHT: f32 = 30.0;
const KEY_HINTS_HEIGHT: f32 = 14.0;
const ROW_HEIGHT: f32 = 20.0;
const MARK_SIZE: f32 = 5.0;

fn close(mut screen: ResMut<ControlsScreen>) {
    *screen = ControlsScreen::Closed;
}

/// Alone, the player goes on with the device they used last; one of two with the gamepad that
/// replaced their lost one.
fn follow_player(
    roster: Res<Roster>,
    mut replaced: MessageReader<DeviceReplaced>,
    mut screen: ResMut<ControlsScreen>,
) {
    let Some(viewer) = screen.opened().map(|open| open.viewer) else {
        return;
    };
    let device = match roster.local_players() {
        LocalPlayers::One(device) => device,
        LocalPlayers::AddingSecond { .. } => viewer,
        LocalPlayers::Two { .. } => replaced
            .read()
            .fold(viewer, |device, replaced| replaced.follow(device)),
    };
    if device != viewer
        && let Some(open) = screen.opened_mut()
    {
        open.viewer = device;
    }
}

/// Escape, Start and cancel lead back to where the screen was opened from. The buttons are those
/// the menus are bound for, as in [`match_menu::toggle_menu`].
fn go_back(
    keys: Res<ButtonInput<KeyCode>>,
    gamepads: Query<&Gamepad>,
    controllers: Query<
        (&InputDevice, &ButtonLayout),
        Or<(With<ui::MenuController>, With<PlayerController>)>,
    >,
    mut screen: ResMut<ControlsScreen>,
) {
    if screen.opened().is_none() {
        return;
    }
    let is_back = controllers.iter().any(|(&device, layout)| match device {
        InputDevice::KeyboardMouse => keys.just_pressed(MENU_KEY),
        InputDevice::Gamepad(gamepad) => gamepads.get(gamepad).is_ok_and(|gamepad| {
            gamepad.just_pressed(MENU_BUTTON)
                || gamepad.just_pressed(layout.position(ui::BACK_BUTTON))
        }),
    });
    if is_back {
        *screen = ControlsScreen::Closed;
    }
}

fn switch_page(_: On<ui::SwitchTab>, mut screen: ResMut<ControlsScreen>) {
    if let Some(open) = screen.opened_mut() {
        open.page = open.page.other();
        open.news = PromptText::default();
    }
}

/// Puts the screen up for the open page, or takes it down.
fn show_screen(
    mut commands: Commands,
    screen: Res<ControlsScreen>,
    font: Res<UiFont>,
    state: Res<State<GameState>>,
    device: PageDevice,
    roots: Query<(Entity, &ControlsRoot)>,
    buttons: Query<Entity, With<ControlsButton>>,
    mut navigation: ResMut<DirectionalNavigationMap>,
    mut focus: ResMut<InputFocus>,
) {
    let page = screen.opened().map(|open| open.page);
    let shown = roots.iter().next();
    if shown.map(|(_, root)| root.0) == page {
        return;
    }
    if let Some((root, _)) = shown {
        commands.entity(root).despawn();
        // The ways through its items.
        navigation.clear();
        focus.clear();
    }
    let (Some(open), Some(set)) = (screen.opened(), device.set()) else {
        if let Some(button) = buttons.iter().next() {
            focus.set(button, FocusCause::Navigated);
        }
        return;
    };
    let mut root = commands.spawn((
        Name::new("Controls screen"),
        ControlsRoot(open.page),
        ui::Tabbed,
        GlobalZIndex(1),
    ));
    root.observe(keep_focus);
    match state.get() {
        GameState::Match => {
            root.insert((ui::screen(), BackgroundColor(colors::GAME_DIMMER)));
        }
        GameState::WarmUp | GameState::BaseStation | GameState::Results => {
            root.insert(base_station::screen_layout());
        }
    }
    let bindings = device.bindings.of_set(set);
    root.with_children(|root| {
        let mut panel = root.spawn(ui::panel(PANEL_SIZE.x));
        panel.entry::<Node>().and_modify(|mut node| {
            node.height = px(PANEL_SIZE.y);
            node.flex_shrink = 0.0;
        });
        panel.with_children(|panel| {
            spawn_header(panel, &font, open.page);
            panel.spawn(ui::rule());
            panel
                .spawn(Node {
                    flex_grow: 1.0,
                    flex_basis: px(0),
                    min_height: px(0),
                    column_gap: px(GAP * 2.0),
                    ..default()
                })
                .with_children(|body| {
                    spawn_device(body, &font, open.page);
                    body.spawn(Node {
                        flex_direction: FlexDirection::Column,
                        flex_grow: 1.0,
                        flex_basis: px(0),
                        margin: DOWN_TO_RULE,
                        ..default()
                    })
                    .with_children(|column| {
                        let list = spawn_scroll_list(column, ControlRows);
                        column.commands_mut().entity(list).with_children(|list| {
                            for group in ControlGroup::ALL {
                                spawn_group(list, &font, group, &bindings);
                            }
                        });
                    });
                });
            panel.spawn(ui::rule());
            panel.spawn((
                NewsLine,
                PromptText::default(),
                font.text("", TEXT_SIZE, colors::TEXT),
                Node {
                    height: px(NEWS_HEIGHT),
                    flex_shrink: 0.0,
                    ..default()
                },
            ));
            panel.spawn((
                KeyHintLine,
                PromptText::default(),
                font.text("", TEXT_SIZE, colors::EMPHASIS),
                TextLayout::no_wrap(),
                // Kept free while there are none.
                Node {
                    height: px(KEY_HINTS_HEIGHT),
                    flex_shrink: 0.0,
                    ..default()
                },
            ));
        });
        if *state.get() != GameState::Match {
            root.spawn(base_station::station_room());
        }
        root.spawn((
            MouseShield,
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                left: px(0),
                top: px(0),
                width: percent(100),
                height: percent(100),
                ..default()
            },
            ZIndex(1),
        ));
    });
}

fn spawn_header(panel: &mut ChildSpawnerCommands, font: &UiFont, open_page: ControlsPage) {
    panel
        .spawn(Node {
            column_gap: px(GAP / 2.0),
            align_items: AlignItems::Center,
            ..default()
        })
        .with_children(|header| {
            header.spawn((
                headline(
                    "CONTROLS",
                    HeadlineKind::Words,
                    HeadlineSize::Header,
                    colors::TEXT,
                ),
                ui::header_line_height(),
                Node {
                    margin: UiRect::right(px(GAP * 1.5)),
                    ..default()
                },
            ));
            for page in ControlsPage::ALL {
                let (fill, line, text) = match page == open_page {
                    true => (
                        colors::OPEN_TAB,
                        colors::OPEN_TAB,
                        colors::TEXT_ON_HIGHLIGHT,
                    ),
                    false => (Color::NONE, colors::LINE, colors::SECONDARY_TEXT),
                };
                header
                    .spawn((
                        PageButton(page),
                        Button,
                        ui::header_button_node(),
                        BorderColor::all(line),
                        BackgroundColor(fill),
                        children![font.text(page.caption(), TEXT_SIZE, text)],
                    ))
                    .observe(show_clicked_page);
            }
            header.spawn((
                ViewerLine,
                font.text("", TEXT_SIZE, colors::LOCAL_PLAYER),
                Node {
                    margin: UiRect::left(auto()),
                    ..default()
                },
            ));
        });
}

/// The drawing of the page's device, with what is about all of it.
fn spawn_device(body: &mut ChildSpawnerCommands, font: &UiFont, page: ControlsPage) {
    body.spawn(Node {
        width: px(crate::icons::DRAWING_SIZE.x),
        flex_shrink: 0.0,
        flex_direction: FlexDirection::Column,
        row_gap: px(GAP),
        ..default()
    })
    .with_children(|column| {
        match page {
            ControlsPage::Controller => {
                ui::spawn_stepper_row(
                    column,
                    font,
                    "CONTROLLER TYPE",
                    ControllerTypeValue,
                    // Room for the longest.
                    160.0,
                )
                .insert(ControllerTypeRow)
                .observe(step_controller_type);
            }
            ControlsPage::KeyboardMouse => {}
        }
        drawing::spawn_drawing(column);
        column
            .spawn(Node {
                column_gap: px(GAP),
                margin: UiRect::top(auto()),
                ..default()
            })
            .with_children(|buttons| {
                buttons
                    .spawn((
                        ResetAllButton,
                        ui::menu_button(font, "Reset all to defaults"),
                    ))
                    .observe(reset_all);
                buttons
                    .spawn((BackItem, ui::menu_button(font, "Back")))
                    .observe(|_: On<Activate>, mut screen: ResMut<ControlsScreen>| {
                        *screen = ControlsScreen::Closed;
                    });
            });
    });
}

fn spawn_group(
    list: &mut ChildSpawnerCommands,
    font: &UiFont,
    group: ControlGroup,
    bindings: &ShipBindings,
) {
    list.spawn((
        font.label(group.caption()),
        Node {
            margin: match group {
                ControlGroup::Fly => UiRect::bottom(px(3)),
                _ => UiRect::vertical(px(3)).with_top(px(GAP * 0.75)),
            },
            flex_shrink: 0.0,
            ..default()
        },
    ));
    for control in group.rows(bindings) {
        list.spawn((
            ControlRow(control),
            MenuItem,
            OwnHighlight,
            Node {
                height: px(ROW_HEIGHT),
                flex_shrink: 0.0,
                padding: UiRect::horizontal(px(GAP / 2.0)),
                column_gap: px(GAP / 2.0),
                align_items: AlignItems::Center,
                ..default()
            },
            BackgroundColor(Color::NONE),
        ))
        .observe(change_on_activate)
        .observe(reset_on_quick_move)
        .with_children(|row| {
            row.spawn((
                RowPart::Mark,
                Node {
                    width: px(MARK_SIZE),
                    height: px(MARK_SIZE),
                    flex_shrink: 0.0,
                    ..default()
                },
                BackgroundColor(Color::NONE),
            ));
            row.spawn((
                RowPart::Name,
                font.text(control.name(bindings), TEXT_SIZE, colors::TEXT),
                TextLayout::no_wrap(),
                Node {
                    flex_grow: 1.0,
                    ..default()
                },
            ));
            if let ListedControl::Action(_) = control {
                row.spawn((
                    RowPart::Reset,
                    RowButton,
                    Node {
                        display: Display::None,
                        padding: UiRect::horizontal(px(4)),
                        border: UiRect::all(px(1)),
                        flex_shrink: 0.0,
                        ..default()
                    },
                    children![font.text("RESET", TEXT_SIZE, colors::TEXT)],
                ))
                .observe(reset_on_click);
            }
            row.spawn((
                RowPart::Input,
                PromptText::default(),
                font.text("", TEXT_SIZE, colors::EMPHASIS),
                TextLayout::no_wrap(),
                Node {
                    flex_shrink: 0.0,
                    ..default()
                },
            ));
        });
    }
}

/// A click beside the items leaves the focus where it is.
fn keep_focus(mut acquire: On<AcquireFocus>) {
    acquire.propagate(false);
}

fn show_clicked_page(
    activate: On<Activate>,
    buttons: Query<&PageButton>,
    mut screen: ResMut<ControlsScreen>,
) {
    if let (Ok(&PageButton(page)), Some(open)) = (buttons.get(activate.entity), screen.opened_mut())
    {
        open.page = page;
        open.news = PromptText::default();
    }
}

fn show_viewer(
    screen: Res<ControlsScreen>,
    roster: Res<Roster>,
    mut lines: Query<&mut Text, With<ViewerLine>>,
) {
    let Some(open) = screen.opened() else { return };
    let player = roster
        .local_devices()
        .position(|device| device == open.viewer)
        .map_or(1, |index| index + 1);
    for mut line in &mut lines {
        let shown = format!("P{player} {}", ui::device_name(open.viewer));
        ui::set_text(&mut line, shown);
    }
}

/// Hides what the screen was opened from, also if that is put up anew meanwhile.
fn hide_hosts(
    screen: Res<ControlsScreen>,
    mut hosts: Query<&mut Visibility, With<ControlsHost>>,
    mut shields: Query<&mut Node, With<MouseShield>>,
) {
    let wanted = match screen.opened() {
        Some(_) => Visibility::Hidden,
        None => Visibility::Inherited,
    };
    for mut visibility in &mut hosts {
        visibility.set_if_neq(wanted);
    }
    let display = match screen.opened().map(|open| open.capture) {
        None | Some(Capture::Off) => Display::None,
        Some(Capture::Waiting { .. } | Capture::Spent(_)) => Display::Flex,
    };
    for mut shield in &mut shields {
        if shield.display != display {
            shield.display = display;
        }
    }
}

/// Keeps the focus on the screen's items: a new page's first row that can be changed gets it. As
/// it moves on, what the last press did is old news.
fn focus_screen(
    roots: Query<Entity, With<ControlsRoot>>,
    lists: Query<(Entity, &Children), With<ControlRows>>,
    rows: Query<&ControlRow>,
    parents: Query<&ChildOf>,
    list_rows: ListedRows,
    mut scrolls: Query<&mut ScrollPosition>,
    mut focus: ResMut<InputFocus>,
    mut screen: ResMut<ControlsScreen>,
    mut focused_before: Local<Option<Entity>>,
) {
    let Ok(root) = roots.single() else {
        *focused_before = None;
        return;
    };
    let Ok((list, children)) = lists.single() else {
        return;
    };
    let on_screen = focus
        .get()
        .is_some_and(|focused| parents.iter_ancestors(focused).any(|up| up == root));
    if !on_screen {
        let first = children
            .iter()
            .find(|&row| matches!(rows.get(row), Ok(ControlRow(ListedControl::Action(_)))));
        if let Some(first) = first {
            focus.set(first, FocusCause::Navigated);
        }
    }
    let focused = focus.get();
    if *focused_before == focused {
        return;
    }
    if focused_before.is_some()
        && let Some(open) = screen.opened_mut()
        && open.capture == Capture::Off
    {
        open.news = PromptText::default();
    }
    *focused_before = focused;
    // The caption over the first row comes into view with it.
    if focused.is_some()
        && list_rows.of(list).first() == focused.as_ref()
        && let Ok(mut scroll) = scrolls.get_mut(list)
    {
        scroll.y = 0.0;
    }
}

/// Up and down stay in the list, left and right lead between it and what is beside it.
fn link_items(
    lists: Query<Entity, With<ControlRows>>,
    rows: ListedRows,
    type_rows: Query<Entity, With<ControllerTypeRow>>,
    reset_buttons: Query<Entity, With<ResetAllButton>>,
    back_buttons: Query<Entity, With<BackItem>>,
    mut navigation: ResMut<DirectionalNavigationMap>,
) {
    use CompassOctant::{East, North, South, West};
    let (Ok(list), Ok(reset), Ok(back)) = (
        lists.single(),
        reset_buttons.single(),
        back_buttons.single(),
    ) else {
        return;
    };
    let controller_type = type_rows.iter().next();
    rows.link(list, back, &mut navigation);
    let listed = rows.of(list);
    if let Some(&last) = listed.last() {
        navigation.block_edge(last, South);
    }
    for &row in &listed {
        let height = |item| rows.height_of(item).unwrap_or_default();
        let nearer_type = controller_type.filter(|&controller_type| {
            height(row) - height(controller_type) < height(back) - height(row)
        });
        lead(&mut navigation, row, West, nearer_type.or(Some(back)));
        navigation.block_edge(row, East);
    }
    if let Some(controller_type) = controller_type {
        navigation.block_edge(controller_type, North);
        navigation.block_edge(controller_type, West);
        navigation.add_edge(controller_type, reset, South);
        let beside = rows.beside(list, controller_type);
        lead(&mut navigation, controller_type, East, beside);
    }
    navigation.add_symmetrical_edge(reset, back, East);
    navigation.block_edge(reset, West);
    lead(&mut navigation, back, East, rows.beside(list, back));
    for button in [reset, back] {
        lead(&mut navigation, button, North, controller_type);
        navigation.block_edge(button, South);
    }
}

fn step_controller_type(
    step: On<Step>,
    screen: Res<ControlsScreen>,
    gamepads: Query<Entity, With<Gamepad>>,
    layouts: ButtonLayouts,
    mut types: ControllerTypes,
) {
    let viewer = screen.opened().map(|open| open.viewer);
    if let Some(gamepad) = viewer.and_then(|viewer| controller_of(viewer, gamepads)) {
        types.choose(gamepad, layouts.choice(gamepad).stepped(step.by));
    }
}

fn show_controller_type(
    device: PageDevice,
    mut values: Query<&mut Text, With<ControllerTypeValue>>,
) {
    for mut value in &mut values {
        let layouts = &device.bindings.layouts;
        let shown = match device.controller() {
            None => "NONE CONNECTED".into(),
            Some(gamepad) => {
                let name = layouts.of_gamepad(gamepad).name();
                match layouts.choice(gamepad) {
                    LayoutChoice::Detected => format!("AUTO: {name}"),
                    LayoutChoice::Chosen(_) => name.into(),
                }
            }
        };
        ui::set_text(&mut value, shown);
    }
}

fn change_on_activate(
    activate: On<Activate>,
    rows: Query<&ControlRow>,
    gamepads: Query<Entity, With<Gamepad>>,
    mut screen: ResMut<ControlsScreen>,
) {
    let (Ok(&ControlRow(control)), Some(open)) = (rows.get(activate.entity), screen.opened_mut())
    else {
        return;
    };
    if open.capture != Capture::Off {
        return;
    }
    let ListedControl::Action(action) = control else {
        return;
    };
    let is_connected = match open.page {
        ControlsPage::KeyboardMouse => true,
        ControlsPage::Controller => controller_of(open.viewer, gamepads).is_some(),
    };
    if is_connected {
        open.wait_for_input(action);
    } else {
        open.news = prompt!["CONNECT A CONTROLLER TO CHANGE ITS BUTTONS."];
    }
}

fn reset_on_click(
    activate: On<Activate>,
    buttons: Query<&ChildOf, With<RowButton>>,
    mut commands: Commands,
) {
    if let Ok(row) = buttons.get(activate.entity) {
        commands.trigger(ui::QuickMove {
            entity: row.parent(),
        });
    }
}

fn reset_on_quick_move(
    reset: On<ui::QuickMove>,
    rows: Query<&ControlRow>,
    gamepads: Query<Entity, With<Gamepad>>,
    layouts: ButtonLayouts,
    mut screen: ResMut<ControlsScreen>,
    mut controls: ResMut<SavedControls>,
) {
    let (Ok(&ControlRow(ListedControl::Action(action))), Some(open)) =
        (rows.get(reset.entity), screen.opened_mut())
    else {
        return;
    };
    let set = open
        .page
        .bindings(controller_of(open.viewer, gamepads), &layouts);
    if !controls.bindings(set).is_changed(action) {
        return;
    }
    open.news = match controls.reset(set, action) {
        Ok(moved) => {
            let now = controls.bindings(set);
            prompt![
                listing::name(action),
                " IS BACK ON ",
                ListedControl::Action(action).input(&now),
                ". ",
                swap_news(&moved, &now)
            ]
        }
        // What has its default can't take what it has.
        Err(_) => prompt![
            listing::name(action),
            " CAN'T SWAP BACK. RESET WHAT IS ON ITS DEFAULT FIRST."
        ],
    };
}

fn reset_all(
    _: On<Activate>,
    gamepads: Query<Entity, With<Gamepad>>,
    layouts: ButtonLayouts,
    mut screen: ResMut<ControlsScreen>,
    mut controls: ResMut<SavedControls>,
) {
    let Some(open) = screen.opened_mut() else {
        return;
    };
    let set = open
        .page
        .bindings(controller_of(open.viewer, gamepads), &layouts);
    open.news = if controls.bindings(set).has_changes() {
        controls.reset_all(set);
        prompt!["EVERYTHING ON THIS PAGE IS BACK ON ITS DEFAULT."]
    } else {
        prompt!["NOTHING ON THIS PAGE WAS CHANGED."]
    };
}

/// Each row's input, whether it was changed, and whether it has the focus or waits.
fn show_rows(
    focus: Res<InputFocus>,
    device: PageDevice,
    steering: Res<SteeringByDevice>,
    mut rows: Query<(Entity, &ControlRow, &Children, &mut BackgroundColor)>,
    mut parts: Query<
        (
            &RowPart,
            &mut Node,
            Option<&mut TextColor>,
            Option<&mut PromptText>,
            Option<&mut BackgroundColor>,
        ),
        Without<ControlRow>,
    >,
) {
    let (Some(open), Some(set)) = (device.screen.opened(), device.set()) else {
        return;
    };
    let bindings = device.bindings.of_set(set);
    let scheme = open.page.scheme(&steering);
    for (entity, &ControlRow(control), children, mut background) in &mut rows {
        let focused = focus.get() == Some(entity);
        let (changed, waits, quiet) = match control {
            ListedControl::Fixed(_) => (false, false, true),
            ListedControl::Action(action) => (
                bindings.is_changed(action),
                matches!(open.capture, Capture::Waiting { action: waiting, .. } if waiting == action),
                !listing::is_used(action, scheme),
            ),
        };
        let fill = match (waits, focused, control) {
            (true, ..) => colors::EMPHASIS,
            (false, true, ListedControl::Action(_)) => colors::FOCUS,
            // Nothing to confirm.
            (false, true, ListedControl::Fixed(_)) => colors::HOLD_FILL,
            (false, false, _) => Color::NONE,
        };
        background.set_if_neq(BackgroundColor(fill));
        let (name_color, input_color, mark_color) = match (fill, quiet) {
            (colors::EMPHASIS | colors::FOCUS, _) => (
                colors::TEXT_ON_HIGHLIGHT,
                colors::TEXT_ON_HIGHLIGHT,
                colors::TEXT_ON_HIGHLIGHT,
            ),
            (colors::HOLD_FILL, _) => (colors::TEXT, colors::TEXT, colors::EMPHASIS),
            (_, true) => (
                colors::SECONDARY_TEXT,
                colors::SECONDARY_TEXT,
                colors::EMPHASIS,
            ),
            (_, false) => (colors::TEXT, colors::EMPHASIS, colors::EMPHASIS),
        };
        let input = match (waits, open.page) {
            (true, ControlsPage::Controller) => prompt!["PRESS A BUTTON"],
            (true, ControlsPage::KeyboardMouse) => prompt!["PRESS A KEY OR MOUSE BUTTON"],
            (false, _) => control.input(&bindings),
        };
        for &child in children {
            let Ok((part, mut node, color, prompt, background)) = parts.get_mut(child) else {
                continue;
            };
            match part {
                RowPart::Mark => {
                    let shown = if changed { mark_color } else { Color::NONE };
                    if let Some(mut background) = background {
                        background.set_if_neq(BackgroundColor(shown));
                    }
                }
                RowPart::Name => {
                    if let Some(mut color) = color {
                        color.set_if_neq(TextColor(name_color));
                    }
                }
                RowPart::Reset => {
                    let display = match changed && !waits {
                        true => Display::Flex,
                        false => Display::None,
                    };
                    if node.display != display {
                        node.display = display;
                    }
                }
                RowPart::Input => {
                    if let Some(mut color) = color {
                        color.set_if_neq(TextColor(input_color));
                    }
                    if let Some(mut prompt) = prompt {
                        prompt.set_if_neq(input.clone());
                    }
                }
            }
        }
    }
}

/// The last press's news, or what there is to say about what has the focus.
fn show_news(
    focus: Res<InputFocus>,
    device: PageDevice,
    steering: Res<SteeringByDevice>,
    rows: Query<&ControlRow>,
    type_rows: Query<(), With<ControllerTypeRow>>,
    mut lines: Query<&mut PromptText, With<NewsLine>>,
) {
    let (Some(open), Some(set)) = (device.screen.opened(), device.set()) else {
        return;
    };
    let bindings = device.bindings.of_set(set);
    let focused = focus.get();
    let about_focus = || {
        let focused = focused?;
        if type_rows.contains(focused) {
            return Some(match device.controller() {
                Some(_) => prompt![
                    "PICK THE TYPE WHOSE BUTTONS LOOK LIKE YOURS. EACH TYPE KEEPS ITS OWN CHANGES."
                ],
                None => prompt!["CONNECT A CONTROLLER TO SET ITS TYPE."],
            });
        }
        let &ControlRow(control) = rows.get(focused).ok()?;
        let ListedControl::Action(action) = control else {
            return Some(prompt!["FIXED: THIS CAN'T BE CHANGED."]);
        };
        let default = crate::bindings::ShipBindings::defaults(set);
        let changed = bindings
            .is_changed(action)
            .then(|| prompt!["CHANGED. THE DEFAULT IS ", control.input(&default), "."]);
        let unused = (!listing::is_used(action, open.page.scheme(&steering)))
            .then(|| prompt!["DOES NOTHING WITH YOUR STEERING, WHICH THE SETTINGS CHANGE."]);
        Some(PromptText::joined(changed.into_iter().chain(unused), " "))
    };
    let shown = match open.capture {
        Capture::Waiting { action, secs_left } => prompt![
            listing::name(action),
            ": PRESS WHAT IT SHOULD BE ON. ",
            match open.page {
                ControlsPage::KeyboardMouse =>
                    prompt![crate::button_labels::ButtonCap::Key(MENU_KEY)],
                ControlsPage::Controller => {
                    prompt![bindings.layout().cap(MENU_BUTTON)]
                }
            },
            format!(" LEAVES IT AS IT IS, OR WAIT {} S.", secs_left.ceil())
        ],
        Capture::Off | Capture::Spent(_) if !open.news.is_empty() => open.news.clone(),
        Capture::Off | Capture::Spent(_) => about_focus().unwrap_or_default(),
    };
    for mut line in &mut lines {
        line.set_if_neq(shown.clone());
    }
}

/// Dims RESET ALL while there is nothing to reset. It can still have the focus, so it isn't
/// disabled.
fn show_reset_all(
    mut commands: Commands,
    device: PageDevice,
    buttons: Query<&Children, With<ResetAllButton>>,
    resting_colors: Query<&ui::RestingColor>,
) {
    let Some(set) = device.set() else { return };
    let color = match device.bindings.of_set(set).has_changes() {
        true => colors::TEXT,
        false => colors::SECONDARY_TEXT,
    };
    for &caption in buttons.iter().flatten() {
        if resting_colors.get(caption).map(|resting| resting.0) != Ok(color) {
            commands.entity(caption).insert(ui::RestingColor(color));
        }
    }
}

fn show_key_hints(
    focus: Res<InputFocus>,
    device: PageDevice,
    caps: ButtonCaps,
    rows: Query<&ControlRow>,
    steppers: Query<&ui::Stepper>,
    mut lines: Query<&mut PromptText, With<KeyHintLine>>,
) {
    let (Some(open), Some(set)) = (device.screen.opened(), device.set()) else {
        return;
    };
    let bindings = device.bindings.of_set(set);
    let focused = focus.get();
    let mut hints = vec![KeyHint::Tabs];
    if let Some(stepper) = focused.and_then(|focused| steppers.get(focused).ok()) {
        hints.push(stepper.hint());
    }
    if let Some(ControlRow(ListedControl::Action(action))) =
        focused.and_then(|focused| rows.get(focused).ok())
    {
        hints.push(KeyHint::Confirm("CHANGE"));
        if bindings.is_changed(*action) {
            hints.push(KeyHint::QuickMove("RESET"));
        }
    }
    hints.push(KeyHint::Back("BACK"));
    let shown = match open.capture {
        Capture::Off => hint_line(hints, open.viewer, &caps),
        Capture::Waiting { .. } | Capture::Spent(_) => PromptText::default(),
    };
    for mut line in &mut lines {
        line.set_if_neq(shown.clone());
    }
}

#[cfg(test)]
mod tests;
