//! The base station itself (`docs/PLAN.md` §12.4), turning in the starlight beside the panel.
//!
//! It is drawn in the world like everything in a match, by the camera that shows the starfield
//! behind the menus: so the star lights and shadows it, and the graphics mode counts for it too.
//! The screen's layout keeps an area free for it ([`station_area`]); each frame it is put where
//! that area is seen, as large as fits.

use std::f32::consts::{FRAC_PI_2, TAU};

use bevy::{
    prelude::*,
    transform::TransformSystems,
    ui::{UiGlobalTransform, UiSystems},
    window::PrimaryWindow,
};

use crate::GameState;
use crate::camera::{FollowCamera, seen_from};
use crate::lighting::{LightPool, SolidScenery};
use crate::models::{Model, Models};

pub(super) fn plugin(app: &mut App) {
    app.add_systems(OnEnter(GameState::BaseStation), spawn_station)
        .add_systems(
            PostUpdate,
            place_station
                .after(UiSystems::Layout)
                .before(TransformSystems::Propagate)
                .run_if(in_state(GameState::BaseStation)),
        );
}

/// Where the model starts and ends along its axis (m), and how far it reaches from it, without
/// the arms (`tools/cad/kyper_cad/station.py`).
const BOTTOM: f32 = -19.3;
const TOP: f32 = 14.6;
const RADIUS: f32 = 6.5;

/// How far (m) below the camera the middle of its habitat, the model's origin, is: wholly above the plane, whose depths
/// are hazed, and within the star's shadow map.
const DISTANCE: f32 = 48.0;
/// The share of its area's height and width the station takes. Its arms may reach out of the
/// area while they turn past.
const HEIGHT_SHARE: f32 = 0.92;
const WIDTH_SHARE: f32 = 0.95;
/// How far (rad) its top leans towards the camera, to show the roofs, and to the side.
const LEAN_FORWARD: f32 = 0.4;
const LEAN_ASIDE: f32 = 0.14;
/// How long (s) it takes to turn once: a whole number of times before the wrapped time starts over
/// (`Time::wrap_period`, an hour).
const TURN_SECS: f32 = 150.0;
/// How far (rad) it has turned as the game starts: with its dock in view.
const FIRST_TURN: f32 = 5.4;

/// The floodlights over the berth, in the model's frame (m).
const FLOODLIGHTS: [Vec3; 2] = [Vec3::new(8.2, 0.0, 4.2), Vec3::new(8.2, 0.0, -4.2)];
const FLOODLIGHT: LightPool = LightPool {
    radius: 5.0,
    brightness: 4.0,
    color: LinearRgba::rgb(1.35, 1.15, 0.8),
};

#[derive(Component)]
struct Station;

/// How far (rad) the station has turned, if `KYPER_STATION_TURN=<degrees>` holds it still for
/// screenshots.
struct HeldTurn(Option<f32>);

impl FromWorld for HeldTurn {
    fn from_world(_: &mut World) -> Self {
        let degrees = std::env::var("KYPER_STATION_TURN").ok();
        let turn = degrees.and_then(|degrees| degrees.parse::<f32>().ok());
        Self(turn.map(f32::to_radians))
    }
}

/// The part of the screen the station shows in.
#[derive(Component)]
pub(super) struct StationArea;

/// Takes the room beside the panel, but no more than the station fills in height, so that on a
/// wide screen the two stay together.
pub(super) fn station_area() -> impl Bundle {
    (StationArea, station_room())
}

/// The room itself, for a screen that lies over the base station's.
pub(crate) fn station_room() -> Node {
    Node {
        height: percent(100),
        flex_grow: 1.0,
        flex_basis: px(0),
        max_width: vh(80),
        ..default()
    }
}

fn spawn_station(models: Res<Models>, mut commands: Commands) {
    let mut station = commands.spawn((
        Name::new("Base station exterior"),
        Station,
        SolidScenery,
        Transform::default(),
        DespawnOnExit(GameState::BaseStation),
    ));
    models.insert_visuals(Model::StationOutpost, &mut station, None);
    for position in FLOODLIGHTS {
        station.with_child((FLOODLIGHT, Transform::from_translation(position)));
    }
}

/// Turns the station, and keeps it where its area is on the screen.
fn place_station(
    time: Res<Time>,
    held_turn: Local<HeldTurn>,
    window: Single<&Window, With<PrimaryWindow>>,
    area: Single<(&ComputedNode, &UiGlobalTransform), With<StationArea>>,
    camera: Single<(&Transform, &Projection), With<FollowCamera>>,
    mut station: Single<&mut Transform, (With<Station>, Without<FollowCamera>)>,
) {
    let (camera, projection) = *camera;
    let Projection::Perspective(projection) = projection else {
        return;
    };
    let (node, node_transform) = *area;
    let window_size = window.physical_size().as_vec2();
    if window_size.min_element() <= 0.0 {
        return; // minimised
    }
    let metres_per_pixel = 2.0 * seen_from(projection, DISTANCE).y / window_size.y;
    let area_size = node.size() * metres_per_pixel;
    let from_centre = (node_transform.translation - window_size / 2.0) * metres_per_pixel;

    // The screen's y points down.
    let from_camera = Vec3::new(from_centre.x, -from_centre.y, -DISTANCE);
    let turn = held_turn
        .0
        .unwrap_or_else(|| FIRST_TURN + TAU * time.elapsed_secs_wrapped() / TURN_SECS);
    let lean = Quat::from_rotation_z(-LEAN_ASIDE) * Quat::from_rotation_x(LEAN_FORWARD - FRAC_PI_2);
    // Turned to the camera, so it looks the same wherever on the screen it is.
    let facing = Quat::from_rotation_arc(Vec3::Z, -from_camera.normalize());
    let rotation = facing * lean * Quat::from_rotation_z(turn);
    let scale = (area_size.y * HEIGHT_SHARE / (TOP - BOTTOM))
        .min(area_size.x * WIDTH_SHARE / (2.0 * RADIUS));
    **station = Transform {
        translation: camera.translation + from_camera,
        rotation,
        scale: Vec3::splat(scale),
    };
}
