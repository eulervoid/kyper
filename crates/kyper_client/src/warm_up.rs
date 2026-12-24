//! Before the base station: compiles the shaders a match draws with, behind a loading screen.
//!
//! Metal keeps compiled shaders on disk, but the first start after an install or a change to a
//! shader has none, and compiling them all takes many seconds. Bevy 0.20 compiles on macOS
//! while the frame waits (bevyengine/bevy#26151), so a pipeline first needed in a match
//! freezes it: up to 1.5 s when something first explodes. And a pipeline only compiles once a
//! camera sees something drawn with it. So one of everything is drawn here, under the
//! loading screen: every particle effect, a shape for each way of drawing the materials that
//! the menus don't show, and a fog cloud.
//!
//! The loading screen comes first and keeps moving, as `shader_gate` lets only a few
//! pipelines compile per frame. The shapes share a shader, which the gate can't split, so
//! they show one after the other. With a cold cache a single pipeline already takes longer
//! than a frame, so `compile_ahead` compiles all of them beside the frames first.
//!
//! `KYPER_PIPELINE_REPORT=1` lists what still compiles in a match (`debug/pipeline_report.rs`).
//! A new kind of mesh or material that shows up there needs a shape in [`spawn_shapes`].

use bevy::{
    camera::visibility::RenderLayers, light::NotShadowCaster, prelude::*,
    render::render_resource::TextureFormat,
};
use bevy_hanabi::{EffectAsset, EffectMaterial, EffectProperties, ParticleEffect, SlotDimension};
use kyper_sim::prelude::{FogBlob, FogCloud, FogKind};

use crate::GameState;
use crate::base_station::{PREVIEW_ORIGIN, preview_camera};
use crate::camera::PlayerView;
use crate::headline::{ChosenHeadlineFont, HeadlineKind, HeadlineSize, headline};
use crate::lighting::{
    MediaGrid, ModelTexture, PreviewMaterial, SceneBuffers, SceneMaterial, ShieldMaterial,
    SightFog, WarpMaterial, additive_glow, preview_material, scene_material,
};
use crate::screen_marks::ScreenMarkGizmos;
use crate::ui::{self, TEXT_SIZE, UiFont, colors};
use cycloid::Cycloid;
use shader_gate::CompileProgress;
pub(crate) use shader_gate::{ShaderGate, release_shaders};

mod compile_ahead;
mod cycloid;
mod shader_gate;

/// Frames that show only the loading screen, so that it is in the window before the rest
/// compiles.
const LOADING_SCREEN_FRAMES: u32 = 3;
/// After this many frames the rest compiles even if the loading screen's own pipelines never
/// got ready, so the game starts whatever happens.
const LOADING_SCREEN_TIMEOUT_FRAMES: u32 = 120;
/// Everything is compiled once no pipeline was for this many frames: some only turn out to be
/// needed a few frames after what they draw appeared.
const QUIET_FRAMES: u32 = 10;
/// About how many pipelines each shape needs, for the progress before it shows.
const PIPELINES_PER_SHAPE: u32 = 2;
/// Width (px) of the progress bar.
const BAR_WIDTH: f32 = 440.0;

pub fn plugin(app: &mut App) {
    app.add_plugins(shader_gate::plugin)
        .insert_resource(WarmUp::ShowingLoadingScreen { frames: 0 })
        .add_systems(OnEnter(GameState::WarmUp), spawn_loading_screen)
        .add_systems(
            Update,
            (
                advance,
                show_progress,
                cycloid::draw_cycloid,
                draw_line_strip,
                draw_screen_mark,
            )
                .run_if(in_state(GameState::WarmUp)),
        )
        // After `lighting::star` made everything new a `NotShadowCaster`.
        .add_systems(Last, cast_shadows.run_if(in_state(GameState::WarmUp)));
}

#[derive(Resource, Clone, Copy)]
enum WarmUp {
    /// Only what the loading screen needs compiles, so that it shows at once.
    ShowingLoadingScreen {
        frames: u32,
    },
    Compiling,
}

/// A thing that is there to be drawn once.
#[derive(Component, Default)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::WarmUp))]
struct WarmUpShape;

/// A [`WarmUpShape`] still hidden: they show one after the other ([`advance`]).
#[derive(Component)]
#[require(WarmUpShape, Visibility::Hidden)]
struct NextShape;

/// The filled part of the progress bar.
#[derive(Component)]
struct ProgressFill;

#[derive(Component)]
struct ProgressText;

