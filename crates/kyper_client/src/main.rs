use bevy::{camera::visibility::RenderLayers, prelude::*};
use kyper_sim::prelude::*;

mod asteroid_mesh;
mod audio;
mod blast_dust;
mod button_labels;
mod camera;
mod canister;
mod crystals;
mod debug;
mod dualsense;
mod explosion;
mod gamepad_mappings;
mod gun;
mod hit;
mod hud;
mod input;
mod lighting;
mod lobby;
mod match_menu;
mod models;
mod render;
mod results;
mod roster;
mod salvage;
mod shield;
mod shot;
mod smoke;
mod thruster;
mod ui;

use roster::Roster;

fn main() {
    gamepad_mappings::install();
    let asset_root = asset_root();

    App::new()
        .add_plugins(
            DefaultPlugins
                .set(WindowPlugin {
                    primary_window: Some(Window {
                        title: "Kyper".into(),
                        ..default()
                    }),
                    ..default()
                })
                .set(AssetPlugin {
                    file_path: asset_root.to_string_lossy().into_owned(),
                    ..default()
                }),
        )
        // Custom asteroid meshes: every .glb/.gltf in assets/asteroids.
        .insert_resource(AsteroidModels::load_dir(&asset_root.join("asteroids")))
        .add_plugins(SimPlugin::default())
        .add_plugins(dualsense::plugin)
        .init_state::<GameState>()
        .init_resource::<LocalShips>()
        .add_plugins((
            gamepad_mappings::plugin,
            input::plugin,
            camera::plugin,
            lighting::plugin,
            render::plugin,
            thruster::plugin,
            explosion::plugin,
            crystals::plugin,
            shield::plugin,
            debug::plugin,
            hud::plugin,
        ))
        .add_plugins((
            ui::plugin,
            lobby::plugin,
            match_menu::plugin,
            results::plugin,
            models::plugin,
            salvage::plugin,
            audio::plugin,
            hit::plugin,
            gun::plugin,
            canister::plugin,
            shot::plugin,
        ))
        .add_systems(OnEnter(GameState::Match), start_match)
        .add_systems(OnExit(GameState::Match), end_views)
        .add_systems(
            OnExit(MatchState::Running),
            // Leaving early from the menu writes no results and goes straight to the lobby.
            show_results
                .run_if(in_state(GameState::Match))
                .run_if(resource_exists::<MatchResults>),
        )
        .run();
}

/// The client's asset folder: `assets` next to the executable (or in `BEVY_ASSET_ROOT`),
/// and in dev builds started from `target/debug`, which has none, the crate's own.
pub(crate) fn asset_root() -> std::path::PathBuf {
    let shipped = bevy::asset::io::file::FileAssetReader::get_base_path().join("assets");
    if cfg!(debug_assertions) && !shipped.is_dir() {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets")
    } else {
        shipped
    }
}

/// The client's screens. The match itself runs in the sim's [`MatchState`]: entering
/// `Match` starts it, and its end leads to `Results`.
#[derive(States, Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameState {
    #[default]
    Lobby,
    Match,
    Results,
}

/// Marks ships controlled from this machine.
#[derive(Component)]
pub struct LocalShip;

/// The local players' ships of the current or last match, in roster order.
#[derive(Resource, Default)]
pub struct LocalShips(pub Vec<Entity>);

/// Where local players start, in roster order (inside the asteroid field's clearance).
const LOCAL_SPAWNS: [Vec2; roster::MAX_LOCAL_PLAYERS] = [Vec2::new(-4.0, 0.0), Vec2::new(4.0, 0.0)];

/// Spawns each local player's ship, controller and view. The session camera takes the
/// first view; further views get their own camera for the match.
pub(crate) fn start_match(
    mut commands: Commands,
    config: Res<ShipConfig>,
    roster: Res<Roster>,
    mut local_ships: ResMut<LocalShips>,
    session_camera: Single<Entity, With<camera::FollowCamera>>,
    mut next_match: ResMut<NextState<MatchState>>,
) {
    next_match.set(MatchState::Running);
    local_ships.0.clear();
    for (index, (device, spawn)) in roster.local_devices().zip(LOCAL_SPAWNS).enumerate() {
        let ship = spawn_ship(&mut commands, &config, spawn);
        commands
            .entity(ship)
            .insert((LocalShip, Name::new(format!("P{}", index + 1))));
        let camera = match index {
            0 => *session_camera,
            _ => commands
                .spawn((
                    camera::follow_camera(spawn, index as isize),
                    DespawnOnExit(GameState::Match),
                ))
                .id(),
        };
        let view = camera::PlayerView { index, ship };
        commands.entity(camera).insert((view, view.render_layers()));
        let controller = input::spawn_local_controller(&mut commands, device, ship, camera);
        commands
            .entity(controller)
            .insert(DespawnOnExit(GameState::Match));
        local_ships.0.push(ship);
    }
}

/// The session camera goes back to showing the menus, full screen (the others go with
/// the match).
fn end_views(mut commands: Commands, views: Query<Entity, With<camera::PlayerView>>) {
    for camera in &views {
        commands
            .entity(camera)
            .try_remove::<(camera::PlayerView, RenderLayers)>();
    }
}

fn show_results(mut next_state: ResMut<NextState<GameState>>) {
    next_state.set(GameState::Results);
}
