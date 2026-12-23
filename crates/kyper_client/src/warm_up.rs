//! Before the base station: compiles the shaders a match draws with, behind a notice.
//!
//! Metal keeps compiled shaders on disk, but the first start after an install or a change to a
//! shader has none, and compiling them all takes many seconds. Bevy 0.20 compiles on macOS
//! while the frame waits (bevyengine/bevy#26151), so a pipeline first needed in a match
//! freezes it: up to 1.5 s when something first explodes. And a pipeline only compiles once a
//! camera sees something drawn with it. So one of everything is drawn here, under the
//! notice: every particle effect, a shape for each way of drawing the materials that the
//! menus don't show, and a fog cloud.
//!
//! `KYPER_PIPELINE_REPORT=1` lists what still compiles in a match (`debug/pipeline_report.rs`).
//! A new kind of mesh or material that shows up there needs a shape in [`spawn_shapes`].

use std::sync::{
    Arc,
    atomic::{AtomicU32, Ordering},
};

use bevy::{
    camera::visibility::RenderLayers,
    light::NotShadowCaster,
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        render_resource::{CachedPipelineState, PipelineCache, TextureFormat},
    },
};
use bevy_hanabi::{EffectAsset, EffectMaterial, EffectProperties, ParticleEffect, SlotDimension};
use kyper_sim::prelude::{FogBlob, FogCloud, FogKind};

use crate::GameState;
use crate::base_station::{PREVIEW_ORIGIN, preview_camera};
use crate::camera::{FollowCamera, PlayerView};
use crate::lighting::{
    MediaGrid, ModelTexture, PreviewMaterial, SceneBuffers, SceneMaterial, SightFog, additive_glow,
    preview_material, scene_material,
};
use crate::ui::{self, TEXT_SIZE, UiFont, colors};

/// Frames that show only the notice, so that it is on screen before the match's pipelines
/// compile. Bevy's own compile in the second frame, before anything can reach the window, so
/// a first start still begins with an empty one.
const NOTICE_FRAMES: u32 = 3;
/// Everything is compiled once no pipeline was for this many frames: some only turn out to be
/// needed a few frames after what they draw appeared.
const QUIET_FRAMES: u32 = 10;

pub fn plugin(app: &mut App) {
    let quiet_frames = QuietFrames::default();
    app.insert_resource(quiet_frames.clone())
        .insert_resource(WarmUp::ShowingNotice { frames: 0 })
        .add_systems(OnEnter(GameState::WarmUp), spawn_notice)
        .add_systems(
            Update,
            (advance, draw_line_strip).run_if(in_state(GameState::WarmUp)),
        )
        // After `lighting::star` made everything new a `NotShadowCaster`.
        .add_systems(Last, cast_shadows.run_if(in_state(GameState::WarmUp)));
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        render_app
            .insert_resource(quiet_frames)
            .init_resource::<InWarmUp>()
            .add_systems(ExtractSchedule, extract_state)
            .add_systems(
                Render,
                count_quiet_frames
                    .in_set(RenderSystems::Cleanup)
                    .run_if(|in_warm_up: Res<InWarmUp>| in_warm_up.0),
            );
    }
}

#[derive(Resource)]
enum WarmUp {
    /// The world isn't drawn yet, so the notice shows at once.
    ShowingNotice {
        frames: u32,
    },
    Compiling,
}

/// How many frames in a row compiled no pipeline; shared with the render world.
#[derive(Resource, Clone, Default)]
struct QuietFrames(Arc<AtomicU32>);

/// Render world: whether the game is in [`GameState::WarmUp`].
#[derive(Resource, Default)]
struct InWarmUp(bool);

/// A shape that is there to be drawn once.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::WarmUp))]
struct WarmUpShape;

