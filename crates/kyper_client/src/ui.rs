//! Look and input of the screens around a match (base station, results) and of the in-match
//! menu, shared with the HUD.
//!
//! The look follows the Departure Mono specimen (departuremono.com): the pixel font at
//! 11 px, fine 1 px rules, tiny uppercase labels beside large values (in the headline font,
//! [`crate::headline`]), and corner marks as on a technical drawing. Its dark boarding pass
//! is the model for the panels, which sit over the starfield. All colours are in [`colors`].
//!
//! Menus have their own input context, [`MenuController`]: one per local player, bound to
//! that player's device, so only joined devices navigate. `bevy_input_focus` directional
//! navigation moves the focus between [`MenuItem`]s; Enter/Space (the `bevy_ui_widgets`
//! button) or the gamepad's confirm button activates it. Left/right change a [`Stepper`].
//! E confirms and Q goes back ([`GoBack`]) too, on screens without tabs ([`Tabbed`]).
//! On the base station the shoulder buttons (Q/E) [`SwitchTab`], X [`QuickMove`]s what is
//! focused, and Y pressed shortly (P) [`SwitchPlayer`]. Held, Y (F) launches ([`LaunchPress`]).

use std::borrow::Cow;

use bevy::{
    ecs::system::SystemParam,
    input_focus::{
        InputFocus, directional_navigation::DirectionalNavigationPlugin, tab_navigation::TabIndex,
    },
    math::CompassOctant,
    picking::hover::Hovered,
    prelude::*,
    text::{FontSmoothing, LineHeight},
    ui::{
        InteractionDisabled, Pressed,
        auto_directional_navigation::{AutoDirectionalNavigation, AutoDirectionalNavigator},
    },
    ui_widgets::{Activate, Button, TextInput},
};
use bevy_enhanced_input::prelude::*;
use kyper_sim::fitting::{Bow, Core, Engine, Jets};
use kyper_sim::prelude::*;

pub mod colors;

use crate::GameState;
use crate::button_labels::{ButtonLayout, ButtonLayouts, PadButton};
use crate::controls_screen;
use crate::device_takeover::DeviceTakeover;
use crate::hud;
use crate::input::{gamepad_filter, keep_own_device_bindings};
use crate::roster::{InputDevice, Roster};

/// The font size of all text but headlines ([`crate::headline`]): Departure Mono is
/// pixel-exact at multiples of 11 px.
pub const TEXT_SIZE: f32 = 11.0;
/// Spacing unit.
pub const GAP: f32 = 11.0;

pub fn plugin(app: &mut App) {
    app.add_plugins(DirectionalNavigationPlugin)
        .init_resource::<UiFont>()
        .add_input_context::<MenuController>()
        .add_systems(OnEnter(GameState::BaseStation), spawn_menu_controllers)
        .add_systems(OnEnter(GameState::Results), spawn_menu_controllers)
        .add_systems(
            Update,
            spawn_menu_controllers
                .run_if(not(in_state(GameState::Match)))
                .run_if(resource_changed::<Roster>),
        )
        .add_systems(
            PreUpdate,
            (
                follow_button_layout
                    .after(DeviceTakeover)
                    .before(EnhancedInputSystems::Prepare)
                    .before(keep_own_device_bindings),
                navigate_menus
                    .run_if(not(controls_screen::captures_input))
                    .after(EnhancedInputSystems::Apply),
            ),
        )
        .add_systems(
            Update,
            (
                focus_default_item,
                settle_unfocused_steppers,
                highlight_menu_items,
                highlight_row_buttons,
            )
                .chain(),
        );
}

/// Departure Mono, the font of all text but headlines ([`crate::headline`]).
#[derive(Resource)]
pub struct UiFont(Handle<Font>);

impl FromWorld for UiFont {
    fn from_world(world: &mut World) -> Self {
        Self(
            world
                .resource::<AssetServer>()
                .load("fonts/DepartureMono-Regular.otf"),
        )
    }
}

impl UiFont {
    /// For tests, which draw nothing.
    #[cfg(test)]
    pub fn unloaded() -> Self {
        Self(Handle::default())
    }

    pub fn is_loading(&self, asset_server: &AssetServer) -> bool {
        asset_server.load_state(&self.0).is_loading()
    }

    /// Crisp pixels: sizes should be multiples of [`TEXT_SIZE`].
    pub fn at(&self, size: f32) -> TextFont {
        TextFont {
            font: self.0.clone().into(),
            font_size: FontSize::Px(size),
            font_smoothing: FontSmoothing::None,
            ..default()
        }
    }

    pub fn text(&self, text: impl Into<String>, size: f32, color: Color) -> impl Bundle {
        (Text::new(text), self.at(size), TextColor(color))
    }

