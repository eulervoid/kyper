//! Maps devices (gamepad, keyboard & mouse) to the simulation's `ShipInput`.
//!
//! One `PlayerController` entity per local player. It owns the input context and points
//! at the ship it drives and the camera it looks through (needed for mouse aiming).
//! Each controller listens only to its player's [`InputDevice`]: a gamepad player
//! ignores the keyboard and mouse, a keyboard & mouse player ignores the gamepads.

use bevy::{ecs::system::SystemParam, prelude::*, window::PrimaryWindow};
use bevy_enhanced_input::prelude::*;
use kyper_sim::prelude::*;

use crate::roster::InputDevice;

#[derive(Component, Default, Clone)]
pub struct PlayerController;

#[derive(Component, Clone, Copy)]
pub struct ControlledShip(pub Entity);

#[derive(Component, Clone, Copy)]
pub struct ControllerCamera(pub Entity);

#[derive(InputAction)]
#[action_output(Vec2)]
struct Thrust;

#[derive(InputAction)]
#[action_output(Vec2)]
struct AimStick;

#[derive(InputAction)]
#[action_output(bool)]
struct Fire;

#[derive(InputAction)]
#[action_output(bool)]
struct Beam;

#[derive(InputAction)]
#[action_output(bool)]
struct ReelIn;

#[derive(InputAction)]
#[action_output(bool)]
struct ReelOut;

#[derive(InputAction)]
#[action_output(bool)]
struct Brake;

#[derive(InputAction)]
#[action_output(bool)]
struct Deploy;

/// Hold to call the evac transport.
#[derive(InputAction)]
#[action_output(bool)]
struct Beacon;

#[derive(InputAction)]
#[action_output(bool)]
struct UseShieldCharge;

#[derive(InputAction)]
#[action_output(bool)]
struct UseRepairKit;

/// Toggles the ship lights (fires once per press).
#[derive(InputAction)]
#[action_output(bool)]
struct ToggleLights;

/// State of a controller's light switch. Starts on, so new players can see.
#[derive(Component, Clone, Copy)]
pub struct LightSwitch {
    pub on: bool,
}

impl Default for LightSwitch {
    fn default() -> Self {
        Self { on: true }
    }
}

/// Analog value at which a button action counts as pressed. Triggers are analog and
/// Bevy can leave a small residual value after release, so "anything above zero"
/// (BEI's default) can make a trigger look stuck.
const BUTTON_ACTUATION: f32 = 0.5;

/// Stick deflection above which the right stick takes over aiming.
const STICK_AIM_THRESHOLD: f32 = 0.3;

pub fn plugin(app: &mut App) {
    app.add_plugins(EnhancedInputPlugin)
        .add_input_context::<PlayerController>()
        .add_systems(
            PreUpdate,
            (
                keep_own_device_bindings.before(EnhancedInputSystems::Update),
                write_ship_input.after(EnhancedInputSystems::Apply),
            ),
        );
}

/// BEI component that limits a context to the device's gamepad (or none).
pub fn gamepad_filter(device: InputDevice) -> GamepadDevice {
    match device {
        InputDevice::KeyboardMouse => GamepadDevice::None,
        InputDevice::Gamepad(gamepad) => GamepadDevice::Single(gamepad),
    }
}

/// Removes keyboard and mouse bindings from contexts that belong to a gamepad player.
/// (BEI filters gamepads per context with `GamepadDevice`, but not the keyboard.)
fn keep_own_device_bindings(
    mut commands: Commands,
    bindings: Query<(Entity, &Binding, &BindingOf), Added<Binding>>,
    ship_actions: Query<&ActionOf<PlayerController>>,
    menu_actions: Query<&ActionOf<crate::ui::MenuController>>,
    devices: Query<&InputDevice>,
) {
    for (entity, binding, action) in &bindings {
        let context = ship_actions
            .get(action.0)
            .map(|of| **of)
            .or_else(|_| menu_actions.get(action.0).map(|of| **of));
        let Some(device) = context.ok().and_then(|context| devices.get(context).ok()) else {
            continue;
        };
        let keyboard_or_mouse = match binding {
            Binding::Keyboard { .. }
            | Binding::MouseButton { .. }
            | Binding::MouseMotion { .. }
            | Binding::MouseWheel { .. }
            | Binding::AnyKey => true,
            Binding::GamepadButton(_) | Binding::GamepadAxis(_) | Binding::Custom(_) | Binding::None => false,
        };
        if keyboard_or_mouse && *device != InputDevice::KeyboardMouse {
            commands.entity(entity).despawn();
        }
    }
}

