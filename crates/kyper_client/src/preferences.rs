//! What the base station's settings tab and the in-match menu share: how the local players
//! steer, what type their controllers are and how the game draws, as steppers, and the list of the ship's controls.

use bevy::prelude::*;

use crate::bindings::{ControllerTypes, ShipAction, ShipBindings};
use crate::button_labels::{ButtonCaps, ButtonLayouts, LayoutChoice, PadButton};
use crate::graphics::{GraphicsMode, RenderScale};
use crate::input::{Control, ControlGroup, ShipControls, SteeringByDevice, SteeringScheme};
use crate::match_menu::{MENU_BUTTON, MENU_KEY};
use crate::prompt::{PromptText, prompt};
use crate::roster::InputDevice;
use crate::ui::{self, GAP, Step, TEXT_SIZE, UiFont, colors};

pub fn plugin(app: &mut App) {
    app.add_systems(Update, (show_preferences, fill_control_lists));
}

/// A choice of this machine's players, whatever match they play, shown as a stepper row.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preference {
    /// How the player on keyboard and mouse steers.
    KeyboardSteering,
    /// How the players on gamepads steer.
    GamepadSteering,
    /// Which type of controller this device is, if it is one: what its buttons are called, and
    /// which of them confirms and cancels. Each controller has its own.
    ControllerType(InputDevice),
    /// Full graphics, or eco for weaker devices.
    Graphics,
    /// How many pixels the views are drawn with.
    RenderScale,
}

/// Shows the value of the preference whose row it is in.
#[derive(Component)]
struct PreferenceValue;

impl Preference {
    /// The rows for the player on `device`.
    fn all(device: InputDevice) -> [Preference; 5] {
        [
            Preference::KeyboardSteering,
            Preference::GamepadSteering,
            Preference::ControllerType(device),
            Preference::Graphics,
            Preference::RenderScale,
        ]
    }

    /// The player goes on with `device`.
    pub fn show_device(&mut self, device: InputDevice) {
        match self {
            Preference::ControllerType(shown) => *shown = device,
            Preference::KeyboardSteering
            | Preference::GamepadSteering
            | Preference::Graphics
            | Preference::RenderScale => {}
        }
    }

    fn caption(self) -> &'static str {
        match self {
            Preference::KeyboardSteering => "KEYBOARD STEERING",
            Preference::GamepadSteering => "GAMEPAD STEERING",
            Preference::ControllerType(_) => "CONTROLLER",
            Preference::Graphics => "GRAPHICS",
            Preference::RenderScale => "RENDER SCALE",
        }
    }

    /// Room (px) for the longest value.
    fn value_width(self) -> f32 {
        match self {
            Preference::KeyboardSteering
            | Preference::GamepadSteering
            | Preference::Graphics
            | Preference::RenderScale => 88.0,
            Preference::ControllerType(_) => 126.0,
        }
    }

    fn value(
        self,
        steering: SteeringByDevice,
        graphics: GraphicsMode,
        render_scale: RenderScale,
        layouts: &ButtonLayouts,
    ) -> String {
        match self {
            Preference::KeyboardSteering => scheme_name(steering.keyboard_mouse).into(),
            Preference::GamepadSteering => scheme_name(steering.gamepad).into(),
            Preference::ControllerType(InputDevice::KeyboardMouse) => "-".into(),
            Preference::ControllerType(InputDevice::Gamepad(gamepad)) => {
                let name = layouts.of_gamepad(gamepad).name();
                match layouts.choice(gamepad) {
                    LayoutChoice::Detected => format!("AUTO: {name}"),
                    LayoutChoice::Chosen(_) => name.into(),
                }
            }
            Preference::Graphics => graphics.label().into(),
            Preference::RenderScale => render_scale.label().into(),
        }
    }

    /// What the value picked now means.
    pub fn explanation(
        self,
        steering: SteeringByDevice,
        graphics: GraphicsMode,
        render_scale: RenderScale,
        caps: &ButtonCaps,
    ) -> PromptText {
        match self {
            Preference::KeyboardSteering => {
                let key = caps.action(InputDevice::KeyboardMouse, ShipAction::HoldHeading);
                scheme_explanation(steering.keyboard_mouse, prompt![key])
            }
            Preference::GamepadSteering => scheme_explanation(
                steering.gamepad,
                caps.connected_action(ShipAction::HoldHeading),
            ),
            Preference::ControllerType(InputDevice::KeyboardMouse) => {
                prompt!["PICK UP A CONTROLLER TO SET ITS TYPE."]
            }
            Preference::ControllerType(InputDevice::Gamepad(gamepad)) => {
                let layout = caps.bindings.layouts.of_gamepad(gamepad);
                let detected = match caps.bindings.layouts.choice(gamepad) {
                    LayoutChoice::Detected => "AUTO, DETECTED AS ",
                    LayoutChoice::Chosen(_) => "",
                };
                prompt![
                    detected,
                    layout.name(),
                    ": ",
                    caps.pad(gamepad, PadButton::Confirm),
                    " CONFIRMS, ",
                    caps.pad(gamepad, PadButton::Cancel),
                    " CANCELS. PICK THE TYPE WHOSE BUTTONS LOOK LIKE YOURS."
                ]
            }
            Preference::Graphics => prompt![match graphics {
                GraphicsMode::Full => "FULL: EVERYTHING IS DRAWN.",
                GraphicsMode::Eco => {
                    "ECO, FOR WEAKER DEVICES: HARDER SHADOWS AND COARSER FOG. YOU SEE AS MUCH AS WITH FULL."
                }
            }],
            Preference::RenderScale => prompt![match render_scale {
                RenderScale::Full => "100 %: THE WORLD IS DRAWN AS SHARP AS THE SCREEN.",
                RenderScale::ThreeQuarters => {
                    "75 %: THE WORLD IS A LITTLE SOFTER, FOR A SMOOTHER GAME ON DENSE SCREENS. THE HUD STAYS SHARP."
                }
                RenderScale::Half => {
                    "50 %: THE WORLD IS SOFT, FOR THE SMOOTHEST GAME ON DENSE SCREENS. THE HUD STAYS SHARP."
                }
            }],
        }
    }
}