    /// A small uppercase caption, marked like the specimen's notes.
    pub fn label(&self, text: &str) -> impl Bundle {
        self.text(
            format!("░ {}", text.to_uppercase()),
            TEXT_SIZE,
            colors::SECONDARY_TEXT,
        )
    }
}

/// A full-screen layer that centres its content.
pub fn screen() -> impl Bundle {
    Node {
        width: percent(100),
        height: percent(100),
        justify_content: JustifyContent::Center,
        align_items: AlignItems::Center,
        ..default()
    }
}

/// A dark panel with a hairline border and the HUD panels' registration marks.
pub fn panel(width: f32) -> impl Bundle {
    let [top_left, top_right, bottom_left, bottom_right] =
        hud::registration_marks().map(|mark| (mark, BorderColor::all(colors::CORNER_MARK)));
    (
        Node {
            width: px(width),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(px(GAP * 1.5)),
            row_gap: px(GAP),
            border: UiRect::all(px(1)),
            ..default()
        },
        BackgroundColor(colors::MENU_BACKGROUND),
        BorderColor::all(colors::LINE),
        children![top_left, top_right, bottom_left, bottom_right],
    )
}

/// A 1 px horizontal rule.
pub fn rule() -> impl Bundle {
    (
        Node {
            height: px(1),
            ..default()
        },
        BackgroundColor(colors::LINE),
    )
}

/// A bar as in a scientific graph: `share` (0–1) of its box filled in `color`, over a
/// baseline with a tick at each quarter. `fill` marks the filled part, for whoever updates
/// it.
pub fn scale_bar(node: Node, share: f32, color: Color, fill: impl Bundle) -> impl Bundle {
    let tick = |at: f32| {
        (
            Node {
                position_type: PositionType::Absolute,
                left: percent(at),
                bottom: px(0),
                width: px(1),
                height: percent(100),
                ..default()
            },
            BackgroundColor(colors::BAR_SCALE),
        )
    };
    (
        Node {
            border: UiRect::bottom(px(1)),
            ..node
        },
        BorderColor::all(colors::BAR_SCALE),
        children![
            tick(0.0),
            tick(25.0),
            tick(50.0),
            tick(75.0),
            tick(100.0),
            (
                fill,
                Node {
                    position_type: PositionType::Absolute,
                    left: px(0),
                    bottom: px(1),
                    width: percent(share.clamp(0.0, 1.0) * 100.0),
                    height: px(4),
                    ..default()
                },
                BackgroundColor(color),
            ),
        ],
    )
}

/// Something the menu focus can land on: a `bevy_ui_widgets` button that directional
/// navigation reaches.
#[derive(Component, Default)]
#[require(Button, AutoDirectionalNavigation, TabIndex(0))]
pub struct MenuItem;

/// A [`MenuItem`] that shows by itself whether it is focused, instead of being filled.
#[derive(Component)]
pub struct OwnHighlight;

/// The colour of a text in a [`MenuItem`] while that has neither the focus nor is disabled, if it
/// isn't [`colors::TEXT`].
#[derive(Component)]
pub struct RestingColor(pub Color);

/// The frame round the icon of a thing of this class. It takes no room.
pub fn thing_frame(rarity: Rarity) -> Outline {
    Outline::new(px(1), px(0), colors::thing_frame(rarity))
}

/// Where the focus goes when nothing is focused, e.g. when a screen opens.
#[derive(Component)]
pub struct DefaultFocus;

/// A menu item whose value left/right change (it receives [`Step`]).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stepper {
    /// Left/right step it straight away: rows with nothing beside them to move the focus to.
    Direct,
    /// A row with others beside it (the match's rules), left alone: left/right move the
    /// focus like on any item, so the focus can cross columns. Activating it starts
    /// adjusting it.
    Settled,
    /// A setting row being adjusted: left/right step it, until it is activated again or
    /// the focus moves up or down (or anywhere else).
    Adjusting,
}

/// Change a [`Stepper`]'s value by `by` steps.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct Step {
    pub entity: Entity,
    pub by: i32,
}

/// The player on `device` pressed `direction`, whether or not the focus had anywhere to go: for
/// screens with something to scroll instead.
#[derive(Event, Debug, Clone, Copy)]
pub struct Navigated {
    pub device: InputDevice,
    pub direction: CompassOctant,
}

/// Switch to the tab `by` tabs over, on screens with tabs.
#[derive(Event, Debug, Clone, Copy)]
pub struct SwitchTab {
    pub by: i32,
}

/// Show the next local player's ship and hold, on the base station.
#[derive(Event, Debug, Clone, Copy)]
pub struct SwitchPlayer;

