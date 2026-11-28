use bevy::prelude::*;
use kyper_sim::prelude::*;

mod asteroid_mesh;
mod camera;
mod debug;
mod explosion;
mod gamepad_mappings;
mod hud;
mod input;
mod lighting;
mod render;
mod thruster;

fn main() {
    gamepad_mappings::install();

    App::new()
        .add_plugins(DefaultPlugins.set(WindowPlugin {
            primary_window: Some(Window {
                title: "Kyper".into(),
                ..default()
            }),
            ..default()
        }))
        // Custom asteroid meshes: every .glb/.gltf in assets/asteroids.
        .insert_resource(AsteroidModels::load_dir(
            &bevy::asset::io::file::FileAssetReader::get_base_path().join("assets/asteroids"),
        ))
        .add_plugins(SimPlugin::default())
        .insert_resource(AiConfig {
            count: 3,
            ..default()
        })
        .add_plugins((gamepad_mappings::plugin, input::plugin, camera::plugin, lighting::plugin, render::plugin, thruster::plugin, explosion::plugin, debug::plugin, hud::plugin))
        .add_systems(Startup, spawn_local_player)
        .run();
}

/// Marks ships controlled from this machine.
#[derive(Component)]
pub struct LocalShip;

fn spawn_local_player(mut commands: Commands, config: Res<ShipConfig>) {
    let ship = spawn_ship(&mut commands, &config, Vec2::ZERO);
    commands.entity(ship).insert(LocalShip);
    let camera = camera::spawn_follow_camera(&mut commands, ship);
    input::spawn_local_controller(&mut commands, ship, camera);
}