fn scheme_name(scheme: SteeringScheme) -> &'static str {
    match scheme {
        SteeringScheme::Absolute => "TWIN-STICK",
        SteeringScheme::Relative => "ROTATE",
        SteeringScheme::Point => "POINT",
    }
}

/// What a scheme means, for a player who holds the heading with `hold_heading`.
fn scheme_explanation(scheme: SteeringScheme, hold_heading: PromptText) -> PromptText {
    match scheme {
        SteeringScheme::Absolute => {
            prompt!["TWIN-STICK: THE SHIP THRUSTS THE WAY YOU PUSH, WHEREVER IT POINTS."]
        }
        SteeringScheme::Relative => prompt![
            "ROTATE: LEFT AND RIGHT TURN THE SHIP, UP THRUSTS THE WAY IT POINTS. HOLD ",
            hold_heading,
            " TO STRAFE INSTEAD OF TURNING."
        ],
        SteeringScheme::Point => prompt![
            "POINT: THE SHIP TURNS THE WAY YOU PUSH AND BURNS ITS ENGINES. HOLD ",
            hold_heading,
            " TO STRAFE INSTEAD OF TURNING."
        ],
    }
}

fn next_scheme(scheme: SteeringScheme, by: i32) -> SteeringScheme {
    let schemes = [
        SteeringScheme::Relative,
        SteeringScheme::Point,
        SteeringScheme::Absolute,
    ];
    let index = schemes.iter().position(|other| *other == scheme);
    let next = index.unwrap_or(0) as i32 + by;
    schemes[next.rem_euclid(schemes.len() as i32) as usize]
}

/// The rows for the player on `device`.
pub fn spawn_preference_rows(
    parent: &mut ChildSpawnerCommands,
    font: &UiFont,
    device: InputDevice,
) {
    for preference in Preference::all(device) {
        ui::spawn_stepper_row(
            parent,
            font,
            preference.caption(),
            PreferenceValue,
            preference.value_width(),
        )
        // Nothing beside them: left/right change them straight away.
        .insert((preference, ui::Stepper::Direct))
        .observe(ui::step_on_activate)
        .observe(step_preference);
    }
}