pub fn spawn_local_controller(commands: &mut Commands, device: InputDevice, ship: Entity, camera: Entity) -> Entity {
    commands
        .spawn_scene(bsn! {
            PlayerController
            Actions<PlayerController> [
                Action::<Thrust>::new()
                DeadZone
                Bindings [
                    {preset::cardinal::wasd_keys()}
                    --
                    {preset::axial::left_stick()}
                ]
                --
                Action::<AimStick>::new()
                Bindings [ {preset::axial::right_stick()} ]
                --
                Action::<Fire>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [
                    Binding(MouseButton::Left)
                    --
                    Binding(GamepadButton::RightTrigger2)
                ]
                --
                Action::<Beam>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [
                    Binding(MouseButton::Right)
                    --
                    Binding(GamepadButton::LeftTrigger2)
                ]
                --
                Action::<ReelIn>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [
                    Binding(KeyCode::KeyE)
                    --
                    Binding(GamepadButton::RightTrigger)
                ]
                --
                Action::<ReelOut>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [
                    Binding(KeyCode::KeyQ)
                    --
                    Binding(GamepadButton::LeftTrigger)
                ]
                --
                Action::<Brake>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [
                    Binding(KeyCode::Space)
                    --
                    Binding(GamepadButton::East)
                    --
                    Binding(GamepadButton::LeftThumb)
                ]
                --
                Action::<Deploy>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [
                    Binding(KeyCode::KeyF)
                    --
                    Binding(GamepadButton::South)
                ]
                --
                Action::<Beacon>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [
                    Binding(KeyCode::KeyX)
                    --
                    Binding(GamepadButton::West)
                ]
                --
                Action::<UseShieldCharge>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [
                    Binding(KeyCode::Digit1)
                    --
                    Binding(GamepadButton::DPadUp)
                ]
                --
                Action::<UseRepairKit>::new()
                ~Down::new(BUTTON_ACTUATION)
                Bindings [
                    Binding(KeyCode::Digit2)
                    --
                    Binding(GamepadButton::DPadDown)
                ]
                --
                Action::<ToggleLights>::new()
                ~Press::new(BUTTON_ACTUATION)
                Bindings [
                    Binding(KeyCode::KeyL)
                    --
                    Binding(GamepadButton::North)
                ]
            ]
        })
        .insert((
            device,
            gamepad_filter(device),
            ControlledShip(ship),
            ControllerCamera(camera),
            LightSwitch::default(),
        ))
        .id()
}

#[derive(SystemParam)]
struct ActionQueries<'w, 's> {
    thrust: Query<'w, 's, &'static Action<Thrust>>,
    aim_stick: Query<'w, 's, &'static Action<AimStick>>,
    fire: Query<'w, 's, &'static TriggerState, With<Action<Fire>>>,
    beam: Query<'w, 's, &'static TriggerState, With<Action<Beam>>>,
    reel_in: Query<'w, 's, &'static TriggerState, With<Action<ReelIn>>>,
    reel_out: Query<'w, 's, &'static TriggerState, With<Action<ReelOut>>>,
    brake: Query<'w, 's, &'static TriggerState, With<Action<Brake>>>,
    deploy: Query<'w, 's, &'static TriggerState, With<Action<Deploy>>>,
    beacon: Query<'w, 's, &'static TriggerState, With<Action<Beacon>>>,
    use_shield_charge: Query<'w, 's, &'static TriggerState, With<Action<UseShieldCharge>>>,
    use_repair_kit: Query<'w, 's, &'static TriggerState, With<Action<UseRepairKit>>>,
    toggle_lights: Query<'w, 's, &'static TriggerState, With<Action<ToggleLights>>>,
}