fn spawn_notice(
    font: Res<UiFont>,
    mut cameras: Query<&mut Camera, With<FollowCamera>>,
    mut commands: Commands,
) {
    for mut camera in &mut cameras {
        camera.is_active = false;
    }
    commands.spawn((
        Name::new("Warm-up notice"),
        DespawnOnExit(GameState::WarmUp),
        ui::screen(),
        BackgroundColor(Color::BLACK),
        GlobalZIndex(1),
        children![(
            Node {
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(ui::GAP),
                ..default()
            },
            children![
                font.text("PREPARING SHADERS", TEXT_SIZE * 2.0, colors::TEXT),
                font.text(
                    "THE FIRST START TAKES A WHILE.",
                    TEXT_SIZE,
                    colors::SECONDARY_TEXT
                ),
            ],
        )],
    ));
}

fn advance(
    mut warm_up: ResMut<WarmUp>,
    quiet_frames: Res<QuietFrames>,
    font: Res<UiFont>,
    asset_server: Res<AssetServer>,
    mut cameras: Query<&mut Camera, With<FollowCamera>>,
    mut next_state: ResMut<NextState<GameState>>,
    mut commands: Commands,
) {
    match &mut *warm_up {
        WarmUp::ShowingNotice { frames } => {
            if font.is_loading(&asset_server) {
                return;
            }
            *frames += 1;
            if *frames <= NOTICE_FRAMES {
                return;
            }
            for mut camera in &mut cameras {
                camera.is_active = true;
            }
            commands.run_system_cached(spawn_effects);
            commands.run_system_cached(spawn_shapes);
            quiet_frames.0.store(0, Ordering::Relaxed);
            *warm_up = WarmUp::Compiling;
        }
        WarmUp::Compiling => {
            if quiet_frames.0.load(Ordering::Relaxed) >= QUIET_FRAMES {
                next_state.set(GameState::BaseStation);
            }
        }
    }
}

/// One of every particle effect there is.
fn spawn_effects(
    mut effects: ResMut<Assets<EffectAsset>>,
    grid: Res<MediaGrid>,
    mut commands: Commands,
) {
    let ids: Vec<_> = effects.ids().collect();
    for id in ids {
        let (Some(handle), Some(effect)) = (effects.get_strong_handle(id), effects.get(id)) else {
            continue;
        };
        let images = effect
            .texture_layout()
            .layout
            .iter()
            .map(|slot| match slot.dimension {
                SlotDimension::D2Array => grid.light.clone(),
                // Bevy's default image, plain white.
                SlotDimension::D2 => Handle::default(),
                other => unimplemented!("no image for a particle effect's {other:?} slot"),
            })
            .collect();
        commands.spawn((
            WarmUpShape,
            ParticleEffect::new(handle),
            EffectProperties::default(),
            EffectMaterial { images },
            Transform::default(),
        ));
    }
}