/// The back button: leave the screen, or end what it is in the middle of.
#[derive(Event, Debug, Clone, Copy)]
pub struct GoBack;

/// On the root of a screen with tabs, or pages: there Q and E switch between them
/// ([`SwitchTab`]). On a screen without, E confirms and Q goes back ([`GoBack`]).
#[derive(Component, Debug, Clone, Copy)]
pub struct Tabbed;

/// Move what the focused `entity` shows without picking a place for it: between the stash and
/// the hold, off the ship, or all of it from the stash to the trader.
#[derive(EntityEvent, Debug, Clone, Copy)]
pub struct QuickMove {
    pub entity: Entity,
}

/// The keys that start something and that end it, wherever nothing else needs them: in flight by
/// default, and in the menus without tabs beside Enter and Escape.
pub const INTERACT_KEY: KeyCode = KeyCode::KeyE;
pub const BACK_KEY: KeyCode = KeyCode::KeyQ;
/// The gamepad button that goes back everywhere.
pub const BACK_BUTTON: PadButton = PadButton::Cancel;

/// The gamepad buttons and keys that [`SwitchTab`], [`SwitchPlayer`], [`QuickMove`] and launch.
pub const PREVIOUS_TAB_BUTTON: GamepadButton = GamepadButton::LeftTrigger;
pub const PREVIOUS_TAB_KEY: KeyCode = BACK_KEY;
pub const NEXT_TAB_BUTTON: GamepadButton = GamepadButton::RightTrigger;
pub const NEXT_TAB_KEY: KeyCode = INTERACT_KEY;
/// Shares the button that launches: that one is held.
pub const SWITCH_PLAYER_BUTTON: PadButton = PadButton::Launch;
pub const SWITCH_PLAYER_KEY: KeyCode = KeyCode::KeyP;
pub const QUICK_MOVE_KEY: KeyCode = KeyCode::KeyX;
pub const LAUNCH_KEY: KeyCode = KeyCode::KeyF;

/// Let go within this time, the button that also launches switches the player. Held longer, it
/// was meant to launch, also if it is let go before it does.
const SHORT_PRESS_SECS: f32 = 0.3;

/// Left/right arrow next to a stepper's value, for the mouse: steps its parent row `0`.
#[derive(Component)]
pub struct StepArrow(pub i32);

/// A [`Stepper`] row: `caption`, then the value between `<` and `>` arrows that step it.
/// `value` marks the value's text. The caller observes [`Step`] on the returned row.
pub fn spawn_stepper_row<'a>(
    parent: &'a mut ChildSpawnerCommands,
    font: &UiFont,
    caption: &str,
    value: impl Bundle,
    value_width: f32,
) -> EntityCommands<'a> {
    let arrow = |caption: &'static str, by: i32| {
        (
            StepArrow(by),
            Button,
            font.text(caption, TEXT_SIZE, colors::TEXT),
        )
    };
    let mut row = parent.spawn((
        MenuItem,
        Stepper::Settled,
        Node {
            padding: UiRect::axes(px(GAP / 2.0), px(3)),
            align_items: AlignItems::Center,
            ..default()
        },
    ));
    row.observe(adjust_on_activate).with_children(|row| {
        row.spawn(font.text(caption, TEXT_SIZE, colors::TEXT));
        row.spawn((
            arrow("<", -1),
            Node {
                margin: UiRect::left(auto()),
                ..default()
            },
        ))
        .observe(step_from_arrow);
        row.spawn((
            value,
            font.text("", TEXT_SIZE, colors::TEXT),
            TextLayout::justify(Justify::Center),
            Node {
                width: px(value_width),
                ..default()
            },
        ));
        row.spawn(arrow(">", 1)).observe(step_from_arrow);
    });
    row
}

pub fn step_from_arrow(
    activate: On<Activate>,
    arrows: Query<(&StepArrow, &ChildOf)>,
    mut commands: Commands,
) {
    if let Ok((arrow, row)) = arrows.get(activate.entity) {
        commands.trigger(Step {
            entity: row.parent(),
            by: arrow.0,
        });
    }
}

/// A bordered menu button with a centred caption.
pub fn menu_button(font: &UiFont, caption: &str) -> impl Bundle {
    (
        MenuItem,
        Node {
            padding: UiRect::axes(px(GAP), px(4)),
            border: UiRect::all(px(1)),
            justify_content: JustifyContent::Center,
            ..default()
        },
        BorderColor::all(colors::TEXT),
        children![font.text(caption.to_uppercase(), TEXT_SIZE, colors::TEXT)],
    )
}

