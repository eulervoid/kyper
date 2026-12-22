//! What the base station's settings tab and the in-match menu share: how the local players
//! steer and how the game draws, as steppers, and the list of the ship's controls.

use bevy::prelude::*;

use crate::button_labels::ButtonLabels;
use crate::graphics::GraphicsMode;
use crate::input::{Control, ControlGroup, ShipControls, SteeringScheme};
use crate::match_menu::{MENU_BUTTON, MENU_KEY_LABEL};
use crate::roster::InputDevice;
use crate::ui::{self, GAP, PAPER, Step, TAN, TEXT, UiFont};

pub fn plugin(app: &mut App) {
    app.add_systems(Update, (show_preferences, fill_control_lists));
}

/// A choice of this machine's players, whatever match they play, shown as a stepper row.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Preference {
    /// How the local players steer.
    Steering,
    /// Full graphics, or eco for weaker devices.
    Graphics,
}

/// Shows a preference's value.
#[derive(Component)]
struct PreferenceValue(Preference);

impl Preference {
    const ALL: [Preference; 2] = [Preference::Steering, Preference::Graphics];

    fn caption(self) -> &'static str {
        match self {
            Preference::Steering => "STEERING",
            Preference::Graphics => "GRAPHICS",
        }
    }

    fn value(self, steering: SteeringScheme, graphics: GraphicsMode) -> &'static str {
        match self {
            Preference::Steering => match steering {
                SteeringScheme::Absolute => "TWIN-STICK",
                SteeringScheme::Relative => "ROTATE",
                SteeringScheme::Point => "POINT",
            },
            Preference::Graphics => graphics.label(),
        }
    }

    /// What the value picked now means.
    pub fn explanation(self, steering: SteeringScheme, graphics: GraphicsMode) -> &'static str {
        match self {
            Preference::Steering => match steering {
                SteeringScheme::Absolute => {
                    "TWIN-STICK: THE SHIP THRUSTS THE WAY YOU PUSH, WHEREVER IT POINTS."
                }
                SteeringScheme::Relative => {
                    "ROTATE: LEFT AND RIGHT TURN THE SHIP, UP THRUSTS THE WAY IT POINTS."
                }
                SteeringScheme::Point => {
                    "POINT: THE SHIP TURNS THE WAY YOU PUSH AND BURNS ITS ENGINES."
                }
            },
            Preference::Graphics => match graphics {
                GraphicsMode::Full => "FULL: EVERYTHING IS DRAWN.",
                GraphicsMode::Eco => {
                    "ECO, FOR WEAKER DEVICES: HARDER SHADOWS AND COARSER FOG. YOU SEE AS MUCH AS WITH FULL."
                }
            },
        }
    }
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
    mut steering: ResMut<SteeringScheme>,
    mut graphics: ResMut<GraphicsMode>,
) {
    match rows.get(step.entity) {
        Ok(Preference::Steering) => {
            let schemes = [
                SteeringScheme::Relative,
                SteeringScheme::Point,
                SteeringScheme::Absolute,
            ];
            let index = schemes.iter().position(|scheme| *scheme == *steering);
            let next = index.unwrap_or(0) as i32 + step.by;
            *steering = schemes[next.rem_euclid(schemes.len() as i32) as usize];
        }
        Ok(Preference::Graphics) => *graphics = graphics.toggled(),
        Err(_) => {}
    }
}

fn show_preferences(
    steering: Res<SteeringScheme>,
    graphics: Res<GraphicsMode>,
    mut values: Query<(&PreferenceValue, &mut Text)>,
) {
    for (PreferenceValue(preference), mut text) in &mut values {
        ui::set_text(&mut text, preference.value(*steering, *graphics));
    }
}

/// The controls of the ship of the player on this device, listed once their actions are
/// there: in a match the ship's, elsewhere `input::spawn_listed_controls`.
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
    lists: Query<(Entity, &ControlList), Without<Children>>,
) {
    for (list, &ControlList(device)) in &lists {
        let mut controls = controls.rows(device);
        if controls.is_empty() {
            continue;
        }
        controls.push(Control {
            group: ControlGroup::Leave,
            name: "MENU",
            input: labels.label(device, MENU_KEY_LABEL, MENU_BUTTON).into(),
        });
        commands.entity(list).with_children(|list| {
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
                        font.text(control.name, TEXT, PAPER),
                        font.text(control.input.clone(), TEXT, TAN),
                    ],
                ));
            }
        });
}
