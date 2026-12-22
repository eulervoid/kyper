//! Look and input of the screens around a match (lobby, base station, results) and of the in-match
//! menu, shared with the HUD.
//!
//! The look follows the Departure Mono specimen (departuremono.com): the pixel font at
//! multiples of 11 px, fine 1 px rules, tiny uppercase labels beside large values, and
//! corner marks as on a technical drawing. Its dark boarding pass is the model for the
//! panels, which sit over the starfield; sage marks the focus, tan the main action.
//!
//! Menus have their own input context, [`MenuController`]: one per local player, bound to
//! that player's device, so only joined devices navigate. `bevy_input_focus` directional
//! navigation moves the focus between [`MenuItem`]s; Enter/Space (the `bevy_ui_widgets`
//! button) or the gamepad's South button activates it. Left/right change a [`Stepper`].
//! The shoulder buttons (Q/E) [`SwitchTab`] on screens with tabs, and the gamepad's North
//! button (I) [`ToggleDetails`] on screens that describe what is focused.

use bevy::{
    input_focus::{
        InputFocus, directional_navigation::DirectionalNavigationPlugin, tab_navigation::TabIndex,
    },
    math::CompassOctant,
    prelude::*,
    text::FontSmoothing,
    ui::{
        InteractionDisabled,
        auto_directional_navigation::{AutoDirectionalNavigation, AutoDirectionalNavigator},
    },
    ui_widgets::{Activate, Button, TextInput},
};
use bevy_enhanced_input::prelude::*;
use kyper_sim::fitting::{Bow, Core, Engine, Jets};
use kyper_sim::prelude::*;

use crate::GameState;
use crate::input::gamepad_filter;
use crate::roster::{InputDevice, Roster};

/// Text and fine lines.
pub const PAPER: Color = Color::srgb(0.933, 0.933, 0.933);
/// Panels; dark text on highlights.
pub const INK: Color = Color::srgb(0.165, 0.165, 0.165);
pub const PANEL: Color = Color::srgba(0.165, 0.165, 0.165, 0.92);
/// Labels and secondary text: the specimen's olive grey.
pub const DIM: Color = Color::srgb(0.56, 0.56, 0.5);
pub const RULE: Color = Color::srgba(0.933, 0.933, 0.933, 0.28);
/// Focus.
pub const SAGE: Color = Color::srgb(0.725, 0.784, 0.722);
/// The main action, and the local players.
pub const TAN: Color = Color::srgb(0.847, 0.784, 0.706);

/// Font sizes: the font is pixel-exact at multiples of 11 px. Everything is small
/// except titles.
pub const TEXT: f32 = 11.0;
pub const TITLE: f32 = 22.0;
/// Spacing unit.
pub const GAP: f32 = 11.0;

pub fn plugin(app: &mut App) {
    app.add_plugins(DirectionalNavigationPlugin)
        .init_resource::<UiFont>()
        .add_input_context::<MenuController>()
        .add_systems(OnEnter(GameState::Lobby), spawn_menu_controllers)
        .add_systems(OnEnter(GameState::Results), spawn_menu_controllers)
        .add_systems(
            Update,
            spawn_menu_controllers
                .run_if(in_state(GameState::Lobby))
                .run_if(resource_changed::<Roster>),
        )
        .add_systems(PreUpdate, navigate_menus.after(EnhancedInputSystems::Apply))
        .add_systems(
            Update,
            (
                focus_default_item,
                settle_unfocused_steppers,
                highlight_menu_items,
            )
                .chain(),
        );
}

/// Departure Mono, the game's only typeface.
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
    /// Crisp pixels: sizes should be multiples of [`TEXT`].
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
        self.text(format!("░ {}", text.to_uppercase()), TEXT, DIM)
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

/// A dark panel with a hairline border and `+` marks at its corners.
pub fn panel(font: &UiFont, width: f32) -> impl Bundle {
    let mark = |left: bool, top: bool| {
        (
            Node {
                position_type: PositionType::Absolute,
                left: if left { px(-4) } else { auto() },
                right: if left { auto() } else { px(-4) },
                top: if top { px(-6) } else { auto() },
                bottom: if top { auto() } else { px(-6) },
                ..default()
            },
            font.text("+", TEXT, PAPER),
        )
    };
    (
        Node {
            width: px(width),
            flex_direction: FlexDirection::Column,
            padding: UiRect::all(px(GAP * 1.5)),
            row_gap: px(GAP),
            border: UiRect::all(px(1)),
            ..default()
        },
        BackgroundColor(PANEL),
        BorderColor::all(RULE),
        children![
            mark(true, true),
            mark(false, true),
            mark(true, false),
            mark(false, false)
        ],
    )
}

/// A 1 px horizontal rule.
pub fn rule() -> impl Bundle {
    (
        Node {
            height: px(1),
            ..default()
        },
        BackgroundColor(RULE),
    )
}

