//! What the base station's settings tab and the in-match menu share: how the local players
//! steer and how the game draws, as steppers. The controls have a screen of their own
//! (`controls_screen`).
//!
//! What the players choose in the rows is saved and holds in the next runs too. A value from an
//! environment variable goes before the saved one, for that run, and is not saved; nor is what
//! is changed in F2.

use std::path::PathBuf;

use bevy::prelude::*;
use kyper_profile::preferences_path;
use serde::{Deserialize, Serialize};

use crate::bindings::ShipAction;
use crate::button_labels::ButtonCaps;
use crate::graphics::{GraphicsMode, RenderScale};
use crate::input::{SteeringByDevice, SteeringScheme};
use crate::prompt::{PromptText, prompt};
use crate::roster::InputDevice;
use crate::storage::Storage;
use crate::ui::{self, Step, UiFont};

pub fn plugin(app: &mut App) {
    start_with(app, PreferenceChoices::from_env(), SavedPreferences::load());
}

/// Starts the game with the values of `env`, then the saved ones, then the defaults.
fn start_with(app: &mut App, env: PreferenceChoices, saved: SavedPreferences) {
    let choices = env.or(saved.choices);
    let default_steering = SteeringByDevice::default();
    app.insert_resource(SteeringByDevice {
        keyboard_mouse: choices
            .keyboard_steering
            .unwrap_or(default_steering.keyboard_mouse),
        gamepad: choices.gamepad_steering.unwrap_or(default_steering.gamepad),
    })
    .insert_resource(choices.graphics.unwrap_or_default())
    .insert_resource(choices.render_scale.unwrap_or_default())
    .insert_resource(saved)
    .add_systems(Update, show_preferences)
    .add_systems(
        Last,
        save_preferences
            .run_if(resource_changed::<SavedPreferences>)
            .run_if(not(resource_added::<SavedPreferences>)),
    );
}

/// The value of each [`Preference`] that somebody picked; the others have the default of the
/// version that runs.
#[derive(Serialize, Deserialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[serde(default)]
struct PreferenceChoices {
    keyboard_steering: Option<SteeringScheme>,
    gamepad_steering: Option<SteeringScheme>,
    graphics: Option<GraphicsMode>,
    render_scale: Option<RenderScale>,
}

impl PreferenceChoices {
    fn from_env() -> Self {
        let steering = SteeringScheme::from_env();
        Self {
            keyboard_steering: steering,
            gamepad_steering: steering,
            graphics: GraphicsMode::from_env(),
            render_scale: RenderScale::from_env(),
        }
    }

    /// These, and those of `other` where there is none here.
    fn or(self, other: Self) -> Self {
        Self {
            keyboard_steering: self.keyboard_steering.or(other.keyboard_steering),
            gamepad_steering: self.gamepad_steering.or(other.gamepad_steering),
            graphics: self.graphics.or(other.graphics),
            render_scale: self.render_scale.or(other.render_scale),
        }
    }
}

/// What the players of this machine chose in the rows, in this run and earlier ones. Saved
/// whenever it changes.
#[derive(Resource, Debug, Default)]
struct SavedPreferences {
    choices: PreferenceChoices,
    storage: Storage,
}

impl SavedPreferences {
    fn load() -> Self {
        match preferences_path() {
            Some(path) => Self::load_from(path),
            None => {
                warn!("no place for the preferences: they won't be kept");
                Self::default()
            }
        }
    }

    fn load_from(path: PathBuf) -> Self {
        let (choices, storage) = Storage::load(path);
        Self { choices, storage }
    }
}