/// One shape for each way [`SceneMaterial`] is drawn: Bevy compiles it anew for each set of
/// vertex attributes, blending and culling, and for the shadows of the star and the lamps. The
/// same for the base station's ship drawing. And a fog cloud, which gets its look like any
/// other.
fn spawn_shapes(
    scene_buffers: Res<SceneBuffers>,
    model_texture: Res<ModelTexture>,
    mut images: ResMut<Assets<Image>>,
    mut preview_materials: ResMut<Assets<PreviewMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut commands: Commands,
) {
    let vertices = Rectangle::new(1.0, 1.0).mesh().build();
    let vertex_count = vertices.count_vertices();
    let colored = |mesh: Mesh| {
        mesh.with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0_f32; 4]; vertex_count])
    };
    // Shapes made in code, some without UVs; CAD models and mines' glow; lasers; rocks.
    let bare = meshes.add(
        vertices
            .clone()
            .with_removed_attribute(Mesh::ATTRIBUTE_UV_0),
    );
    let plain = meshes.add(vertices.clone());
    let model = meshes.add(colored(vertices.clone()));
    let beam = meshes.add(colored(
        vertices
            .clone()
            .with_removed_attribute(Mesh::ATTRIBUTE_UV_0),
    ));
    let rock = meshes.add(colored(vertices.with_inserted_attribute(
        Mesh::ATTRIBUTE_UV_1,
        vec![[0.0_f32; 2]; vertex_count],
    )));

    let mut material = |base| materials.add(scene_material(&scene_buffers, base, SightFog::Fogged));
    let solid = material(StandardMaterial::default());
    let two_sided = material(StandardMaterial {
        cull_mode: None,
        ..default()
    });
    let glow = material(additive_glow(LinearRgba::WHITE));
    let two_sided_glow = material(StandardMaterial {
        cull_mode: None,
        ..additive_glow(LinearRgba::WHITE)
    });
    for (mesh, material) in [
        (&bare, &solid),
        (&plain, &solid),
        (&model, &solid),
        (&rock, &solid),
        (&bare, &two_sided),
        (&bare, &glow),
        (&plain, &glow),
        (&model, &glow),
        (&beam, &glow),
        (&plain, &two_sided_glow),
    ] {
        commands.spawn((
            WarmUpShape,
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            Transform::default(),
        ));
    }

    let preview_image = images.add(Image::new_target_texture(
        16,
        16,
        TextureFormat::Rgba8UnormSrgb,
        None,
    ));
    commands.spawn((WarmUpShape, preview_camera(preview_image)));
    let preview = preview_materials.add(preview_material(
        StandardMaterial::default(),
        &model_texture,
    ));
    for mesh in [&bare, &plain, &model] {
        commands.spawn((
            WarmUpShape,
            Mesh3d(mesh.clone()),
            MeshMaterial3d(preview.clone()),
            Transform::from_translation(PREVIEW_ORIGIN),
            RenderLayers::layer(PlayerView::PREVIEW_LAYER),
        ));
    }

    // A lamp whose shadow map they are drawn into.
    commands.spawn((
        WarmUpShape,
        SpotLight {
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::from_xyz(0.0, 0.0, 5.0).looking_at(Vec3::ZERO, Vec3::Y),
    ));
    let blob = FogBlob {
        center: Vec2::ZERO,
        radius: 5.0,
        density: 0.5,
    };
    commands.spawn((WarmUpShape, FogCloud::new(FogKind::Patch, vec![blob])));
}

/// The shapes cast shadows, though they are no solid bodies.
fn cast_shadows(
    shapes: Query<Entity, (With<WarmUpShape>, With<NotShadowCaster>)>,
    mut commands: Commands,
) {
    for shape in &shapes {
        commands.entity(shape).remove::<NotShadowCaster>();
    }
}

/// Gizmo lines that are joined up have a pipeline of their own.
fn draw_line_strip(mut gizmos: Gizmos) {
    gizmos.linestrip([Vec3::ZERO, Vec3::X, Vec3::Y], Color::WHITE);
}

fn extract_state(mut in_warm_up: ResMut<InWarmUp>, state: Extract<Res<State<GameState>>>) {
    in_warm_up.0 = *state.get() == GameState::WarmUp;
}

/// A pipeline that failed counts as done, so a broken shader doesn't hold up the game.
fn count_quiet_frames(
    cache: Res<PipelineCache>,
    quiet_frames: Res<QuietFrames>,
    mut ready_before: Local<usize>,
) {
    let mut ready = 0;
    let mut compiling = false;
    for pipeline in cache.pipelines() {
        match pipeline.state {
            CachedPipelineState::Ok(_) => ready += 1,
            CachedPipelineState::Creating(_) => compiling = true,
            CachedPipelineState::Queued | CachedPipelineState::Err(_) => {}
        }
    }
    if compiling || ready != *ready_before {
        quiet_frames.0.store(0, Ordering::Relaxed);
    } else {
        quiet_frames.0.fetch_add(1, Ordering::Relaxed);
    }
    *ready_before = ready;
}
