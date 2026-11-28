//! Debug tooling. F1: world inspector, F2: tuning, F3: physics gizmos, F4: reveal all
//! (see `render`).
//!
//! `KYPER_SCREENSHOT=<file.png>` saves a screenshot after a few seconds and exits
//! (to check visuals without looking at the window).

use avian2d::prelude::*;
use bevy::{input::common_conditions::input_toggle_active, prelude::*};
use bevy_egui::EguiPlugin;
use bevy_inspector_egui::quick::{ResourceInspectorPlugin, WorldInspectorPlugin};
use kyper_sim::{asteroid::AsteroidFieldConfig, prelude::*};

pub fn plugin(app: &mut App) {
    app.add_plugins((
        EguiPlugin::default(),
        WorldInspectorPlugin::new().run_if(input_toggle_active(false, KeyCode::F1)),
        ResourceInspectorPlugin::<ShipConfig>::default()
            .run_if(input_toggle_active(false, KeyCode::F2)),
        ResourceInspectorPlugin::<WeaponConfig>::default()
            .run_if(input_toggle_active(false, KeyCode::F2)),
        ResourceInspectorPlugin::<BeamConfig>::default()
            .run_if(input_toggle_active(false, KeyCode::F2)),
        ResourceInspectorPlugin::<AsteroidFieldConfig>::default()
            .run_if(input_toggle_active(false, KeyCode::F2)),
        ResourceInspectorPlugin::<CrystalConfig>::default()
            .run_if(input_toggle_active(false, KeyCode::F2)),
        ResourceInspectorPlugin::<CanisterConfig>::default()
            .run_if(input_toggle_active(false, KeyCode::F2)),
        PhysicsDebugPlugin,
    ))
    .add_systems(Startup, |mut store: ResMut<GizmoConfigStore>| {
        store.config_mut::<PhysicsGizmos>().0.enabled = false;
    })
    .add_systems(Update, (toggle_physics_gizmos, log_gamepads, screenshot_and_exit));
}

/// Logs gamepad connections and (throttled) raw input, to diagnose controller issues.
fn log_gamepads(
    mut connections: MessageReader<bevy::input::gamepad::GamepadConnectionEvent>,
    gamepads: Query<(Entity, &Gamepad)>,
    time: Res<Time>,
    mut last_log: Local<f32>,
) {
    for event in connections.read() {
        info!("gamepad {:?}: {:?}", event.gamepad, event.connection);
    }
    if time.elapsed_secs() - *last_log < 0.5 {
        return;
    }
    for (entity, pad) in &gamepads {
        let pressed: Vec<_> = pad.get_pressed().collect();
        let (l, r) = (pad.left_stick(), pad.right_stick());
        if !pressed.is_empty() || l.length() > 0.1 || r.length() > 0.1 {
            info!("gamepad {entity}: left {l:.2} right {r:.2} pressed {pressed:?}");
            *last_log = time.elapsed_secs();
        }
    }
}

fn toggle_physics_gizmos(keys: Res<ButtonInput<KeyCode>>, mut store: ResMut<GizmoConfigStore>) {
    if keys.just_pressed(KeyCode::F3) {
        let config = store.config_mut::<PhysicsGizmos>().0;
        config.enabled = !config.enabled;
    }
}

fn screenshot_and_exit(
    mut commands: Commands,
    time: Res<Time<Real>>,
    mut taken: Local<bool>,
    mut exit: MessageWriter<AppExit>,
) {
    use bevy::render::view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk};
    let Ok(path) = std::env::var("KYPER_SCREENSHOT") else {
        return;
    };
    let secs: f32 = std::env::var("KYPER_SCREENSHOT_SECS")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(4.0);
    let elapsed = time.elapsed_secs();
    if !*taken && elapsed > secs {
        *taken = true;
        commands
            .spawn(Screenshot::primary_window())
            .observe(save_to_disk(path))
            .observe(|_: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
                exit.write(AppExit::Success);
            });
    }
    // Fallback; normally the app exits once the screenshot is saved.
    if elapsed > secs + 20.0 {
        exit.write(AppExit::Success);
    }
}
