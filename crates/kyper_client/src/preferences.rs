//! What the base station's settings tab and the in-match menu share: how the local players
//! steer and how the game draws, as steppers. The controls have a screen of their own
//! (`controls_screen`).

use bevy::prelude::*;

use crate::bindings::ShipAction;
use crate::button_labels::ButtonCaps;
use crate::graphics::{GraphicsMode, RenderScale};
use crate::input::{SteeringByDevice, SteeringScheme};
use crate::prompt::{PromptText, prompt};
use crate::roster::InputDevice;
use crate::ui::{self, Step, UiFont};

pub fn plugin(app: &mut App) {
    app.add_systems(Update, show_preferences);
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

/// Shows the value of the preference whose row it is in.
#[derive(Component)]
struct PreferenceValue;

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

/// Room (px) for a preference's longest value.
const VALUE_WIDTH: f32 = 88.0;

pub fn spawn_preference_rows(parent: &mut ChildSpawnerCommands, font: &UiFont) {
    for preference in Preference::ALL {
        ui::spawn_stepper_row(
            parent,
            font,
            preference.caption(),
            PreferenceValue,
            VALUE_WIDTH,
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
    rows: Query<&Preference>,
    mut values: Query<(&ChildOf, &mut Text), With<PreferenceValue>>,
) {
    for (row, mut text) in &mut values {
        if let Ok(preference) = rows.get(row.parent()) {
            let value = preference.value(*steering, *graphics, *render_scale);
            ui::set_text(&mut text, value);
        }
    }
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
}