/// How tall the buttons in a panel's header are, and the line of its title
/// ([`HeadlineSize::Header`](crate::headline::HeadlineSize)).
const HEADER_BUTTON_HEIGHT: f32 = 24.0;

/// For the header's title, so that its row is no taller than the buttons.
pub fn header_line_height() -> LineHeight {
    LineHeight::Px(HEADER_BUTTON_HEIGHT)
}

/// The box of a button in a panel's header, for the mouse: the other devices have shortcuts.
pub fn header_button_node() -> Node {
    Node {
        height: px(HEADER_BUTTON_HEIGHT),
        padding: UiRect::horizontal(px(GAP)),
        border: UiRect::all(px(1)),
        align_items: AlignItems::Center,
        ..default()
    }
}

/// A small button within a [`MenuItem`] row, for the mouse: the focus lands on the row, which
/// has keys and gamepad buttons of its own for it.
#[derive(Component, Default)]
#[require(Button, Hovered)]
pub struct RowButton;

/// Menu input of one local player.
#[derive(Component, Default, Clone)]
pub struct MenuController;

/// Move the focus; left/right on a [`Stepper`] change its value.
#[derive(InputAction)]
#[action_output(Vec2)]
struct Navigate;

/// Activate the focused item (gamepads; the keyboard goes through the button widget).
#[derive(InputAction)]
#[action_output(bool)]
struct Confirm;

/// Go back (gamepads, and Escape).
#[derive(InputAction)]
#[action_output(bool)]
struct Cancel;

/// The previous tab, or on the keyboard, on a screen without tabs, back.
#[derive(InputAction)]
#[action_output(bool)]
struct PreviousTab;

/// The next tab, or on the keyboard, on a screen without tabs, confirm.
#[derive(InputAction)]
#[action_output(bool)]
struct NextTab;

#[derive(InputAction)]
#[action_output(bool)]
struct NextPlayer;

#[derive(InputAction)]
#[action_output(bool)]
struct MoveQuickly;

/// Goes on for as long as the button is held.
#[derive(InputAction)]
#[action_output(bool)]
struct HoldLaunch;

/// The button that launches, on the local players' devices.
#[derive(SystemParam)]
pub struct LaunchPress<'w, 's> {
    controllers: Query<'w, 's, (&'static Actions<MenuController>, &'static InputDevice)>,
    presses: Query<'w, 's, &'static TriggerState, With<Action<HoldLaunch>>>,
    typing: Typing<'w, 's>,
}

impl LaunchPress<'_, '_> {
    pub fn is_held(&self) -> bool {
        self.controllers
            .iter()
            .any(|(actions, &device)| !self.typing.on(device) && fired(actions, &self.presses))
    }
}

/// Whether the keyboard writes into a text field, so its letters are no shortcuts.
#[derive(SystemParam)]
pub struct Typing<'w, 's> {
    focus: Res<'w, InputFocus>,
    text_inputs: Query<'w, 's, (), With<TextInput>>,
}

impl Typing<'_, '_> {
    pub fn on(&self, device: InputDevice) -> bool {
        let in_text = || {
            let focused = self.focus.get();
            focused.is_some_and(|focused| self.text_inputs.contains(focused))
        };
        device == InputDevice::KeyboardMouse && in_text()
    }
}

/// One menu controller per local player, on their device. Despawned during the match,
/// where the ship controllers take over.
fn spawn_menu_controllers(
    mut commands: Commands,
    roster: Res<Roster>,
    layouts: ButtonLayouts,
    existing: Query<Entity, With<MenuController>>,
) {
    for controller in &existing {
        commands.entity(controller).despawn();
    }
    for device in roster.local_devices() {
        spawn_menu_controller(&mut commands, device, layouts.of_device(device))
            .insert(DespawnOnEnter(GameState::Match));
    }
}

/// A gamepad's layout changed: its buttons may do something else. Like when they spawn, the
/// actions ignore what is held until released.
fn follow_button_layout(
    mut commands: Commands,
    layouts: ButtonLayouts,
    controllers: Query<(Entity, &InputDevice, &ButtonLayout), With<MenuController>>,
) {
    for (controller, &device, &bound) in &controllers {
        let layout = layouts.of_device(device);
        if layout != bound {
            commands
                .entity(controller)
                .despawn_related::<Actions<MenuController>>()
                .insert(layout)
                .apply_scene(menu_actions(layout));
        }
    }
}

/// A menu controller on `device`, bound for `layout`. Its actions ignore what is held when it spawns until
/// released, so the press that opened a screen doesn't also press its focused button.
pub fn spawn_menu_controller<'a>(
    commands: &'a mut Commands,
    device: InputDevice,
    layout: ButtonLayout,
) -> EntityCommands<'a> {
    let mut controller = commands.spawn_scene(menu_actions(layout));
    controller.insert((MenuController, device, layout, gamepad_filter(device)));
    controller
}

