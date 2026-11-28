//! Debug tooling. F1: world inspector, F2: tuning (flight, weapon, beam, asteroids), F3: physics gizmos.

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
    .add_systems(Update, (toggle_physics_gizmos, log_gamepads));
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
