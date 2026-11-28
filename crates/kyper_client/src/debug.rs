//! Debug tooling. F1: world inspector, F2: tuning, F3: physics gizmos, F4: reveal all
//! (see `render`), F5: the sim's light test (to check the rendered lighting against it).
//!
//! `KYPER_SCREENSHOT=<file.png>` saves a screenshot after a few seconds and exits
//! (to check visuals without looking at the window).
//!
//! `KYPER_QUICKSTART=1` skips the lobby once: the keyboard & mouse joins and the match
//! starts. `KYPER_QUICKSTART=<secs>` also sets the match length.

use avian2d::prelude::*;
use bevy::{input::common_conditions::input_toggle_active, prelude::*};
use bevy_egui::EguiPlugin;
use bevy_inspector_egui::quick::{ResourceInspectorPlugin, WorldInspectorPlugin};
use kyper_sim::{
    asteroid::AsteroidFieldConfig,
    light::{ShipLight, blocked_by_asteroid, in_star_shadow},
    prelude::*,
};

use crate::GameState;
use crate::camera::FollowCamera;
use crate::roster::{InputDevice, Roster};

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
        ResourceInspectorPlugin::<LightConfig>::default()
            .run_if(input_toggle_active(false, KeyCode::F2)),
        PhysicsDebugPlugin,
    ))
    .add_systems(Startup, |mut store: ResMut<GizmoConfigStore>| {
        store.config_mut::<PhysicsGizmos>().0.enabled = false;
    })
    .add_systems(Update, (toggle_physics_gizmos, log_gamepads, screenshot_and_exit))
    .add_systems(OnEnter(GameState::Lobby), quickstart)
    .add_systems(
        Update,
        draw_light_test.run_if(input_toggle_active(false, KeyCode::F5)),
    );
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

fn quickstart(
    mut roster: ResMut<Roster>,
    mut settings: ResMut<MatchSettings>,
    mut next_state: ResMut<NextState<GameState>>,
    mut done: Local<bool>,
) {
    let Ok(value) = std::env::var("KYPER_QUICKSTART") else {
        return;
    };
    if std::mem::replace(&mut *done, true) {
        return;
    }
    if let Ok(secs) = value.parse::<u64>()
        && secs > 1
    {
        settings.duration = std::time::Duration::from_secs(secs);
    }
    roster.join(InputDevice::KeyboardMouse);
    settings.ai_count = roster.ai_count();
    next_state.set(GameState::Match);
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

/// Spacing (m) of the points the light test samples.
const LIGHT_TEST_SPACING: f32 = 0.5;
/// Half-size (m) of the square around the camera the light test covers.
const LIGHT_TEST_REACH: f32 = 24.0;

/// Marks points in the plane that the sim considers dark (neither star nor ship light
/// reaches them), using the sim's own tests. Rendered shadows should line up with them,
/// except that the renderer leaves out lights of ships the local player can't see.
fn draw_light_test(
    mut gizmos: Gizmos,
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    spatial: SpatialQuery,
    asteroids: Query<&AsteroidShape>,
    camera: Single<&Transform, With<FollowCamera>>,
    ships: Query<(&Transform, &Turret, &ShipInput), (With<Ship>, Without<ShipInactive>)>,
) {
    let star = Dir2::new(config.star_direction(*tick)).unwrap_or(Dir2::X);
    let lights: Vec<ShipLight> = ships
        .iter()
        .filter(|(.., input)| input.lights)
        .map(|(transform, turret, _)| ShipLight {
            position: transform.translation.truncate(),
            direction: turret.direction(),
        })
        .collect();
    let center = (camera.translation.truncate() / LIGHT_TEST_SPACING).round() * LIGHT_TEST_SPACING;
    let steps = (LIGHT_TEST_REACH / LIGHT_TEST_SPACING) as i32;
    for y in -steps..=steps {
        for x in -steps..=steps {
            let point = center + Vec2::new(x as f32, y as f32) * LIGHT_TEST_SPACING;
            // Rock tops aren't in the plane; the sim never tests points there.
            let intersections = spatial.point_intersections(point, &SpatialQueryFilter::default());
            if intersections.iter().any(|entity| asteroids.contains(*entity)) {
                continue;
            }
            let lit = !in_star_shadow(&spatial, &asteroids, &config, star, point, Entity::PLACEHOLDER)
                || lights.iter().any(|light| {
                    light.covers(&config, point)
                        && !blocked_by_asteroid(&spatial, &asteroids, light.position, point, Entity::PLACEHOLDER)
                });
            if !lit {
                let mark = point.extend(0.45);
                gizmos.line(mark - Vec3::X * 0.08, mark + Vec3::X * 0.08, Color::srgb(1.0, 0.2, 0.2));
            }
        }
    }
}