/// Something the menu focus can land on: a `bevy_ui_widgets` button that directional
/// navigation reaches.
#[derive(Component, Default)]
#[require(Button, AutoDirectionalNavigation, TabIndex(0))]
pub struct MenuItem;

/// Where the focus goes when nothing is focused, e.g. when a screen opens.
#[derive(Component)]
pub struct DefaultFocus;

/// A menu item whose value left/right change (it receives [`Step`]).
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stepper {
    /// A list row (the base station's): left/right step it straight away, and activating
    /// it steps forward.
    Direct,
    /// A setting row (the lobby's, the configurator's), left alone: left/right move the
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

/// Switch to the tab `by` tabs over, on screens with tabs.
#[derive(Event, Debug, Clone, Copy)]
pub struct SwitchTab {
    pub by: i32,
}

/// Show or hide the details of what is focused, on screens that have them.
#[derive(Event, Debug, Clone, Copy)]
pub struct ToggleDetails;

/// The gamepad buttons and keys that [`SwitchTab`] and [`ToggleDetails`].
pub const PREVIOUS_TAB_BUTTON: GamepadButton = GamepadButton::LeftTrigger;
pub const PREVIOUS_TAB_KEY: &str = "Q";
pub const NEXT_TAB_BUTTON: GamepadButton = GamepadButton::RightTrigger;
pub const NEXT_TAB_KEY: &str = "E";
pub const DETAILS_BUTTON: GamepadButton = GamepadButton::North;
pub const DETAILS_KEY: &str = "I";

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
    let arrow =
        |caption: &'static str, by: i32| (StepArrow(by), Button, font.text(caption, TEXT, PAPER));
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
        row.spawn(font.text(caption, TEXT, PAPER));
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
            font.text("", TEXT, PAPER),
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
        BorderColor::all(PAPER),
        children![font.text(caption.to_uppercase(), TEXT, PAPER)],
    )
}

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

#[derive(InputAction)]
#[action_output(bool)]
struct PreviousTab;

#[derive(InputAction)]
#[action_output(bool)]
struct NextTab;

#[derive(InputAction)]
#[action_output(bool)]
struct PressDetails;

/// One menu controller per local player, on their device. Despawned during the match,
/// where the ship controllers take over.
fn spawn_menu_controllers(
    mut commands: Commands,
    roster: Res<Roster>,
    existing: Query<Entity, With<MenuController>>,
) {
    for controller in &existing {
        commands.entity(controller).despawn();
    }
    for device in roster.local_devices() {
        spawn_menu_controller(&mut commands, device).insert(DespawnOnEnter(GameState::Match));
    }
}

/// A menu controller on `device`. Its actions ignore what is held when it spawns until
/// released, so the press that opened a screen doesn't also press its focused button.
pub fn spawn_menu_controller<'a>(
    commands: &'a mut Commands,
    device: InputDevice,
) -> EntityCommands<'a> {
    let mut controller = commands.spawn_scene(bsn! {
        MenuController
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
            Bindings [ Binding(GamepadButton::South) ]
            --
            Action::<PreviousTab>::new()
            ActionSettings { require_reset: true }
            ~Press::default()
            Bindings [ Binding(PREVIOUS_TAB_BUTTON) -- Binding(KeyCode::KeyQ) ]
            --
            Action::<NextTab>::new()
            ActionSettings { require_reset: true }
            ~Press::default()
            Bindings [ Binding(NEXT_TAB_BUTTON) -- Binding(KeyCode::KeyE) ]
            --
            Action::<PressDetails>::new()
            ActionSettings { require_reset: true }
            ~Press::default()
            Bindings [ Binding(DETAILS_BUTTON) -- Binding(KeyCode::KeyI) ]
        ]
    });
    controller.insert((device, gamepad_filter(device)));
    controller
}

