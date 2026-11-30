//! Controller compatibility: extra SDL mappings plus per-device quirks.
//!
//! Mappings use the SDL format (<https://github.com/mdqinc/SDL_GameControllerDB>). To add a
//! controller, run `cargo run -p kyper_client --example gamepad_raw`, note its UUID and raw
//! codes (button index = HID usage - 1; axes: X=a0 Y=a1 Z=a2 Rx=a3 Ry=a4 Rz=a5), and add a line.
//!
//! Note: gilrs parses but ignores the SDL `~` (invert axis) suffix, so axis inversion is
//! handled by [`INVERT_STICK_Y`] instead.

use bevy::{
    input::{
        InputSystems,
        gamepad::{GamepadConnection, GamepadConnectionEvent, RawGamepadEvent},
    },
    prelude::*,
};
use bevy_enhanced_input::prelude::EnhancedInputSystems;

const EXTRA_MAPPINGS: &str = "\
030000005e0400008e02000020010000,8BitDo Pro 2 (XInput mode),a:b0,b:b1,back:b9,dpdown:b12,dpleft:b13,dpright:b14,dpup:b11,guide:b10,leftshoulder:b4,leftstick:b6,lefttrigger:a2,leftx:a0,lefty:a1,rightshoulder:b5,rightstick:b7,righttrigger:a5,rightx:a3,righty:a4,start:b8,x:b2,y:b3,platform:Mac OS X,
";

/// Controllers (by reported name) whose stick Y axes come out upside down.
const INVERT_STICK_Y: &[&str] = &["8BitDo Pro 2 (XInput mode)"];

/// gilrs reads extra mappings from `SDL_GAMECONTROLLERCONFIG`. Must run before the app
/// starts (before any other threads exist).
pub fn install() {
    let mut mappings = std::env::var("SDL_GAMECONTROLLERCONFIG").unwrap_or_default();
    if !mappings.is_empty() && !mappings.ends_with('\n') {
        mappings.push('\n');
    }
    mappings.push_str(EXTRA_MAPPINGS);
    // SAFETY: called at the very start of `main`, while the process is single-threaded.
    unsafe { std::env::set_var("SDL_GAMECONTROLLERCONFIG", mappings) };
}

pub fn plugin(app: &mut App) {
    app.add_systems(
        PreUpdate,
        (tag_quirky_gamepads, invert_stick_y)
            .chain()
            .after(InputSystems)
            .before(EnhancedInputSystems::Prepare),
    );
}

#[derive(Component)]
struct InvertStickY;

fn tag_quirky_gamepads(mut events: MessageReader<GamepadConnectionEvent>, mut commands: Commands) {
    for event in events.read() {
        if let GamepadConnection::Connected { name, .. } = &event.connection
            && INVERT_STICK_Y.contains(&name.as_str())
        {
            info!("gamepad {name}: inverting stick Y axes");
            commands.entity(event.gamepad).insert(InvertStickY);
        }
    }
}

/// Overwrite the processed stick Y values with the negated raw values. Runs after Bevy's
/// gamepad processing and before input actions are evaluated.
fn invert_stick_y(
    mut raw: MessageReader<RawGamepadEvent>,
    mut pads: Query<&mut Gamepad, With<InvertStickY>>,
) {
    for event in raw.read() {
        let RawGamepadEvent::Axis(axis_event) = event else {
            continue;
        };
        if !matches!(
            axis_event.axis,
            GamepadAxis::LeftStickY | GamepadAxis::RightStickY
        ) {
            continue;
        }
        if let Ok(mut pad) = pads.get_mut(axis_event.gamepad) {
            pad.analog_mut().set(axis_event.axis, -axis_event.value);
        }
    }
}
