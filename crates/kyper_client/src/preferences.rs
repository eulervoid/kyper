//! What the base station's settings tab and the in-match menu share: how the local players
//! steer and how the game draws, as steppers, and the list of the ship's controls.

use bevy::prelude::*;

use crate::button_labels::ButtonLabels;
use crate::graphics::{GraphicsMode, RenderScale};
use crate::input::{
    Control, ControlGroup, HOLD_HEADING_BUTTON, HOLD_HEADING_KEY_LABEL, ShipControls,
    SteeringByDevice, SteeringScheme,
};
use crate::match_menu::{MENU_BUTTON, MENU_KEY_LABEL};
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
    /// Full graphics, or eco for weaker devices.
    Graphics,
    /// How many pixels the views are drawn with.
    RenderScale,
}

/// Shows a preference's value.
#[derive(Component)]
struct PreferenceValue(Preference);

impl Preference {
    const ALL: [Preference; 4] = [
        Preference::KeyboardSteering,
        Preference::GamepadSteering,
        Preference::Graphics,
        Preference::RenderScale,
    ];

    fn caption(self) -> &'static str {
        match self {
            Preference::KeyboardSteering => "KEYBOARD STEERING",
            Preference::GamepadSteering => "GAMEPAD STEERING",
            Preference::Graphics => "GRAPHICS",
            Preference::RenderScale => "RENDER SCALE",
        }
    }

    fn value(
        self,
        steering: SteeringByDevice,
        graphics: GraphicsMode,
        render_scale: RenderScale,
    ) -> &'static str {
        match self {
            Preference::KeyboardSteering => scheme_name(steering.keyboard_mouse),
            Preference::GamepadSteering => scheme_name(steering.gamepad),
            Preference::Graphics => graphics.label(),
            Preference::RenderScale => render_scale.label(),
        }
    }

    /// What the value picked now means.
    pub fn explanation(
        self,
        steering: SteeringByDevice,
        graphics: GraphicsMode,
        render_scale: RenderScale,
        labels: &ButtonLabels,
    ) -> String {
        match self {
            Preference::KeyboardSteering => {
                scheme_explanation(steering.keyboard_mouse, HOLD_HEADING_KEY_LABEL)
            }
            Preference::GamepadSteering => {
                scheme_explanation(steering.gamepad, &labels.connected(HOLD_HEADING_BUTTON))
            }
            Preference::Graphics => match graphics {
                GraphicsMode::Full => "FULL: EVERYTHING IS DRAWN.",
                GraphicsMode::Eco => {
                    "ECO, FOR WEAKER DEVICES: HARDER SHADOWS AND COARSER FOG. YOU SEE AS MUCH AS WITH FULL."
                }
            }
            .into(),
            Preference::RenderScale => match render_scale {
                RenderScale::Full => "100 %: THE WORLD IS DRAWN AS SHARP AS THE SCREEN.",
                RenderScale::ThreeQuarters => {
                    "75 %: THE WORLD IS A LITTLE SOFTER, FOR A SMOOTHER GAME ON DENSE SCREENS. THE HUD STAYS SHARP."
                }
                RenderScale::Half => {
                    "50 %: THE WORLD IS SOFT, FOR THE SMOOTHEST GAME ON DENSE SCREENS. THE HUD STAYS SHARP."
                }
            }
            .into(),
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
fn scheme_explanation(scheme: SteeringScheme, hold_heading: &str) -> String {
    match scheme {
        SteeringScheme::Absolute => {
            "TWIN-STICK: THE SHIP THRUSTS THE WAY YOU PUSH, WHEREVER IT POINTS.".into()
        }
        SteeringScheme::Relative => format!(
            "ROTATE: LEFT AND RIGHT TURN THE SHIP, UP THRUSTS THE WAY IT POINTS. HOLD {hold_heading} TO STRAFE INSTEAD OF TURNING."
        ),
        SteeringScheme::Point => format!(
            "POINT: THE SHIP TURNS THE WAY YOU PUSH AND BURNS ITS ENGINES. HOLD {hold_heading} TO STRAFE INSTEAD OF TURNING."
        ),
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

pub fn spawn_preference_rows(parent: &mut ChildSpawnerCommands, font: &UiFont) {
    for preference in Preference::ALL {
        ui::spawn_stepper_row(
            parent,
            font,
            preference.caption(),
            PreferenceValue(preference),
            88.0,
        )
        // Nothing beside them: left/right change them straight away.
        .insert((preference, ui::Stepper::Direct))
        .observe(ui::step_on_activate)
        .observe(step_preference);
    }
}

fn step_preference(
    step: On<Step>,
    rows: Query<&Preference>,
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
        Ok(Preference::Graphics) => *graphics = graphics.toggled(),
        Ok(Preference::RenderScale) => *render_scale = render_scale.stepped(step.by),
        Err(_) => {}
    }
}

fn show_preferences(
    steering: Res<SteeringByDevice>,
    graphics: Res<GraphicsMode>,
    render_scale: Res<RenderScale>,
    mut values: Query<(&PreferenceValue, &mut Text)>,
) {
    for (PreferenceValue(preference), mut text) in &mut values {
        ui::set_text(
            &mut text,
            preference.value(*steering, *graphics, *render_scale),
        );
    }
}

/// The controls of the ship of the player on this device, listed once their actions are
/// there: in a match the ship's, elsewhere `input::spawn_listed_controls`. Listed anew when
/// the steering changes, as not every scheme uses every control.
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
    labels: ButtonLabels,
    steering: Res<SteeringByDevice>,
    lists: Query<(Entity, &ControlList, Has<Children>)>,
) {
    for (list, &ControlList(device), listed) in &lists {
        if listed && !steering.is_changed() {
            continue;
        }
        let mut controls = controls.rows(device);
        if controls.is_empty() {
            continue;
        }
        controls.push(Control {
            group: ControlGroup::Leave,
            name: "MENU",
            input: labels.label(device, MENU_KEY_LABEL, MENU_BUTTON).into(),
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
                        font.text(control.input.clone(), TEXT_SIZE, colors::EMPHASIS),
                    ],
                ));
            }
        });
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    /// Stepping one device's row changes its scheme and leaves the other's alone.
    #[test]
    fn steering_rows_step_their_own_device() {
        let mut world = World::new();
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
        let explain = |world: &mut World, preference: Preference, scheme| {
            let steering = SteeringByDevice {
                keyboard_mouse: scheme,
                gamepad: scheme,
            };
            world
                .run_system_once(move |labels: ButtonLabels| {
                    preference.explanation(steering, GraphicsMode::Full, RenderScale::Full, &labels)
                })
                .unwrap()
        };
        for (preference, hold) in [
            (Preference::KeyboardSteering, "HOLD SHIFT"),
            (Preference::GamepadSteering, "HOLD (B)"),
        ] {
            assert!(explain(&mut world, preference, SteeringScheme::Relative).contains(hold));
            assert!(explain(&mut world, preference, SteeringScheme::Point).contains(hold));
            assert!(!explain(&mut world, preference, SteeringScheme::Absolute).contains("HOLD"));
        }
    }
}