fn save_preferences(mut saved: ResMut<SavedPreferences>) {
    // Where they are saved is no change to save.
    let SavedPreferences { choices, storage } = saved.bypass_change_detection();
    if let Err(error) = storage.save(choices) {
        warn!("the preferences aren't saved: {error}");
    }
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
    mut saved: ResMut<SavedPreferences>,
) {
    match rows.get(step.entity) {
        Ok(Preference::KeyboardSteering) => {
            steering.keyboard_mouse = next_scheme(steering.keyboard_mouse, step.by);
            saved.choices.keyboard_steering = Some(steering.keyboard_mouse);
        }
        Ok(Preference::GamepadSteering) => {
            steering.gamepad = next_scheme(steering.gamepad, step.by);
            saved.choices.gamepad_steering = Some(steering.gamepad);
        }
        Ok(Preference::Graphics) => {
            *graphics = graphics.toggled();
            saved.choices.graphics = Some(*graphics);
        }
        Ok(Preference::RenderScale) => {
            *render_scale = render_scale.stepped(step.by);
            saved.choices.render_scale = Some(*render_scale);
        }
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
    use std::path::Path;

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
        world.init_resource::<SavedPreferences>();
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

    /// An empty directory for a test's file; `name` tells the tests apart.
    fn directory(name: &str) -> PathBuf {
        let directory =
            std::env::temp_dir().join(format!("kyper-preferences-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        directory
    }

    /// A run of the game with its preferences in `path` and `env` from environment variables.
    fn run(path: &Path, env: PreferenceChoices) -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins)
            .add_observer(step_preference);
        let saved = SavedPreferences::load_from(path.to_path_buf());
        start_with(&mut app, env, saved);
        app.update();
        app
    }

    fn step(app: &mut App, preference: Preference) {
        let row = app.world_mut().spawn(preference).id();
        app.world_mut().trigger(Step { entity: row, by: 1 });
        app.update();
    }

    /// The values the game runs with.
    fn values(app: &App) -> (SteeringByDevice, GraphicsMode, RenderScale) {
        let world = app.world();
        (
            *world.resource::<SteeringByDevice>(),
            *world.resource::<GraphicsMode>(),
            *world.resource::<RenderScale>(),
        )
    }

    #[test]
    fn the_next_run_has_what_was_chosen() {
        let directory = directory("runs");
        let path = directory.join("preferences.ron");
        let mut app = run(&path, PreferenceChoices::default());
        assert!(!path.exists(), "nothing chosen yet");
        let defaults = values(&app);
        for preference in Preference::ALL {
            step(&mut app, preference);
        }
        let chosen = values(&app);
        assert_ne!(chosen.0.keyboard_mouse, defaults.0.keyboard_mouse);
        assert_ne!(chosen.0.gamepad, defaults.0.gamepad);
        assert_ne!(chosen.1, defaults.1);
        assert_ne!(chosen.2, defaults.2);
        assert_eq!(values(&run(&path, PreferenceChoices::default())), chosen);
        std::fs::remove_dir_all(directory).unwrap();
    }

    /// Environment variables go before the file, and stay out of it when another preference is
    /// saved.
    #[test]
    fn values_from_the_environment_are_not_saved() {
        let directory = directory("environment");
        let path = directory.join("preferences.ron");
        let mut app = run(&path, PreferenceChoices::default());
        step(&mut app, Preference::GamepadSteering);
        let (saved_steering, ..) = values(&app);

        let env = PreferenceChoices {
            keyboard_steering: Some(SteeringScheme::Point),
            gamepad_steering: Some(SteeringScheme::Point),
            graphics: Some(GraphicsMode::Eco),
            render_scale: None,
        };
        let mut app = run(&path, env);
        step(&mut app, Preference::RenderScale);
        let (steering, graphics, render_scale) = values(&app);
        assert_eq!(steering.keyboard_mouse, SteeringScheme::Point);
        assert_eq!(steering.gamepad, SteeringScheme::Point);
        assert_eq!(graphics, GraphicsMode::Eco);

        let app = run(&path, PreferenceChoices::default());
        let expected = (saved_steering, GraphicsMode::Full, render_scale);
        assert_eq!(values(&app), expected);
        std::fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn a_broken_file_gives_defaults_and_is_moved_aside() {
        let directory = directory("broken");
        let path = directory.join("preferences.ron");
        let broken = "(graphics: Some(";
        std::fs::write(&path, broken).unwrap();
        let mut app = run(&path, PreferenceChoices::default());
        let defaults = (
            SteeringByDevice::default(),
            GraphicsMode::default(),
            RenderScale::default(),
        );
        assert_eq!(values(&app), defaults);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken);
        step(&mut app, Preference::Graphics);
        let aside = directory.join("preferences.broken-1.ron");
        assert_eq!(std::fs::read_to_string(aside).unwrap(), broken);
        let app = run(&path, PreferenceChoices::default());
        assert_eq!(values(&app).1, GraphicsMode::Eco);
        std::fs::remove_dir_all(directory).unwrap();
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
