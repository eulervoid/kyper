use bevy::{camera::visibility::RenderLayers, prelude::*};
use kyper_sim::prelude::*;

mod asteroid_mesh;
mod audio;
mod base_station;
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

use roster::{InputDevice, Roster, RosterSlot};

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
        .init_resource::<LocalPilots>()
        .insert_resource(LocalShipClass::from_env().unwrap_or_default())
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
            base_station::plugin,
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
            leave_match.run_if(in_state(GameState::Match)),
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
    /// Between the lobby and the match: the local players put their loadouts together.
    BaseStation,
    Match,
    Results,
}

/// Marks ships controlled from this machine.
#[derive(Component)]
pub struct LocalShip;

/// The local players' ships of the current or last match, in roster order.
#[derive(Resource, Default)]
pub struct LocalShips(pub Vec<Entity>);

/// The names of [`LocalShips`], which outlive the ships for the results.
#[derive(Resource, Default)]
pub struct LocalPilots(pub Vec<String>);

/// The class of the local players' ships (`docs/PLAN.md` §11.6). Set in the lobby, or with
/// `KYPER_SHIP=light|medium|heavy`.
#[derive(Resource, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LocalShipClass(pub ShipClass);

impl LocalShipClass {
    fn from_env() -> Option<Self> {
        let class = match std::env::var("KYPER_SHIP").ok()?.as_str() {
            "light" => ShipClass::Light,
            "medium" => ShipClass::Medium,
            "heavy" => ShipClass::Heavy,
            other => {
                warn!("KYPER_SHIP: no class named {other:?} (light, medium, heavy)");
                return None;
            }
        };
        Some(Self(class))
    }
}

/// Where players start, by roster slot (inside the asteroid field's clearance).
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

/// Starts the match on a host: spawns a ship for each player in the roster, with a
/// controller and a view for the local ones. A joining game enters the host's match once its
/// ship arrived (`net`); the first local player takes it.
pub(crate) fn start_match(
    mut commands: Commands,
    config: Res<ShipConfig>,
    roster: Res<Roster>,
    local_class: Res<LocalShipClass>,
    session: Res<net::Session>,
    mut local_ships: ResMut<LocalShips>,
    mut local_pilots: ResMut<LocalPilots>,
    session_camera: Single<Entity, With<camera::FollowCamera>>,
    own_ships: Query<(Entity, &Name), (With<Ship>, With<LocalShip>)>,
    mut settings: ResMut<MatchSettings>,
    mut next_match: ResMut<NextState<MatchState>>,
) {
    local_ships.0.clear();
    local_pilots.0.clear();
    if let net::Session::Join { .. } = *session {
        let device = roster
            .local_devices()
            .next()
            .unwrap_or(InputDevice::KeyboardMouse);
        if let Some((ship, name)) = own_ships.iter().next() {
            add_local_player(&mut commands, 0, device, ship, Vec2::ZERO, *session_camera);
            local_ships.0.push(ship);
            local_pilots.0.push(name.to_string());
        }
        return;
    }
    settings.ai_count = roster.ai_count();
    next_match.set(MatchState::Running);
    for (index, (slot, spawn)) in roster.slots().iter().zip(PLAYER_SPAWNS).enumerate() {
        let name = roster::player_name(index);
        match *slot {
            RosterSlot::Local { device } => {
                let ship = spawn_ship(&mut commands, &config, spawn);
                commands
                    .entity(ship)
                    .insert((LocalShip, local_class.0, Name::new(name.clone())));
                add_local_player(
                    &mut commands,
                    local_ships.0.len(),
                    device,
                    ship,
                    spawn,
                    *session_camera,
                );
                local_ships.0.push(ship);
                local_pilots.0.push(name);
            }
            RosterSlot::Remote { client, peer } => {
                let ship = spawn_ship(&mut commands, &config, spawn);
                commands.entity(ship).insert((
                    Name::new(name),
                    kyper_net::server::player_ship(client, peer),
                ));
            }
            // The sim spawns them (`MatchSettings::ai_count`).
            RosterSlot::Ai => {}
        }
    }
}

/// Gives a local player a controller for `ship` and a view of it. The session camera takes
/// the first view; further views get their own camera for the match.
fn add_local_player(
    commands: &mut Commands,
    index: usize,
    device: InputDevice,
    ship: Entity,
    spawn: Vec2,
    session_camera: Entity,
) {
    let camera = match index {
        0 => session_camera,
        _ => commands
            .spawn((
                camera::follow_camera(spawn, index as isize),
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

/// The match ended: on to its results, or straight back to the lobby if it was left early
/// (from the menu, here or on the host), which writes none.
fn leave_match(results: Option<Res<MatchResults>>, mut next_state: ResMut<NextState<GameState>>) {
    next_state.set(match results {
        Some(_) => GameState::Results,
        None => GameState::Lobby,
    });
}