fn step_preference(
    step: On<Step>,
    mut controller_types: ControllerTypes,
    rows: Query<&Preference>,
    layouts: ButtonLayouts,
    mut steering: ResMut<SteeringByDevice>,
    mut graphics: ResMut<GraphicsMode>,
    mut render_scale: ResMut<RenderScale>,
) {
    match rows.get(step.entity) {
        Ok(Preference::KeyboardSteering) => {
            steering.keyboard_mouse = next_scheme(steering.keyboard_mouse, step.by);
        }
        Ok(Preference::GamepadSteering) => {
            steering.gamepad = next_scheme(steering.gamepad, step.by);
        }
        Ok(Preference::ControllerType(InputDevice::KeyboardMouse)) => {}
        Ok(&Preference::ControllerType(InputDevice::Gamepad(gamepad))) => {
            let choice = layouts.choice(gamepad).stepped(step.by);
            controller_types.choose(gamepad, choice);
        }
        Ok(Preference::Graphics) => *graphics = graphics.toggled(),
        Ok(Preference::RenderScale) => *render_scale = render_scale.stepped(step.by),
        Err(_) => {}
    }
}

fn show_preferences(
    steering: Res<SteeringByDevice>,
    graphics: Res<GraphicsMode>,
    render_scale: Res<RenderScale>,
    layouts: ButtonLayouts,
    rows: Query<&Preference>,
    mut values: Query<(&ChildOf, &mut Text), With<PreferenceValue>>,
) {
    for (row, mut text) in &mut values {
        if let Ok(preference) = rows.get(row.parent()) {
            let value = preference.value(*steering, *graphics, *render_scale, &layouts);
            ui::set_text(&mut text, value);
        }
    }
}

/// The controls of the ship of the player on this device, listed once their actions are
/// there: in a match the ship's, elsewhere `input::spawn_listed_controls`. Listed anew when
/// the steering changes, as not every scheme uses every control, and when the actions are bound
/// anew, after a change or for another layout of the gamepad.
#[derive(Component)]
pub struct ControlList(pub InputDevice);

/// The groups, in two columns of about the same length.
const CONTROL_COLUMNS: [&[ControlGroup]; 2] = [
    &[ControlGroup::Fly, ControlGroup::Inventory],
    &[
        ControlGroup::Fight,
        ControlGroup::Collect,
        ControlGroup::Leave,
    ],
];

impl ControlList {
    /// Its two columns share the width it is given.
    pub fn bundle(device: InputDevice) -> impl Bundle {
        (
            ControlList(device),
            Node {
                flex_grow: 1.0,
                flex_basis: px(0),
                column_gap: px(GAP * 3.0),
                ..default()
            },
        )
    }
}

fn group_caption(group: ControlGroup) -> &'static str {
    match group {
        ControlGroup::Fly => "Fly",
        ControlGroup::Fight => "Fight",
        ControlGroup::Collect => "Collect",
        ControlGroup::Inventory => "Inventory",
        ControlGroup::Leave => "Leave",
    }
}

fn fill_control_lists(
    mut commands: Commands,
    font: Res<UiFont>,
    controls: ShipControls,
    caps: ButtonCaps,
    steering: Res<SteeringByDevice>,
    controllers: Query<(&InputDevice, Ref<ShipBindings>)>,
    lists: Query<(Entity, &ControlList, Has<Children>)>,
) {
    for (list, &ControlList(device), listed) in &lists {
        let rebound = controllers
            .iter()
            .any(|(controller, bindings)| *controller == device && bindings.is_changed());
        if listed && !steering.is_changed() && !rebound {
            continue;
        }
        let mut controls = controls.rows(device);
        if controls.is_empty() {
            continue;
        }
        controls.push(Control {
            group: ControlGroup::Leave,
            name: "MENU",
            input: prompt![caps.fixed(device, MENU_KEY, MENU_BUTTON)],
        });
        let mut list = commands.entity(list);
        list.despawn_related::<Children>();
        list.with_children(|list| {
            for groups in CONTROL_COLUMNS {
                list.spawn(Node {
                    flex_direction: FlexDirection::Column,
                    flex_grow: 1.0,
                    flex_basis: px(0),
                    row_gap: px(GAP),
                    ..default()
                })
                .with_children(|column| {
                    for &group in groups {
                        let controls = controls.iter().filter(|control| control.group == group);
                        spawn_control_group(column, &font, group, controls);
                    }
                });
            }
        });
    }
}