fn spawn_loading_screen(font: Res<UiFont>, mut commands: Commands) {
    commands.spawn((
        Name::new("Loading screen"),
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
                (
                    Cycloid::default(),
                    Node {
                        width: px(cycloid::SIZE),
                        height: px(cycloid::SIZE),
                        margin: UiRect::bottom(px(ui::GAP * 2.0)),
                        ..default()
                    },
                ),
                headline(
                    "PREPARING SHADERS",
                    HeadlineKind::Words,
                    HeadlineSize::Title,
                    colors::TEXT,
                ),
                font.text(
                    "THE FIRST START TAKES A WHILE.",
                    TEXT_SIZE,
                    colors::SECONDARY_TEXT
                ),
                ui::scale_bar(
                    Node {
                        width: px(BAR_WIDTH),
                        height: px(ui::GAP),
                        margin: UiRect::top(px(ui::GAP)),
                        ..default()
                    },
                    0.0,
                    colors::BAR,
                    ProgressFill,
                ),
                (ProgressText, font.text("0 %", TEXT_SIZE, colors::TEXT)),
            ],
        )],
    ));
}

fn advance(
    mut warm_up: ResMut<WarmUp>,
    progress: Res<CompileProgress>,
    font: Res<UiFont>,
    headline_font: ChosenHeadlineFont,
    asset_server: Res<AssetServer>,
    hidden_shapes: Query<Entity, With<NextShape>>,
    mut next_state: ResMut<NextState<GameState>>,
    mut commands: Commands,
) {
    match &mut *warm_up {
        WarmUp::ShowingLoadingScreen { frames } => {
            if font.is_loading(&asset_server) || headline_font.is_loading() {
                return;
            }
            *frames += 1;
            let shows = progress.ready() > 0 && progress.quiet_frames() >= LOADING_SCREEN_FRAMES;
            if !shows && *frames < LOADING_SCREEN_TIMEOUT_FRAMES {
                return;
            }
            commands.run_system_cached(spawn_effects);
            commands.run_system_cached(spawn_shapes);
            progress.restart_quiet_frames();
            *warm_up = WarmUp::Compiling;
        }
        WarmUp::Compiling => {
            let shown_at_once = if progress.is_cold() {
                // Compiled ahead, which has to know all of them.
                usize::MAX
            } else if progress.is_waiting() {
                // Once the gate is through, so that no shapes pile up behind their shader.
                0
            } else {
                1
            };
            for shape in hidden_shapes.iter().take(shown_at_once) {
                commands
                    .entity(shape)
                    .remove::<NextShape>()
                    .insert(Visibility::Inherited);
                progress.restart_quiet_frames();
            }
            if progress.is_waiting() || !hidden_shapes.is_empty() {
                return;
            }
            if progress.quiet_frames() >= QUIET_FRAMES {
                next_state.set(GameState::BaseStation);
            }
        }
    }
}

/// Never runs backwards, though more pipelines turn out to be needed on the way.
fn show_progress(
    warm_up: Res<WarmUp>,
    progress: Res<CompileProgress>,
    hidden_shapes: Query<(), With<NextShape>>,
    mut fill: Single<&mut Node, With<ProgressFill>>,
    mut text: Single<&mut Text, With<ProgressText>>,
    mut shown_percent: Local<u32>,
) {
    // Before that, most of what is needed isn't known.
    if let WarmUp::ShowingLoadingScreen { .. } = *warm_up {
        return;
    }
    let needed = progress.known() + hidden_shapes.count() as u32 * PIPELINES_PER_SHAPE;
    let done_percent = progress.ready() * 100 / needed.max(1);
    if done_percent > *shown_percent {
        *shown_percent = done_percent;
        fill.width = percent(done_percent as f32);
        text.0 = format!("{done_percent} %");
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
/// same for the base station's ship drawing. And a shield's bubble, and a fog cloud, which gets its look like any
/// other. And a warp.
fn spawn_shapes(
    scene_buffers: Res<SceneBuffers>,
    model_texture: Res<ModelTexture>,
    mut images: ResMut<Assets<Image>>,
    mut preview_materials: ResMut<Assets<PreviewMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut shield_materials: ResMut<Assets<ShieldMaterial>>,
    mut warp_materials: ResMut<Assets<WarpMaterial>>,
    mut commands: Commands,
) {
    let vertices = Rectangle::new(1.0, 1.0).mesh().build();
    let vertex_count = vertices.count_vertices();
    let colored = |mesh: Mesh| {
        mesh.with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0_f32; 4]; vertex_count])
    };
    // Shapes made in code, some without UVs; CAD models and mines' glow; lasers and repairs;
    // rocks.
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
            NextShape,
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            Transform::default(),
        ));
    }

    commands.spawn((
        NextShape,
        Mesh3d(plain.clone()),
        MeshMaterial3d(shield_materials.add(ShieldMaterial::new(&scene_buffers))),
        Transform::default(),
    ));
    commands.spawn((
        NextShape,
        Mesh3d(plain.clone()),
        MeshMaterial3d(warp_materials.add(WarpMaterial::default())),
        Transform::default(),
    ));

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
            NextShape,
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

/// Gizmo lines of the composite camera, which draws in 2D, have pipelines of their own too.
fn draw_screen_mark(mut gizmos: Gizmos<ScreenMarkGizmos>) {
    gizmos.line_2d(Vec2::ZERO, Vec2::X, Color::WHITE);
}