fn menu_actions(layout: ButtonLayout) -> impl Scene {
    let confirm = layout.position(PadButton::Confirm);
    let back = layout.position(BACK_BUTTON);
    let switch_player = layout.position(SWITCH_PLAYER_BUTTON);
    let quick_move = layout.position(PadButton::QuickMove);
    let launch = layout.position(PadButton::Launch);
    bsn! {
        Actions<MenuController> [
            Action::<Navigate>::new()
            ActionSettings { require_reset: true }
            DeadZone
            // Repeats while held, after a pause; in real time, so it works while paused.
            ~Pulse::new(0.15).with_initial_delay(0.4).with_time_kind(TimeKind::Real)
            Bindings [
                {preset::cardinal::arrows()}
                --
                {preset::cardinal::wasd_keys()}
                --
                {preset::cardinal::dpad()}
                --
                {preset::axial::left_stick()}
            ]
            --
            Action::<Confirm>::new()
            ActionSettings { require_reset: true }
            ~Press::default()
            Bindings [ Binding({confirm}) ]
            --
            Action::<Cancel>::new()
            ActionSettings { require_reset: true }
            ~Press::default()
            Bindings [ Binding({back}) -- Binding(KeyCode::Escape) ]
            --
            Action::<PreviousTab>::new()
            ActionSettings { require_reset: true }
            ~Press::default()
            Bindings [ Binding(PREVIOUS_TAB_BUTTON) -- Binding(PREVIOUS_TAB_KEY) ]
            --
            Action::<NextTab>::new()
            ActionSettings { require_reset: true }
            ~Press::default()
            Bindings [ Binding(NEXT_TAB_BUTTON) -- Binding(NEXT_TAB_KEY) ]
            --
            Action::<NextPlayer>::new()
            ActionSettings { require_reset: true }
            Bindings [
                Binding({switch_player})
                ~Tap::new(SHORT_PRESS_SECS).with_time_kind(TimeKind::Real)
                --
                Binding(SWITCH_PLAYER_KEY)
                ~Press::default()
            ]
            --
            Action::<MoveQuickly>::new()
            ActionSettings { require_reset: true }
            ~Press::default()
            Bindings [ Binding({quick_move}) -- Binding(QUICK_MOVE_KEY) ]
            --
            Action::<HoldLaunch>::new()
            ActionSettings { require_reset: true }
            Bindings [ Binding({launch}) -- Binding(LAUNCH_KEY) ]
        ]
    }
}

fn navigate_menus(
    mut commands: Commands,
    keys: Res<ButtonInput<KeyCode>>,
    controllers: Query<(&Actions<MenuController>, &InputDevice)>,
    navigate: Query<(&Action<Navigate>, &TriggerState)>,
    confirm: Query<&TriggerState, With<Action<Confirm>>>,
    cancel: Query<&TriggerState, With<Action<Cancel>>>,
    previous_tab: Query<&TriggerState, With<Action<PreviousTab>>>,
    next_tab: Query<&TriggerState, With<Action<NextTab>>>,
    next_player: Query<&TriggerState, With<Action<NextPlayer>>>,
    quick_move: Query<&TriggerState, With<Action<MoveQuickly>>>,
    mut steppers: Query<&mut Stepper>,
    text_inputs: Query<(), With<TextInput>>,
    disabled: Query<(), With<InteractionDisabled>>,
    tabbed: Query<(), With<Tabbed>>,
    mut navigator: AutoDirectionalNavigator,
) {
    // Typing: letters, left and right are the text field's, so the keyboard leaves it up or
    // down; a gamepad moves on.
    let typing = navigator
        .input_focus()
        .is_some_and(|focused| text_inputs.contains(focused));
    for (actions, device) in &controllers {
        if typing && *device == InputDevice::KeyboardMouse {
            if keys.just_pressed(KeyCode::ArrowUp) {
                _ = navigator.navigate(CompassOctant::North);
            } else if keys.just_pressed(KeyCode::ArrowDown) {
                _ = navigator.navigate(CompassOctant::South);
            }
            continue;
        }
        let direction = actions
            .iter()
            .filter_map(|action| navigate.get(action).ok())
            .find(|(_, state)| **state == TriggerState::Fired)
            .and_then(|(value, _)| Dir2::new(**value).ok());
        let (next, previous) = (fired(actions, &next_tab), fired(actions, &previous_tab));
        // Without tabs, Q and E are back and confirm; the shoulder buttons do nothing.
        let has_tabs = !tabbed.is_empty();
        let keys_act = !has_tabs && *device == InputDevice::KeyboardMouse;
        let confirmed = fired(actions, &confirm) || (keys_act && next);
        let goes_back = fired(actions, &cancel) || (keys_act && previous);
        let tab_by = match has_tabs {
            true => i32::from(next) - i32::from(previous),
            false => 0,
        };
        let focus = navigator.input_focus();

        if let Some(direction) = direction {
            let octant = CompassOctant::from(direction);
            commands.trigger(Navigated {
                device: *device,
                direction: octant,
            });
            let sideways = matches!(octant, CompassOctant::East | CompassOctant::West);
            let stepper =
                focus.and_then(|focused| Some((focused, steppers.get_mut(focused).ok()?)));
            match stepper {
                Some((entity, stepper))
                    if sideways && matches!(*stepper, Stepper::Direct | Stepper::Adjusting) =>
                {
                    let by = if octant == CompassOctant::East { 1 } else { -1 };
                    commands.trigger(Step { entity, by });
                }
                Some((_, mut stepper)) if *stepper == Stepper::Adjusting => {
                    *stepper = Stepper::Settled;
                    _ = navigator.navigate(octant);
                }
                // No neighbour that way: stay put.
                _ => _ = navigator.navigate(octant),
            }
        }
        if confirmed
            && let Some(focused) = focus
            && !disabled.contains(focused)
        {
            commands.trigger(Activate { entity: focused });
        }
        if goes_back {
            commands.trigger(GoBack);
        }
        if tab_by != 0 {
            commands.trigger(SwitchTab { by: tab_by });
        }
        if fired(actions, &next_player) {
            commands.trigger(SwitchPlayer);
        }
        if fired(actions, &quick_move)
            && let Some(focused) = focus
        {
            commands.trigger(QuickMove { entity: focused });
        }
    }
}