/// Value of the first action of type `A` among a controller's actions.
fn read<A: InputAction>(actions: &Actions<PlayerController>, q: &Query<&Action<A>>) -> A::Output
where
    A::Output: Default,
{
    actions
        .iter()
        .find_map(|e| q.get(e).ok().map(|a| **a))
        .unwrap_or_default()
}

/// Whether a button action of type `A` is currently firing (respects its conditions,
/// unlike the raw value).
fn pressed<A: InputAction>(
    actions: &Actions<PlayerController>,
    q: &Query<&TriggerState, With<Action<A>>>,
) -> bool {
    actions
        .iter()
        .any(|e| q.get(e).is_ok_and(|state| *state == TriggerState::Fired))
}

fn write_ship_input(
    mut controllers: Query<(
        &Actions<PlayerController>,
        &ControlledShip,
        &ControllerCamera,
        &InputDevice,
        &mut LightSwitch,
    )>,
    actions: ActionQueries,
    window: Option<Single<&Window, With<PrimaryWindow>>>,
    cameras: Query<(&Camera, &GlobalTransform)>,
    mut ships: Query<(&mut ShipInput, &GlobalTransform)>,
) {
    for (ctrl_actions, ship, camera, device, mut lights) in &mut controllers {
        if pressed(ctrl_actions, &actions.toggle_lights) {
            lights.on = !lights.on;
        }
        let Ok((mut input, ship_tf)) = ships.get_mut(ship.0) else {
            continue;
        };

        let stick = read(ctrl_actions, &actions.aim_stick);
        let aim = match *device {
            InputDevice::Gamepad(_) if stick.length() > STICK_AIM_THRESHOLD => stick,
            // Stick released: keep the current heading.
            InputDevice::Gamepad(_) => Vec2::ZERO,
            InputDevice::KeyboardMouse => window
                .as_deref()
                .and_then(|w| w.cursor_position())
                .and_then(|cursor| cursor_on_plane(&cameras, camera.0, cursor))
                .map(|p| p - ship_tf.translation().truncate())
                .unwrap_or(Vec2::ZERO),
        };

        let reel = pressed(ctrl_actions, &actions.reel_in) as i32 as f32
            - pressed(ctrl_actions, &actions.reel_out) as i32 as f32;

        // Both held: the shield charge wins.
        let use_item = if pressed(ctrl_actions, &actions.use_shield_charge) {
            Some(ItemKind::ShieldCharge)
        } else if pressed(ctrl_actions, &actions.use_repair_kit) {
            Some(ItemKind::RepairKit)
        } else {
            None
        };

        let new_input = ShipInput {
            thrust: read(ctrl_actions, &actions.thrust),
            aim,
            fire: pressed(ctrl_actions, &actions.fire),
            beam: pressed(ctrl_actions, &actions.beam),
            reel,
            brake: pressed(ctrl_actions, &actions.brake),
            deploy: pressed(ctrl_actions, &actions.deploy),
            lights: lights.on,
            beacon: pressed(ctrl_actions, &actions.beacon),
            use_item,
        }
        .sanitized();
        input.set_if_neq(new_input);
    }
}

/// Where the cursor ray hits the game plane (z = 0).
fn cursor_on_plane(
    cameras: &Query<(&Camera, &GlobalTransform)>,
    camera: Entity,
    cursor: Vec2,
) -> Option<Vec2> {
    let (camera, camera_tf) = cameras.get(camera).ok()?;
    let ray = camera.viewport_to_world(camera_tf, cursor).ok()?;
    let distance = ray.intersect_plane(Vec3::ZERO, InfinitePlane3d::new(Vec3::Z))?;
    Some(ray.get_point(distance).truncate())
}
