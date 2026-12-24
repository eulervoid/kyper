use bevy::{camera::visibility::RenderLayers, prelude::*};
use kyper_sim::prelude::*;

mod asteroid_mesh;
mod audio;
mod base_station;
mod bindings;
mod blast_dust;
mod breakup;
mod button_labels;
mod camera;
mod canister;
mod cargo_scan;
mod child_server;
mod confirmed;
mod controls_screen;
mod crystals;
mod debug;
mod depot;
mod device_takeover;
mod discovery;
mod docking;
mod dualsense;
mod dust_motes;
mod emp;
mod explosion;
mod fog;
mod gamepad_mappings;
mod glimpse;
mod gpu_watchdog;
mod graphics;
mod guards;
mod gun;
mod headline;
mod hit;
mod hud;
mod icons;
mod identity;
mod input;
mod inventory_overlay;
mod item_effects;
mod item_menu;
mod key_hints;
mod laser;
mod lighting;
mod livery;
mod machine;
mod match_menu;
mod megastructure;
mod mining;
mod models;
mod net;
mod part_damage;
mod preferences;
mod prompt;
mod prospecting;
mod ram;
mod render;
mod results;
mod rock_dust;
mod roster;
mod salvage;
mod screen_marks;
mod scroll_list;
mod sentry;
mod shield;
mod ship_breakdown;
mod ship_model;
mod shot;
mod smoke;
mod starfield;
mod synthesizer;
mod thruster;
mod tracking;
mod ui;
mod units;
mod warm_up;
mod warp;

use bindings::{DeviceBindings, ShipBindings};
use roster::{InputDevice, Roster, RosterSlot};

/// The smallest window (logical px): the base station's panel, with the station beside it.
const MIN_WINDOW_SIZE: Vec2 = Vec2::new(1280.0, 720.0);

fn main() -> AppExit {
    gamepad_mappings::install();
    let asset_root = asset_root();

    let mut resolution = bevy::window::WindowResolution::default();
    if let Some(size) = debug::screenshot_size() {
        resolution = size.into();
    }
    if let Some(scale) = debug::screenshot_scale() {
        let logical = resolution.size();
        resolution.set_physical_resolution((logical.x * scale) as u32, (logical.y * scale) as u32);
        resolution.set_scale_factor_override(Some(scale));
    }
    let default_plugins = DefaultPlugins
        .set(WindowPlugin {
            primary_window: Some(Window {
                title: "Kyper".into(),
                resolution,
                resize_constraints: bevy::window::WindowResizeConstraints {
                    min_width: MIN_WINDOW_SIZE.x,
                    min_height: MIN_WINDOW_SIZE.y,
                    ..default()
                },
                ..default()
            }),
            ..default()
        })
        .set(AssetPlugin {
            file_path: asset_root.to_string_lossy().into_owned(),
            ..default()
        });
    let mut app = App::new();
    if debug::screenshot_requested() {
        // No OS window: the cameras render offscreen (`debug`), and the primary `Window`
        // entity only gives them its size. Nothing pops up or takes the focus.
        app.add_plugins(default_plugins.disable::<bevy::winit::WinitPlugin>())
            .add_plugins(bevy::app::ScheduleRunnerPlugin::run_loop(
                debug::screenshot_frame_interval(),
            ));
    } else {
        app.add_plugins(default_plugins);
    }
    app
        // Custom asteroid meshes: every .glb/.gltf in assets/asteroids.
        .insert_resource(AsteroidModels::load_dir(&asset_root.join("asteroids")))
        // The sim, on lightyear's timeline.
        .add_plugins((net::plugin, child_server::plugin))
        .add_plugins((dualsense::plugin, icons::plugin, prompt::plugin))
        .init_state::<GameState>()
        .init_resource::<LocalShips>()
        .init_resource::<LocalPilots>()
        .add_plugins((
            gamepad_mappings::plugin,
            (bindings::plugin, device_takeover::plugin, input::plugin),
            (
                camera::plugin,
                graphics::plugin,
                gpu_watchdog::plugin,
                headline::plugin,
            ),
            lighting::plugin,
            (
                render::plugin,
                screen_marks::plugin,
                starfield::plugin,
                dust_motes::plugin,
            ),
            thruster::plugin,
            (
                emp::plugin,
                explosion::plugin,
                breakup::plugin,
                part_damage::plugin,
                ship_breakdown::plugin,
                rock_dust::plugin,
            ),
            fog::plugin,
            crystals::plugin,
            (shield::plugin, item_effects::plugin, warp::plugin),
            debug::plugin,
            hud::plugin,
            (item_menu::plugin, inventory_overlay::plugin),
            glimpse::plugin,
            (
                tracking::plugin,
                prospecting::plugin,
                cargo_scan::plugin,
                guards::plugin,
            ),
        ))
        .add_plugins((
            ui::plugin,
            (
                base_station::plugin,
                preferences::plugin,
                controls_screen::plugin,
            ),
            match_menu::plugin,
            (results::plugin, scroll_list::plugin),
            models::plugin,
            ship_model::plugin,
            (salvage::plugin, discovery::plugin),
            audio::plugin,
            hit::plugin,
            ram::plugin,
            gun::plugin,
            laser::plugin,
            (
                canister::plugin,
                machine::plugin,
                (
                    mining::plugin,
                    depot::plugin,
                    synthesizer::plugin,
                    sentry::plugin,
                ),
                docking::plugin,
            ),
            (shot::plugin, megastructure::plugin),
            warm_up::plugin,
        ))
        .add_systems(OnEnter(GameState::Match), start_match)
        .add_systems(OnExit(GameState::Match), end_views)
        .add_systems(
            OnExit(MatchState::Running),
            leave_match.run_if(in_state(GameState::Match)),
        )
        .run()
}