fn spawn_control_group<'a>(
    column: &mut ChildSpawnerCommands,
    font: &UiFont,
    group: ControlGroup,
    controls: impl Iterator<Item = &'a Control>,
) {
    column
        .spawn(Node {
            flex_direction: FlexDirection::Column,
            row_gap: px(3),
            ..default()
        })
        .with_children(|rows| {
            rows.spawn(font.label(group_caption(group)));
            for control in controls {
                rows.spawn((
                    Node {
                        justify_content: JustifyContent::SpaceBetween,
                        ..default()
                    },
                    children![
                        font.text(control.name, TEXT_SIZE, colors::TEXT),
                        (
                            control.input.clone(),
                            font.text("", TEXT_SIZE, colors::EMPHASIS),
                        ),
                    ],
                ));
            }
        });
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;
    use crate::bindings::SavedControls;

    /// Stepping one device's row changes its scheme and leaves the other's alone.
    #[test]
    fn steering_rows_step_their_own_device() {
        let mut world = World::new();
        world.init_resource::<SavedControls>();
        world.init_resource::<SteeringByDevice>();
        world.init_resource::<GraphicsMode>();
        world.init_resource::<RenderScale>();
        world.add_observer(step_preference);
        let mut expected = SteeringByDevice::default();
        let row = world.spawn(Preference::GamepadSteering).id();
        world.trigger(Step { entity: row, by: 1 });
        expected.gamepad = SteeringScheme::Relative;
        assert_eq!(*world.resource::<SteeringByDevice>(), expected);
        let row = world.spawn(Preference::KeyboardSteering).id();
        world.trigger(Step { entity: row, by: 1 });
        expected.keyboard_mouse = SteeringScheme::Point;
        assert_eq!(*world.resource::<SteeringByDevice>(), expected);
    }

    /// The explanations name the hold heading button of their device, where it does
    /// something.
    #[test]
    fn explanations_say_what_holding_the_heading_does() {
        let mut world = World::new();
        world.init_resource::<SavedControls>();
        let explain = |world: &mut World, preference: Preference, scheme| {
            let steering = SteeringByDevice {
                keyboard_mouse: scheme,
                gamepad: scheme,
            };
            world
                .run_system_once(move |caps: ButtonCaps| {
                    preference.explanation(steering, GraphicsMode::Full, RenderScale::Full, &caps)
                })
                .unwrap()
        };
        for (preference, hold) in [
            (Preference::KeyboardSteering, "HOLD [SHIFT]"),
            (Preference::GamepadSteering, "HOLD [B]"),
        ] {
            assert!(
                explain(&mut world, preference, SteeringScheme::Relative)
                    .to_string()
                    .contains(hold)
            );
            assert!(
                explain(&mut world, preference, SteeringScheme::Point)
                    .to_string()
                    .contains(hold)
            );
            assert!(
                !explain(&mut world, preference, SteeringScheme::Absolute)
                    .to_string()
                    .contains("HOLD")
            );
        }
    }

    /// Each controller has its own type, and stepping it goes round.
    #[test]
    fn the_controller_row_sets_the_type_of_its_own_controller() {
        let mut world = World::new();
        world.init_resource::<SavedControls>();
        world.init_resource::<SteeringByDevice>();
        world.init_resource::<GraphicsMode>();
        world.init_resource::<RenderScale>();
        world.add_observer(step_preference);
        let mut pad = || {
            let name = Name::new("8BitDo Pro 2 (XInput mode)");
            InputDevice::Gamepad(world.spawn((name, Gamepad::default())).id())
        };
        let (own, other) = (pad(), pad());
        let row = world.spawn(Preference::ControllerType(own)).id();
        let shown = |world: &mut World, device| {
            world
                .run_system_once(move |layouts: ButtonLayouts| {
                    Preference::ControllerType(device).value(
                        SteeringByDevice::default(),
                        GraphicsMode::Full,
                        RenderScale::Full,
                        &layouts,
                    )
                })
                .unwrap()
        };
        assert_eq!(shown(&mut world, own), "AUTO: SWITCH");
        for expected in ["XBOX", "PLAYSTATION", "SWITCH", "AUTO: SWITCH", "XBOX"] {
            world.trigger(Step { entity: row, by: 1 });
            world.flush();
            assert_eq!(shown(&mut world, own), expected);
            assert_eq!(shown(&mut world, other), "AUTO: SWITCH");
        }
        assert_eq!(shown(&mut world, InputDevice::KeyboardMouse), "-");
    }
}