/// Whether one of `actions` is the action that `presses` finds, and it fired.
fn fired<A: InputAction>(
    actions: &Actions<MenuController>,
    presses: &Query<&TriggerState, With<Action<A>>>,
) -> bool {
    actions.iter().any(|action| {
        presses
            .get(action)
            .is_ok_and(|state| *state == TriggerState::Fired)
    })
}

/// A setting row starts or stops being adjusted when activated (clicked, or confirmed on).
fn adjust_on_activate(activate: On<Activate>, mut steppers: Query<&mut Stepper>) {
    if let Ok(mut stepper) = steppers.get_mut(activate.entity) {
        *stepper = match *stepper {
            Stepper::Settled => Stepper::Adjusting,
            Stepper::Adjusting => Stepper::Settled,
            Stepper::Direct => Stepper::Direct,
        };
    }
}

/// A setting row the focus left is left alone again.
fn settle_unfocused_steppers(focus: Res<InputFocus>, mut steppers: Query<(Entity, &mut Stepper)>) {
    for (entity, mut stepper) in &mut steppers {
        if *stepper == Stepper::Adjusting && focus.get() != Some(entity) {
            *stepper = Stepper::Settled;
        }
    }
}

/// List rows step forward when activated (clicked, or confirmed on).
pub fn step_on_activate(activate: On<Activate>, mut commands: Commands) {
    commands.trigger(Step {
        entity: activate.entity,
        by: 1,
    });
}

/// Focus the screen's [`DefaultFocus`] item (or any other while that one is disabled)
/// whenever the focus is lost, once a local player can navigate.
pub(crate) fn focus_default_item(
    mut focus: ResMut<InputFocus>,
    items: Query<(), Or<(With<MenuItem>, With<TextInput>)>>,
    enabled: Query<(Entity, Has<DefaultFocus>), (With<MenuItem>, Without<InteractionDisabled>)>,
    controllers: Query<(), With<MenuController>>,
) {
    let focused_item = focus.get().is_some_and(|entity| items.contains(entity));
    if focused_item || controllers.is_empty() {
        return;
    }
    let default = enabled.iter().find(|(_, default)| *default);
    if let Some((item, _)) = default.or_else(|| enabled.iter().next()) {
        focus.set(item, bevy::input_focus::FocusCause::Navigated);
    }
}