/// The client's asset folder: `assets` next to the executable (or in `BEVY_ASSET_ROOT`),
/// and in builds started from the workspace's `target/debug` or `target/release`, which
/// have none, the crate's own. Release builds need them as much as debug builds: without
/// the asteroid models, the same seed lays out a different world.
pub(crate) fn asset_root() -> std::path::PathBuf {
    let shipped = bevy::asset::io::file::FileAssetReader::get_base_path().join("assets");
    if !shipped.is_dir() {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets")
    } else {
        shipped
    }
}

/// The client's screens. The match itself runs in the sim's [`MatchState`]: entering
/// `Match` starts it, and its end leads to `Results`.
#[derive(States, Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum GameState {
    /// Once, at the start: the shaders compile (`warm_up`).
    #[default]
    WarmUp,
    /// Before and after every match: the local players fit their ships and set the match up.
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

/// Starts a local match: spawns a ship with a controller and a view for each local player
/// in the roster. A game that joined a server enters its match once its ship arrived
/// (`net`); the first local player takes it.
pub(crate) fn start_match(
    mut commands: Commands,
    config: Res<ShipConfig>,
    roster: Res<Roster>,
    bindings: DeviceBindings,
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
        let device = roster.first_device();
        if let Some((ship, name)) = own_ships.iter().next() {
            add_local_player(
                &mut commands,
                0,
                (device, bindings.of_device(device)),
                ship,
                Vec2::ZERO,
                *session_camera,
            );
            local_ships.0.push(ship);
            local_pilots.0.push(name.to_string());
        }
        return;
    }
    settings.ai_count = roster.ai_count();
    next_match.set(MatchState::Running);
    for (index, (slot, spawn)) in roster.slots().zip(PLAYER_SPAWNS).enumerate() {
        let name = player_name(index);
        match slot {
            RosterSlot::Local { device } => {
                let ship = spawn_ship(&mut commands, &config, spawn);
                // Built from its loadout's fitting (`MatchSettings::loadouts`).
                commands
                    .entity(ship)
                    .insert((LocalShip, Name::new(name.clone())));
                add_local_player(
                    &mut commands,
                    local_ships.0.len(),
                    (device, bindings.of_device(device)),
                    ship,
                    spawn,
                    *session_camera,
                );
                local_ships.0.push(ship);
                local_pilots.0.push(name);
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
    (device, bindings): (InputDevice, ShipBindings),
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
    let controller = input::spawn_local_controller(commands, device, bindings, ship, camera);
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

/// The match ended: on to its results, or straight back to the base station if it was left early
/// (from the menu, here or on the server), which writes none.
fn leave_match(results: Option<Res<MatchResults>>, mut next_state: ResMut<NextState<GameState>>) {
    next_state.set(match results {
        Some(_) => GameState::Results,
        None => GameState::BaseStation,
    });
}
