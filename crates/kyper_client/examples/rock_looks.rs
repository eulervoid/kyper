//! Rock looks bench: the game's rock meshes (`kyper_sim::rock_mesh`, drawn by the client's
//! `asteroid_mesh`) lit by Bevy's 3D pipeline as PLAN §7.4 plans it: a sun at the star's
//! low elevation with a soft shadow map, SSAO and TAA. For tuning rock shapes and surface
//! detail against the low star until the game lights rocks this way. Not part of the game.
//!
//! `cargo build --workspace --release --examples`, then run
//! `target/release/examples/rock_looks`. Settings by environment:
//! - `ROCK_SCREENSHOT=<file.png>`: render offscreen (no window), save after `ROCK_SECS`
//!   (default 3) and exit. Logs the mean frame time over the last half of the run.
//! - `ROCK_SCENE=families`: every family of procedural rocks side by side, one to a column:
//!   three whole ones, a worn one and one broken in two (look from `ROCK_HEIGHT=130`).
//!   Otherwise a field of rocks of every size.
//! - `ROCK_SIZE=<w>x<h>`: the window or offscreen size (default 1280x720, the game's).
//! - `ROCK_HEIGHT=<m>`: camera height (default 70, the game's single view).
//! - `ROCK_CAMERA=<x>,<y>`: where the camera looks (default 0,0).
//! - `ROCK_STAR=<azimuth deg>,<elevation deg>` (default the game's star).
//! - `ROCK_FILL=<lux>`: a faint, unshadowed sky light from straight above (default 0).
//! - `ROCK_AMBIENT=<brightness>` (default 12).
//! - `ROCK_HEADLIGHT=1`: a ship's headlight aimed at the big rock in the middle.

use std::time::Duration;

use bevy::{
    anti_alias::taa::TemporalAntiAliasing,
    camera::{Exposure, ImageRenderTarget, RenderTarget, ShadowLodOrigin},
    core_pipeline::tonemapping::Tonemapping,
    light::{CascadeShadowConfigBuilder, DirectionalLightShadowMap, ShadowFilteringMethod},
    pbr::ScreenSpaceAmbientOcclusion,
    post_process::bloom::Bloom,
    prelude::*,
    render::{
        render_resource::TextureFormat,
        view::screenshot::{Screenshot, ScreenshotCaptured, save_to_disk},
    },
    window::{PrimaryWindow, WindowResolution},
};
use kyper_sim::prelude::*;

#[path = "../src/asteroid_mesh.rs"]
mod asteroid_mesh;

fn main() {
    let screenshot = std::env::var("ROCK_SCREENSHOT").ok();
    let (width, height) = std::env::var("ROCK_SIZE")
        .ok()
        .and_then(|size| {
            let (w, h) = size.split_once('x')?;
            Some((w.parse().ok()?, h.parse().ok()?))
        })
        .unwrap_or((1280u32, 720u32));
    let default_plugins = DefaultPlugins.set(WindowPlugin {
        primary_window: Some(Window {
            title: "kyper rock looks".into(),
            resolution: WindowResolution::new(width, height).with_scale_factor_override(1.0),
            ..default()
        }),
        ..default()
    });
    let mut app = App::new();
    if screenshot.is_some() {
        app.add_plugins(default_plugins.disable::<bevy::winit::WinitPlugin>())
            .add_plugins(bevy::app::ScheduleRunnerPlugin::run_loop(Duration::ZERO));
    } else {
        app.add_plugins(default_plugins);
    }
    app.insert_resource(DirectionalLightShadowMap { size: 4096 })
        .insert_resource(GlobalAmbientLight {
            color: Color::srgb(0.55, 0.6, 0.8),
            brightness: env_number("ROCK_AMBIENT").unwrap_or(12.0),
            ..default()
        })
        .insert_resource(ClearColor(Color::srgb(0.004, 0.005, 0.01)))
        .add_systems(Startup, (spawn_scene, spawn_lights, spawn_camera))
        .add_systems(Update, measure_and_capture);
    if let Some(path) = screenshot {
        app.insert_resource(Capture {
            path,
            secs: env_number("ROCK_SECS").unwrap_or(3.0),
            target: None,
        })
        .add_systems(PostStartup, render_offscreen);
    }
    app.run();
}

fn env_number(name: &str) -> Option<f32> {
    std::env::var(name).ok()?.parse().ok()
}