fn navigate_menus(
    mut commands: Commands,
    controllers: Query<(&Actions<MenuController>, &InputDevice)>,
    navigate: Query<(&Action<Navigate>, &TriggerState)>,
    confirm: Query<&TriggerState, With<Action<Confirm>>>,
    previous_tab: Query<&TriggerState, With<Action<PreviousTab>>>,
    next_tab: Query<&TriggerState, With<Action<NextTab>>>,
    press_details: Query<&TriggerState, With<Action<PressDetails>>>,
    mut steppers: Query<&mut Stepper>,
    text_inputs: Query<(), With<TextInput>>,
    mut navigator: AutoDirectionalNavigator,
) {
    // Typing: WASD and the arrows are the text field's, so the keyboard leaves it by mouse
    // or Tab; a gamepad moves on.
    let typing = navigator
        .input_focus()
        .is_some_and(|focused| text_inputs.contains(focused));
    for (actions, device) in &controllers {
        if typing && *device == InputDevice::KeyboardMouse {
            continue;
        }
        let direction = actions
            .iter()
            .filter_map(|action| navigate.get(action).ok())
            .find(|(_, state)| **state == TriggerState::Fired)
            .and_then(|(value, _)| Dir2::new(**value).ok());
        let confirmed = actions.iter().any(|action| {
            confirm
                .get(action)
                .is_ok_and(|state| *state == TriggerState::Fired)
        });
        let tab_by =
            i32::from(fired(actions, &next_tab)) - i32::from(fired(actions, &previous_tab));
        let details = fired(actions, &press_details);
        let focus = navigator.input_focus();

        if let Some(direction) = direction {
            let octant = CompassOctant::from(direction);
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
        if confirmed && let Some(focused) = focus {
            commands.trigger(Activate { entity: focused });
        }
        if tab_by != 0 {
            commands.trigger(SwitchTab { by: tab_by });
        }
        if details {
            commands.trigger(ToggleDetails);
        }
    }
}

/// Whether one of `actions` is the press action that `presses` finds, and it fired.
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

/// Focus the screen's [`DefaultFocus`] item whenever the focus is lost, once a local
/// player can navigate.
pub(crate) fn focus_default_item(
    mut focus: ResMut<InputFocus>,
    items: Query<(), Or<(With<MenuItem>, With<TextInput>)>>,
    default: Query<Entity, (With<DefaultFocus>, Without<InteractionDisabled>)>,
    controllers: Query<(), With<MenuController>>,
) {
    let focused_item = focus.get().is_some_and(|entity| items.contains(entity));
    if focused_item || controllers.is_empty() {
        return;
    }
    if let Some(item) = default.iter().next() {
        focus.set(item, bevy::input_focus::FocusCause::Navigated);
    }
}

/// Focused items are filled sage with dark text (tan while a setting is adjusted); disabled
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
        With<MenuItem>,
    >,
    mut texts: Query<&mut TextColor>,
) {
    for (item, mut background, mut border, children, disabled, stepper) in &mut items {
        let focused = focus.get() == Some(item);
        let adjusting = stepper == Some(&Stepper::Adjusting);
        let (fill, line, text) = match (focused, disabled, adjusting) {
            (_, true, _) => (Color::NONE, RULE, DIM),
            (true, false, true) => (TAN, TAN, INK),
            (true, false, false) => (SAGE, SAGE, INK),
            (false, false, _) => (Color::NONE, PAPER, PAPER),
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
        ItemKind::Rocket => "ROCKET",
        ItemKind::Mine => "MINE",
        ItemKind::Flare => "FLARE",
        ItemKind::Smoke => "SMOKE",
        ItemKind::Decoy => "DECOY",
        ItemKind::MiningRig => "MINING RIG",
    }
}

/// What a weapon is called in menus.
pub fn weapon_name(kind: WeaponKind) -> &'static str {
    match kind {
        WeaponKind::MiningLaser => "MINING LASER",
        WeaponKind::Cannon => "CANNON",
        WeaponKind::ChargeCannon => "CHARGE CANNON",
        WeaponKind::GrenadeLauncher => "GRENADE LAUNCHER",
    }
}

/// What a module is called in menus.
pub fn module_name(module: Module) -> &'static str {
    match module {
        Module::Bow(Bow::Basic) => "BASIC BOW",
        Module::Bow(Bow::Ram) => "RAM BOW",
        Module::Core(Core::Basic) => "BASIC CORE",
        Module::Core(Core::Large) => "LARGE CORE",
        Module::Core(Core::Fusion) => "FUSION CORE",
        Module::Frame => "FRAME",
        Module::CargoPod => "CARGO POD",
        Module::Stern => "STERN",
        Module::Engine(Engine::Small) => "SMALL ENGINE",
        Module::Engine(Engine::Large) => "LARGE ENGINE",
        Module::Engine(Engine::Vectored) => "VECTORED ENGINE",
        Module::Jets(Jets::Basic) => "BASIC JETS",
        Module::Jets(Jets::Strong) => "STRONG JETS",
        Module::Jets(Jets::Vectored) => "VECTORED JETS",
    }
}

/// What a thing is called in menus.
pub fn thing_name(thing: Thing) -> &'static str {
    match thing {
        Thing::Item(kind) => item_name(kind),
        Thing::Weapon(kind) => weapon_name(kind),
        Thing::Module(module) => module_name(module),
    }
}

/// What crystals of a kind are called in menus.
pub fn crystal_name(kind: CrystalKind) -> &'static str {
    match kind {
        CrystalKind::Common => "COMMON CRYSTALS",
        CrystalKind::Rare => "RARE CRYSTALS",
        CrystalKind::Exotic => "EXOTIC CRYSTALS",
    }
}

/// What a device is called in menus.
pub fn device_name(device: InputDevice) -> &'static str {
    match device {
        InputDevice::KeyboardMouse => "KEYBOARD + MOUSE",
        InputDevice::Gamepad(_) => "GAMEPAD",
    }
}