/// Focused items are filled with dark text ([`colors::FOCUS`], or [`colors::EMPHASIS`] while a
/// setting is adjusted); disabled
/// ones are dimmed.
fn highlight_menu_items(
    focus: Res<InputFocus>,
    mut items: Query<
        (
            Entity,
            &mut BackgroundColor,
            &mut BorderColor,
            &Children,
            Has<InteractionDisabled>,
            Option<&Stepper>,
        ),
        (With<MenuItem>, Without<OwnHighlight>),
    >,
    mut texts: Query<(&mut TextColor, Option<&RestingColor>)>,
) {
    for (item, mut background, mut border, children, disabled, stepper) in &mut items {
        let focused = focus.get() == Some(item);
        let adjusting = stepper == Some(&Stepper::Adjusting);
        // `None`: each text in its resting colour.
        let (fill, line, text) = match (focused, disabled, adjusting) {
            (_, true, _) => (Color::NONE, colors::LINE, Some(colors::SECONDARY_TEXT)),
            (true, false, true) => (
                colors::EMPHASIS,
                colors::EMPHASIS,
                Some(colors::TEXT_ON_HIGHLIGHT),
            ),
            (true, false, false) => (
                colors::FOCUS,
                colors::FOCUS,
                Some(colors::TEXT_ON_HIGHLIGHT),
            ),
            (false, false, _) => (Color::NONE, colors::TEXT, None),
        };
        background.set_if_neq(BackgroundColor(fill));
        border.set_if_neq(BorderColor::all(line));
        for child in children {
            if let Ok((mut color, resting)) = texts.get_mut(*child) {
                let resting = resting.map_or(colors::TEXT, |resting| resting.0);
                color.set_if_neq(TextColor(text.unwrap_or(resting)));
            }
        }
    }
}

/// Row buttons are framed; they fill under the mouse, and with [`colors::EMPHASIS`] while
/// pressed. Disabled ones lose their frame and fade. On the focused row all of it is dark,
/// like its text.
fn highlight_row_buttons(
    focus: Res<InputFocus>,
    mut buttons: Query<
        (
            &ChildOf,
            &Children,
            &Hovered,
            Has<Pressed>,
            Has<InteractionDisabled>,
            &mut BackgroundColor,
            &mut BorderColor,
        ),
        With<RowButton>,
    >,
    mut texts: Query<&mut TextColor>,
) {
    for (row, children, hovered, pressed, disabled, mut background, mut border) in &mut buttons {
        let on_focused_row = focus.get() == Some(row.parent());
        let (line, text, inverse) = match on_focused_row {
            true => (
                colors::TEXT_ON_HIGHLIGHT,
                colors::TEXT_ON_HIGHLIGHT,
                colors::FOCUS,
            ),
            false => (colors::LINE, colors::TEXT, colors::TEXT_ON_HIGHLIGHT),
        };
        let (fill, line, text) = if disabled {
            let faded = if on_focused_row {
                colors::DISABLED_TEXT_ON_HIGHLIGHT
            } else {
                colors::DISABLED_TEXT
            };
            (Color::NONE, Color::NONE, faded)
        } else if pressed {
            (
                colors::EMPHASIS,
                colors::EMPHASIS,
                colors::TEXT_ON_HIGHLIGHT,
            )
        } else if hovered.get() {
            (text, text, inverse)
        } else {
            (Color::NONE, line, text)
        };
        background.set_if_neq(BackgroundColor(fill));
        border.set_if_neq(BorderColor::all(line));
        for child in children {
            if let Ok(mut color) = texts.get_mut(*child) {
                color.set_if_neq(TextColor(text));
            }
        }
    }
}

/// Shows `shown`, reporting a change only if it is one (text is laid out again on each).
pub fn set_text(text: &mut Mut<Text>, shown: impl Into<String>) {
    let shown = shown.into();
    if text.0 != shown {
        text.0 = shown;
    }
}

/// Makes `button` usable or not; `disabled` is whether it is disabled now.
pub fn enable(commands: &mut Commands, button: Entity, disabled: bool, enabled: bool) {
    match (enabled, disabled) {
        (true, true) => _ = commands.entity(button).remove::<InteractionDisabled>(),
        (false, false) => _ = commands.entity(button).insert(InteractionDisabled),
        (true, false) | (false, true) => {}
    }
}

/// Seconds as `MM:SS`.
pub fn clock(secs: f64) -> String {
    let secs = secs.max(0.0).ceil() as u64;
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

/// What an item is called in menus.
pub fn item_name(kind: ItemKind) -> &'static str {
    match kind {
        ItemKind::ShieldCharge => "SHIELD CHARGE",
        ItemKind::RepairKit => "REPAIR KIT",
        ItemKind::BasicProbe => "PROBE",
        ItemKind::DroneProbe => "DRONE PROBE",
        ItemKind::Prospector => "PROSPECTOR",
        ItemKind::CollectorDrone => "COLLECTOR DRONE",
        ItemKind::Rocket => "ROCKET",
        ItemKind::Mine => "MINE",
        ItemKind::EmpRocket => "EMP ROCKET",
        ItemKind::EmpMine => "EMP MINE",
        ItemKind::Flare => "FLARE",
        ItemKind::Smoke => "SMOKE",
        ItemKind::Decoy => "DECOY",
        ItemKind::MiningRig => "MINING RIG",
        ItemKind::CompressingRig => "COMPRESSING RIG",
        ItemKind::CanisterDepot => "CANISTER DEPOT",
        ItemKind::Synthesizer => "SYNTHESIZER",
        ItemKind::SentryKit => "SENTRY KIT",
        ItemKind::WarpBeacon => "WARP BEACON",
    }
}

