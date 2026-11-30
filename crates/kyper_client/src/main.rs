use bevy::{camera::visibility::RenderLayers, prelude::*};
use kyper_sim::prelude::*;
use lightyear::prelude::server::ClientOf;
use lightyear::prelude::{Connected, RemoteId};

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
mod net;
mod render;
mod results;
mod roster;
mod salvage;
mod shield;
mod shot;
mod smoke;
mod thruster;
mod ui;

use roster::{InputDevice, Roster};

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
        // The sim, on lightyear's timeline.
        .add_plugins(net::plugin)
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

/// Where players start: local players first, in roster order, then those who joined from
/// other machines (inside the asteroid field's clearance).
const PLAYER_SPAWNS: [Vec2; roster::MAX_SHIPS] = [
    Vec2::new(-4.0, 0.0),
    Vec2::new(4.0, 0.0),
    Vec2::new(0.0, 4.0),
    Vec2::new(0.0, -4.0),
    Vec2::new(-8.0, 0.0),
    Vec2::new(8.0, 0.0),
    Vec2::new(0.0, 8.0),
    Vec2::new(0.0, -8.0),
];

/// Starts the match on a host: spawns each local player's ship, controller and view, and a
/// ship for each player who joined. A joining game enters the host's match once its ship
/// arrived (`net`); the first local player takes it.
pub(crate) fn start_match(
    mut commands: Commands,
    config: Res<ShipConfig>,
    roster: Res<Roster>,
    session: Res<net::Session>,
    mut local_ships: ResMut<LocalShips>,
    session_camera: Single<Entity, With<camera::FollowCamera>>,
    joined_players: Query<(Entity, &RemoteId), (With<ClientOf>, With<Connected>)>,
    own_ships: Query<Entity, (With<Ship>, With<LocalShip>)>,
    mut next_match: ResMut<NextState<MatchState>>,
) {
    local_ships.0.clear();
    if let net::Session::Join { .. } = *session {
        let device = roster
            .local_devices()
            .next()
            .unwrap_or(InputDevice::KeyboardMouse);
        if let Some(ship) = own_ships.iter().next() {
            add_local_player(&mut commands, 0, device, ship, *session_camera);
            local_ships.0.push(ship);
        }
        return;
    }
    next_match.set(MatchState::Running);
    let mut spawns = PLAYER_SPAWNS.into_iter();
    for (index, (device, spawn)) in roster.local_devices().zip(&mut spawns).enumerate() {
        let ship = spawn_ship(&mut commands, &config, spawn);
        commands
            .entity(ship)
            .insert((LocalShip, Name::new(format!("P{}", index + 1))));
        add_local_player(&mut commands, index, device, ship, *session_camera);
        local_ships.0.push(ship);
    }
    for (number, ((client, remote), spawn)) in joined_players.iter().zip(spawns).enumerate() {
        let ship = spawn_ship(&mut commands, &config, spawn);
        let name = Name::new(format!("P{}", roster.local_count() + number + 1));
        commands
            .entity(ship)
            .insert((name, kyper_net::server::player_ship(client, remote.0)));
    }
}

/// Gives a local player a controller for `ship` and a view of it. The session camera takes
/// the first view; further views get their own camera for the match.
fn add_local_player(
    commands: &mut Commands,
    index: usize,
    device: InputDevice,
    ship: Entity,
    session_camera: Entity,
) {
    let camera = match index {
        0 => session_camera,
        _ => commands
            .spawn((
                camera::follow_camera(PLAYER_SPAWNS[index], index as isize),
                DespawnOnExit(GameState::Match),
            ))
            .id(),
    };
    let view = camera::PlayerView { index, ship };
    commands.entity(camera).insert((view, view.render_layers()));
    let controller = input::spawn_local_controller(commands, device, ship, camera);
    commands
        .entity(controller)
        .insert(DespawnOnExit(GameState::Match));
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