fn env_pair(name: &str) -> Option<Vec2> {
    let value = std::env::var(name).ok()?;
    let (a, b) = value.split_once(',')?;
    Some(Vec2::new(a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn spawn_camera(mut commands: Commands) {
    let target = env_pair("ROCK_CAMERA").unwrap_or(Vec2::ZERO);
    commands.spawn((
        Camera3d::default(),
        Projection::Perspective(PerspectiveProjection {
            fov: 45f32.to_radians(),
            far: 400.0,
            ..default()
        }),
        Transform::from_translation(target.extend(env_number("ROCK_HEIGHT").unwrap_or(70.0))),
        Msaa::Off,
        Tonemapping::AgX,
        Bloom::NATURAL,
        Exposure { ev100: 9.0 },
        ShadowLodOrigin,
        TemporalAntiAliasing::default(),
        ShadowFilteringMethod::Temporal,
        ScreenSpaceAmbientOcclusion::default(),
    ));
}

fn spawn_lights(mut commands: Commands) {
    let config = LightConfig::default();
    let (azimuth, elevation) = env_pair("ROCK_STAR")
        .map(|star| (star.x.to_radians(), star.y.to_radians()))
        .unwrap_or((
            config.star_direction(SimTick(0)).to_angle(),
            config.star_elevation,
        ));
    let towards_star = (Vec2::from_angle(azimuth) * elevation.cos()).extend(elevation.sin());
    commands.spawn((
        DirectionalLight {
            color: Color::srgb(1.0, 0.94, 0.86),
            illuminance: 12_000.0,
            shadow_maps_enabled: true,
            soft_shadow_size: Some(0.6),
            ..default()
        },
        Transform::default().looking_to(-towards_star, Vec3::Z),
        CascadeShadowConfigBuilder {
            num_cascades: 1,
            minimum_distance: 40.0,
            maximum_distance: 110.0,
            ..default()
        }
        .build(),
    ));
    if let Some(fill) = env_number("ROCK_FILL") {
        commands.spawn((
            DirectionalLight {
                color: Color::srgb(0.6, 0.7, 1.0),
                illuminance: fill,
                shadow_maps_enabled: false,
                ..default()
            },
            Transform::default().looking_to(-Vec3::Z, Vec3::Y),
        ));
    }
    if std::env::var_os("ROCK_HEADLIGHT").is_some() {
        commands.spawn((
            SpotLight {
                color: Color::srgb(0.85, 0.9, 1.0),
                intensity: 6_000_000.0,
                range: 45.0,
                radius: 0.3,
                inner_angle: 0.25,
                outer_angle: 0.45,
                shadow_maps_enabled: true,
                soft_shadows_enabled: true,
                ..default()
            },
            Transform::from_xyz(-4.0, -22.0, 0.5).looking_at(Vec3::new(0.0, 0.0, 0.5), Vec3::Z),
        ));
    }
}

fn spawn_scene(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let models = AsteroidModels::load_dir(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/asteroids"),
    );
    let material = materials.add(StandardMaterial {
        base_color: asteroid_mesh::SURFACE_COLOR,
        perceptual_roughness: 0.92,
        ..default()
    });
    let rocks = match std::env::var("ROCK_SCENE").as_deref() {
        Ok("families") => families(&models),
        Ok(_) | Err(_) => field(&models),
    };
    for (position, shape) in rocks {
        let Some(rock) = RockMesh::new(&shape, &models, None) else {
            warn!("no mesh for {:?}", shape.source);
            continue;
        };
        commands.spawn((
            Mesh3d(meshes.add(asteroid_mesh::render_mesh(&rock, &shape.source))),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(position.extend(0.0)),
        ));
    }
}

/// A field of rocks like the game's: procedural ones of every size, a worn one, a split
/// one and the bundled custom model.
fn field(models: &AsteroidModels) -> Vec<(Vec2, AsteroidShape)> {
    use RockFamily::*;
    let rock = |x, y, family, seed, radius| {
        (
            Vec2::new(x, y),
            AsteroidShape::procedural(family, seed, radius),
        )
    };
    let mut rocks = vec![
        rock(0.0, 0.0, Bitten, 11, 11.0),
        rock(-30.0, 10.0, Boulder, 12, 8.0),
        rock(28.0, 12.0, Twin, 13, 6.0),
        rock(-14.0, -19.0, Splinter, 14, 4.0),
        rock(16.0, -18.0, Block, 15, 2.5),
        rock(-44.0, -14.0, Slab, 16, 1.5),
        rock(4.0, -24.0, Boulder, 17, 1.0),
    ];
    let (position, slab) = rock(44.0, -10.0, Slab, 18, 9.0);
    rocks.push((position, worn(slab, models)));
    if let Some(id) = models.ids().next() {
        let model = models.get(id).expect("listed model");
        rocks.push((Vec2::new(-12.0, 22.0), AsteroidShape::model(id, model, 9.0)));
        let half = AsteroidShape::model(id, model, 7.0)
            .cut(models, Vec2::ZERO, Vec2::new(0.6, 0.8))
            .swap_remove(0)
            .shape;
        rocks.push((Vec2::new(18.0, 24.0), half));
    }
    rocks
}

/// Every family in a column of its own.
fn families(models: &AsteroidModels) -> Vec<(Vec2, AsteroidShape)> {
    const RADIUS: f32 = 6.5;
    let mut rocks = Vec::new();
    for (column, family) in RockFamily::ALL.into_iter().enumerate() {
        let at = |row: f32| Vec2::new((column as f32 - 2.5) * 27.0, (2.0 - row) * 20.0);
        let whole = |seed| AsteroidShape::procedural(family, seed, RADIUS);
        rocks.extend((0..3).map(|seed| (at(seed as f32), whole(seed))));
        rocks.push((at(3.0), worn(whole(3), models)));
        let line = Vec2::from_angle(1.2);
        for side in [line, -line] {
            for piece in whole(4).cut(models, Vec2::ZERO, side) {
                rocks.push((at(4.0) + piece.centroid + side * 1.2, piece.shape));
            }
        }
    }
    rocks
}

/// Chipped all around, the way gun hits wear a rock down.
fn worn(mut shape: AsteroidShape, models: &AsteroidModels) -> AsteroidShape {
    for hit in 0..12 {
        let direction = Vec2::from_angle(hit as f32 * 2.4);
        let reach = shape
            .vertices
            .iter()
            .map(|vertex| vertex.dot(direction))
            .fold(f32::MIN, f32::max);
        let depth = if hit % 4 == 0 { 2.0 } else { 0.6 };
        if let Some(chipped) = shape.chip(models, direction * (reach - depth), -direction) {
            shape = chipped.rest;
        }
    }
    shape
}

#[derive(Resource)]
struct Capture {
    path: String,
    secs: f32,
    target: Option<RenderTarget>,
}

fn render_offscreen(
    mut commands: Commands,
    window: Single<&Window, With<PrimaryWindow>>,
    camera: Single<Entity, With<Camera3d>>,
    mut images: ResMut<Assets<Image>>,
    mut capture: ResMut<Capture>,
) {
    let size = window.physical_size();
    let image = Image::new_target_texture(size.x, size.y, TextureFormat::Rgba8UnormSrgb, None);
    let target = RenderTarget::Image(ImageRenderTarget {
        handle: images.add(image),
        scale_factor: 1.0,
    });
    commands.entity(*camera).insert(target.clone());
    capture.target = Some(target);
}

/// Logs the mean frame time over the second half of the run, then saves the screenshot.
fn measure_and_capture(
    mut commands: Commands,
    capture: Option<Res<Capture>>,
    time: Res<Time<Real>>,
    mut frames: Local<(u32, f32)>,
    mut taken: Local<bool>,
    mut exit: MessageWriter<AppExit>,
) {
    let Some(capture) = capture else {
        return;
    };
    let elapsed = time.elapsed_secs();
    if elapsed > capture.secs / 2.0 {
        frames.0 += 1;
        frames.1 += time.delta_secs();
    }
    if !*taken && elapsed > capture.secs {
        *taken = true;
        let (count, total) = *frames;
        info!(
            "frame time: {:.2} ms mean over {count} frames",
            1000.0 * total / count.max(1) as f32
        );
        let Some(target) = capture.target.clone() else {
            return;
        };
        commands
            .spawn(Screenshot(target))
            .observe(save_to_disk(capture.path.clone()))
            .observe(
                |_: On<ScreenshotCaptured>, mut exit: MessageWriter<AppExit>| {
                    exit.write(AppExit::Success);
                },
            );
    }
    if elapsed > capture.secs + 20.0 {
        exit.write(AppExit::Success);
    }
}