/// What a weapon is called in menus.
pub fn weapon_name(kind: WeaponKind) -> &'static str {
    match kind {
        WeaponKind::MiningLaser => "MINING LASER",
        WeaponKind::Cannon => "CANNON",
        WeaponKind::ChargeCannon => "CHARGE CANNON",
        WeaponKind::GrenadeLauncher => "GRENADE LAUNCHER",
        WeaponKind::IonCannon => "ION CANNON",
    }
}

/// What a module is called in menus.
pub fn module_name(module: Module) -> &'static str {
    match module {
        Module::Bow(Bow::Basic) => "BASIC BOW",
        Module::Bow(Bow::Ram) => "RAM BOW",
        Module::Bow(Bow::Scanner) => "SCANNER BOW",
        Module::Bow(Bow::Salvage) => "SALVAGE BOW",
        Module::Core(Core::Basic) => "BASIC CORE",
        Module::Core(Core::Large) => "LARGE CORE",
        Module::Core(Core::Fusion) => "FUSION CORE",
        Module::Frame => "FRAME",
        Module::CargoPod => "CARGO POD",
        Module::Stern => "STERN",
        Module::Engine(Engine::Small) => "SMALL ENGINE",
        Module::Engine(Engine::Large) => "LARGE ENGINE",
        Module::Engine(Engine::Double) => "DOUBLE ENGINE",
        Module::Engine(Engine::Vectored) => "VECTORED ENGINE",
        Module::Jets(Jets::Basic) => "BASIC JETS",
        Module::Jets(Jets::Strong) => "STRONG JETS",
        Module::Jets(Jets::Vectored) => "VECTORED JETS",
    }
}

/// What a thing is called in menus: a damaged part with what is left of it, `LARGE ENGINE 60%`.
pub fn thing_name(thing: Thing) -> Cow<'static, str> {
    match thing {
        Thing::Item(kind) => item_name(kind).into(),
        Thing::Weapon(kind) => weapon_name(kind).into(),
        Thing::Module(module) => module_name(module).into(),
        Thing::DamagedPart(DamagedPart { module, condition }) => {
            format!("{} {}%", module_name(module), condition.percent()).into()
        }
        Thing::Valuable(kind) => valuable_name(kind).into(),
        Thing::Material(kind) => material_name(kind).into(),
        Thing::Substance(kind) => substance_name(kind).into(),
    }
}

/// What a valuable is called in menus: a data core with the class of what it holds.
pub fn valuable_name(kind: Valuable) -> &'static str {
    match kind {
        Valuable::Relic => "RELIC",
        Valuable::DataCore(Rarity::Common) => "COMMON DATA CORE",
        Valuable::DataCore(Rarity::Rare) => "RARE DATA CORE",
        Valuable::DataCore(Rarity::Exotic) => "EXOTIC DATA CORE",
        Valuable::DataCore(Rarity::Legendary) => "LEGENDARY DATA CORE",
    }
}

/// What a material is called in menus.
pub fn material_name(kind: MaterialKind) -> &'static str {
    match kind {
        MaterialKind::Scrap => "SCRAP",
        MaterialKind::Electronics => "ELECTRONICS",
        MaterialKind::DroneCore => "DRONE CORE",
    }
}

/// What a substance is called, everywhere the player reads of it: the one place to rename it.
pub fn substance_name(kind: SubstanceKind) -> &'static str {
    match kind {
        SubstanceKind::Brack => "BRACK",
        SubstanceKind::Halcene => "HALCENE",
        SubstanceKind::Morvane => "MORVANE",
        SubstanceKind::Pressed => "PRESSED BRACK",
        SubstanceKind::Fused => "BRACENE",
    }
}

/// What the gas in rocks is called, likewise. It is no substance (`kyper_sim::gas`).
pub const ETHRINE_NAME: &str = "ETHRINE";
/// Its class: as rare as Morvane.
pub const ETHRINE_RARITY: Rarity = Rarity::Exotic;

/// What a device is called in menus.
pub fn device_name(device: InputDevice) -> &'static str {
    match device {
        InputDevice::KeyboardMouse => "KEYBOARD + MOUSE",
        InputDevice::Gamepad(_) => "GAMEPAD",
    }
}
