//! The media grid (PLAN §7.4): the light that reaches the media (fog clouds, smoke, blast
//! dust, the dust motes), per view, in a grid around its camera at a few heights. Bevy's
//! lights don't reach particles (bevy_hanabi binds only the textures handed to it), and the
//! lamps' light in a medium needs the fog's absorption along each lamp's ray, too much per
//! pixel; so one compute pass per view fills the grid, after the view's shadow passes and
//! before its main pass (`fill_media_grid`):
//! - rgb: the lamps' light (the Bevy lights of [`PlaneLamp`] lamps the view draws), as
//!   bright as Bevy lights a surface facing them, blocked by their slice rows, as faint as
//!   the view draws their owners, and dimmed by the fog they cross (`fog_shade.wesl`);
//! - a: the share of the star's light that reaches the texel: the view's own star shadow
//!   map (bound in the pass), times the fog the star's ray crosses.
//! - Above the height layers, one layer for the plane: r says whether the view's ship sees
//!   each texel (its sight row), so particles get the fog of war; g is the star's light in the
//!   haze of open space, averaged over the heights of its slab ([`HazeLooks`]).
//!
//! The grid is one `Rgba16Float` 2D array, [`GRID_LAYERS_PER_VIEW`] layers per view (not 8
//! bits: the faint end of smooth light would band). Its texels are addressed toroidally by
//! world texel, so readers sample it by world XY alone, between the two height layers around
//! them (`media_grid_light` in `media.wesl`). Particles read everything from it; the glow
//! materials (the haze, the grid's lines) read the lamps from it and the star from
//! the haze's average; the fog clouds read the lamps from it, but take the star from the shadow
//! map per pixel: at the star's 7° a layer apart shifts a shadow by about 4 m, so the grid's star
//! is only good enough for the soft particles. All of them shade with `media.wesl`.
//!
//! Only the part of a view's grid that the view shows is lit (`MediaFrame::lit_workgroups`): the
//! grid has to hold a 32:9 view, and most show much less. The rest keeps what an earlier frame
//! wrote there, so nothing may read it.
//!
//! The fog clouds' blobs are written here too, for every material that dims light by the
//! fog (`SceneBuffers::fog_clouds`).
//!
//! [`PlaneLamp`]: super::slice_rows::PlaneLamp

use bevy::{
    asset::{RenderAssetUsages, embedded_asset, load_embedded_asset},
    camera::{CameraUpdateSystems, visibility::RenderLayers},
    core_pipeline::schedule::{Core3d, Core3dSystems},
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    pbr::{
        GlobalClusterableObjectMeta, LATE_SHADOW_PASS, LightMeta, MAX_CASCADES_PER_LIGHT,
        ShadowSamplers, ViewLightsUniformOffset, ViewShadowBindings, per_view_shadow_pass,
    },
    prelude::*,
    render::{
        Render, RenderApp, RenderStartup, RenderSystems,
        extract_resource::{ExtractResource, ExtractResourcePlugin},
        render_asset::RenderAssets,
        render_resource::{
            binding_types::{
                sampler, storage_buffer_read_only, texture_2d_array, texture_storage_2d_array,
                uniform_buffer, uniform_buffer_sized,
            },
            encase, *,
        },
        renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery},
        storage::GpuShaderBuffer,
        sync_world::MainEntity,
        texture::GpuImage,
    },
    shader::ShaderDefVal,
    transform::TransformSystems,
};
use kyper_sim::prelude::*;

use super::fog_material::{FOG_TOP, FogLooks};
use super::haze::{HAZE_HEIGHTS, HazeLooks};
use super::slice_rows::{ExtractedSliceLamp, GpuSliceLamps};
use super::{MediaSystems, SceneBuffers, slice_rows::MAX_LAMPS};
use crate::camera::{FollowCamera, MAX_VIEWS, seen_from};
use crate::graphics::GraphicsMode;

/// Texels along x and y of a view's grid: 220 × 104 m, all that a view ever sees (`widest_view`),
/// as past it the grid repeats. In split-screen a particle may read the other view's grid
/// (`MediaFrame::view_nearest`), so there is some more room above and below.
const GRID_TEXELS: UVec2 = UVec2::new(880, 416);
/// World size (m) of one texel.
pub(super) const GRID_TEXEL_SIZE: f32 = 0.25;
/// Height (m) of the lowest layer (below the deepest dust motes), and between layers: fine
/// enough for a cone 1 m up, which lights a slab only a few metres thick. The highest is the
/// fog's top.
const GRID_BOTTOM: f32 = -2.0;
const GRID_LAYER_STEP: f32 = 0.5;
/// Height layers per view.
const GRID_HEIGHTS: u32 = 13;
/// Layers per view in the grid texture: the heights, then the sight layer.
const GRID_LAYERS_PER_VIEW: u32 = GRID_HEIGHTS + 1;
/// The lowest (m) a medium that reads the grid is drawn: the haze of the biggest blast (7 m)
/// sinks this far, thrown out all round. (Below its lowest layer the grid gives that layer's
/// light.) Only a few of the blast's motes, specks, get deeper.
const LOWEST_READ: f32 = -12.0;
/// How far (m) past what a view shows its grid is lit: the texels filtering blends in, the
/// smoke's steps to either side (`SOURCE_GRADIENT_STEP`), and a frame's flight of the
/// camera, as the motes' motion prepass reads the grid before it is filled.
const LIT_MARGIN: f32 = 2.0;
/// How far (m) from its effect's origin a particle that reads the grid gets: the fastest
/// motes of the biggest blast.
const EFFECT_REACH: f32 = 30.0;
/// The fog clouds the media and surfaces are shaded by: a match's few, and room for ships'
/// smoke. Must match `fog_shade.wesl`.
const MAX_FOG_CLOUDS: usize = 16;
const MAX_FOG_BLOBS: usize = MAX_FOG_CLOUDS * FogCloud::MAX_BLOBS;

const WORKGROUP_SIZE: u32 = 8;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "media_grid.wesl");
    app.init_resource::<MediaGrid>()
        .init_resource::<MediaFrame>()
        .add_systems(
            PostUpdate,
            update_media_frame
                .after(TransformSystems::Propagate)
                .after(CameraUpdateSystems),
        );
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    app.add_plugins((
        ExtractResourcePlugin::<MediaGrid>::default(),
        ExtractResourcePlugin::<MediaFrame>::default(),
    ));
    app.sub_app_mut(RenderApp)
        .add_systems(RenderStartup, init_media_grid_pipeline)
        .add_systems(
            Render,
            (
                write_media_buffers.in_set(RenderSystems::PrepareResources),
                prepare_media_grid_bind_groups.in_set(RenderSystems::PrepareBindGroups),
            ),
        )
        .add_systems(
            Core3d,
            fill_media_grid
                .in_set(MediaSystems)
                .after(per_view_shadow_pass::<LATE_SHADOW_PASS>)
                .before(Core3dSystems::MainPass),
        );
}

/// The media grid's texture, which the media sample.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct MediaGrid {
    /// [`GRID_LAYERS_PER_VIEW`] layers per view: per height layer, rgb = the lamps' light,
    /// a = the star's share; then r = in the view's ship's sight (0..1), g = the star's
    /// light in the haze ([`HazeLooks`]).
    pub light: Handle<Image>,
}

impl FromWorld for MediaGrid {
    fn from_world(world: &mut World) -> Self {
        let mut image = Image::new_uninit(
            Extent3d {
                width: GRID_TEXELS.x,
                height: GRID_TEXELS.y,
                depth_or_array_layers: MAX_VIEWS as u32 * GRID_LAYERS_PER_VIEW,
            },
            TextureDimension::D2,
            TextureFormat::Rgba16Float,
            RenderAssetUsages::RENDER_WORLD,
        );
        image.texture_descriptor.usage =
            TextureUsages::STORAGE_BINDING | TextureUsages::TEXTURE_BINDING;
        image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
            address_mode_u: ImageAddressMode::Repeat,
            address_mode_v: ImageAddressMode::Repeat,
            mag_filter: ImageFilterMode::Linear,
            min_filter: ImageFilterMode::Linear,
            ..default()
        });
        image.texture_view_descriptor = Some(TextureViewDescriptor {
            dimension: Some(TextureViewDimension::D2Array),
            ..default()
        });
        Self {
            light: world.resource_mut::<Assets<Image>>().add(image),
        }
    }
}

/// What the media grid and the fog's absorption need to know about the current frame.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(crate) struct MediaFrame {
    /// One per view, in the order of the cameras (and of the grid's layers).
    pub(super) views: Vec<MediaFrameView>,
    fog_clouds: GpuFogClouds,
    /// The slab the haze takes the star's light in.
    haze: HazeLooks,
    /// How coarsely the grid is lit (`GraphicsMode::media_block`).
    mode: GraphicsMode,
}

#[derive(Clone, Debug)]
pub(super) struct MediaFrameView {
    /// The view's camera, in the main world.
    pub camera: Entity,
    /// Where it is: the haze's slab is averaged along its rays.
    camera_position: Vec3,
    /// World texel coordinate of the middle of the grid (and of the fog sheets' maps).
    center_texel: IVec2,
    /// The part of the world (m, along x and y) the view shows, down to [`LOWEST_READ`],
    /// with [`LIT_MARGIN`] around it.
    shown: Rect,
    /// What the view draws: only these lamps light its grid.
    layers: RenderLayers,
}

impl MediaFrame {
    /// The view that shows `point` nearest its middle: the one whose grid to read the light at
    /// `point` from, whichever view draws it.
    pub(crate) fn view_nearest(&self, point: Vec2) -> u32 {
        self.views
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                a.share_from_center(point)
                    .total_cmp(&b.share_from_center(point))
            })
            .map_or(0, |(index, _)| index as u32)
    }

    /// The workgroups of view `index`'s grid to light, counted from the grid's origin: those that
    /// cover what the view shows, and what other views show close by. An effect outside both
    /// views reads one grid, but its particles may show in the other view: up to
    /// [`EFFECT_REACH`] from its origin, which is no further than that from the view
    /// whose grid it reads.
    fn lit_workgroups(&self, index: usize) -> URect {
        let view = &self.views[index];
        let near = view.shown.inflate(2.0 * EFFECT_REACH);
        let lit = self
            .views
            .iter()
            .map(|other| other.shown.intersect(near))
            .filter(|shown_near| !shown_near.is_empty())
            .fold(view.shown, |lit, shown_near| lit.union(shown_near));

        let origin = view.origin_texel(GRID_TEXELS);
        let first_texel = (lit.min / GRID_TEXEL_SIZE).floor().as_ivec2() - origin;
        let end_texel = (lit.max / GRID_TEXEL_SIZE).ceil().as_ivec2() - origin;
        // What lies past the grid on one side is read from its other side, as it repeats: then
        // all of it is lit along that axis.
        let fits = first_texel.cmpge(IVec2::ZERO) & end_texel.cmple(GRID_TEXELS.as_ivec2());
        let first_texel = IVec2::select(fits, first_texel, IVec2::ZERO).as_uvec2();
        let end_texel = IVec2::select(fits, end_texel, GRID_TEXELS.as_ivec2()).as_uvec2();

        let group_texels = WORKGROUP_SIZE * self.mode.media_block();
        URect {
            min: first_texel / group_texels,
            max: UVec2::new(
                end_texel.x.div_ceil(group_texels),
                end_texel.y.div_ceil(group_texels),
            ),
        }
    }
}

impl MediaFrameView {
    /// World texel coordinate of the lower-left texel of a map of `texels` around the view.
    pub fn origin_texel(&self, texels: UVec2) -> IVec2 {
        self.center_texel - texels.as_ivec2() / 2
    }

    /// How far `point` is from the middle of what the view shows: 0 there, 1 at its edge.
    fn share_from_center(&self, point: Vec2) -> f32 {
        let offset = point - self.shown.center();
        (offset.abs() / self.shown.half_size()).max_element()
    }
}

/// Must match `FogCloudShade` in `fog_shade.wesl`.
#[derive(ShaderType, Clone, Copy, Debug, Default)]
struct GpuFogCloud {
    center: Vec2,
    radius: f32,
    first_blob: u32,
    blob_count: u32,
    /// `FogLooks`, for the sheets.
    wispiness: f32,
    noise_scale: f32,
}

/// Must match `FogClouds` in `fog_shade.wesl`.
#[derive(ShaderType, Clone, Debug)]
pub(super) struct GpuFogClouds {
    top: f32,
    cloud_count: u32,
    clouds: [GpuFogCloud; MAX_FOG_CLOUDS],
    /// xy = centre, z = radius, w = density.
    blobs: [Vec4; MAX_FOG_BLOBS],
}

// Arrays this long have no derived `Default`.
impl Default for GpuFogClouds {
    fn default() -> Self {
        Self {
            top: FOG_TOP,
            cloud_count: 0,
            clouds: [GpuFogCloud::default(); MAX_FOG_CLOUDS],
            blobs: [Vec4::ZERO; MAX_FOG_BLOBS],
        }
    }
}

impl GpuFogClouds {
    fn new<'a>(clouds: impl IntoIterator<Item = &'a FogCloud>) -> Self {
        let mut packed = Self::default();
        let mut blob_count = 0;
        for (slot, cloud) in packed.clouds.iter_mut().zip(clouds) {
            let bounds = cloud.bounds();
            let first_blob = blob_count;
            let looks = FogLooks::of(cloud.kind());
            for blob in cloud.blobs() {
                packed.blobs[blob_count] = blob.center.extend(blob.radius).extend(blob.density);
                blob_count += 1;
            }
            *slot = GpuFogCloud {
                center: bounds.center(),
                radius: bounds.half_size().length(),
                first_blob: first_blob as u32,
                blob_count: cloud.blobs().len() as u32,
                wispiness: looks.wispiness,
                noise_scale: looks.noise_scale,
            };
            packed.cloud_count += 1;
        }
        packed
    }
}

/// What a camera at `position` with `projection` shows, as in [`MediaFrameView::shown`].
fn shown_by(projection: &PerspectiveProjection, position: Vec3) -> Rect {
    let seen = seen_from(projection, position.z - LOWEST_READ);
    Rect::from_center_half_size(position.truncate(), seen + LIT_MARGIN)
}

/// Follow the cameras and the fog clouds. Uses the interpolated transforms, so the
/// light stays on what gives it off.
fn update_media_frame(
    cameras: Query<
        (
            Entity,
            &Camera,
            &Projection,
            &GlobalTransform,
            Option<&RenderLayers>,
        ),
        With<FollowCamera>,
    >,
    clouds: Query<&FogCloud>,
    haze: Res<HazeLooks>,
    mode: Res<GraphicsMode>,
    mut frame: ResMut<MediaFrame>,
) {
    let block = mode.media_block() as i32;
    let mut cameras: Vec<_> = cameras
        .iter()
        .filter(|(_, camera, ..)| camera.is_active)
        .collect();
    cameras.sort_by_key(|(_, camera, ..)| camera.order);
    cameras.truncate(MAX_VIEWS);
    frame.views = cameras
        .iter()
        .filter_map(|(entity, _, projection, transform, layers)| {
            // Every view's camera has a perspective (`follow_camera`).
            let Projection::Perspective(projection) = projection else {
                return None;
            };
            let center_texel = (transform.translation().truncate() / GRID_TEXEL_SIZE)
                .floor()
                .as_ivec2();
            Some(MediaFrameView {
                camera: *entity,
                camera_position: transform.translation(),
                // On a block corner, and so is the origin (half the grid is whole blocks), so
                // the blocks stay put in the world as the camera moves.
                center_texel: center_texel.div_euclid(IVec2::splat(block)) * block,
                shown: shown_by(projection, transform.translation()),
                layers: layers.cloned().unwrap_or_default(),
            })
        })
        .collect();
    frame.fog_clouds = GpuFogClouds::new(clouds);
    frame.haze = *haze;
    frame.mode = *mode;
}

/// Must match `MediaGridView` in `media_grid.wesl`.
#[derive(ShaderType, Clone, Copy, Debug, Default)]
struct GpuMediaGridView {
    origin_texel: IVec2,
    texel_size: f32,
    view_index: u32,
    first_layer: u32,
    lamp_count: u32,
    bottom: f32,
    layer_step: f32,
    heights: u32,
    block: u32,
    first_workgroup: UVec2,
    camera: Vec3,
    haze_thickness: f32,
    haze_weights: [Vec4; HAZE_HEIGHTS / 4],
}

/// Must match `MediaLamp` in `media_grid.wesl`.
#[derive(ShaderType, Clone, Copy, Debug)]
struct GpuMediaLamp {
    position: Vec3,
    range: f32,
    color: Vec3,
    radius: f32,
    direction: Vec3,
    cone_scale: f32,
    cone_offset: f32,
    light_id: u32,
    softening: f32,
}

impl GpuMediaLamp {
    /// Lights nothing: no range.
    const NONE: Self = Self {
        position: Vec3::ZERO,
        range: 0.0,
        color: Vec3::ZERO,
        radius: 0.0,
        direction: Vec3::ZERO,
        cone_scale: 0.0,
        cone_offset: 1.0,
        light_id: 0,
        softening: 0.0,
    };

    fn new(lamp: &ExtractedSliceLamp, light_id: usize) -> Self {
        let (direction, cone_scale, cone_offset) = match lamp.cone {
            Some(cone) => {
                // Bevy's spot scale and offset.
                let (cos_inner, cos_outer) = (cone.inner_angle.cos(), cone.outer_angle.cos());
                let scale = 1.0 / (cos_inner - cos_outer).max(1e-4);
                (cone.direction, scale, -cos_outer * scale)
            }
            None => (Vec3::ZERO, 0.0, 1.0),
        };
        Self {
            position: lamp.position,
            range: lamp.range,
            color: lamp.color,
            radius: lamp.radius,
            direction,
            cone_scale,
            cone_offset,
            light_id: light_id as u32,
            softening: lamp.softening,
        }
    }
}

#[derive(Resource)]
struct MediaGridPipeline {
    layout: BindGroupLayoutDescriptor,
    pipeline: CachedComputePipelineId,
}

#[derive(Resource, Default)]
struct MediaGridBuffers {
    /// One per view, in view order.
    views: Vec<UniformBuffer<GpuMediaGridView>>,
    lamps: Vec<StorageBuffer<Vec<GpuMediaLamp>>>,
}

/// The bind group a view's camera fills its grid with, its lights uniform's offset, and how
/// many workgroups its lit part takes along x and y.
#[derive(Component)]
struct MediaGridBindGroup {
    bind_group: BindGroup,
    lights_offset: u32,
    workgroups: UVec2,
}

fn init_media_grid_pipeline(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    pipeline_cache: Res<PipelineCache>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "media_grid",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, uniform_buffer::<GpuMediaGridView>(false)),
                (1, storage_buffer_read_only::<Vec<GpuMediaLamp>>(false)),
                // Bevy's lights uniform; the shader reads its first directional light.
                (2, uniform_buffer_sized(true, None)),
                (3, texture_2d_array(TextureSampleType::Depth)),
                (4, sampler(SamplerBindingType::Comparison)),
                (
                    5,
                    texture_storage_2d_array(
                        TextureFormat::Rgba16Float,
                        StorageTextureAccess::WriteOnly,
                    ),
                ),
                (120, storage_buffer_read_only::<GpuSliceLamps>(false)),
                (121, storage_buffer_read_only::<Vec<Vec2>>(false)),
                (122, storage_buffer_read_only::<GpuFogClouds>(false)),
            ),
        ),
    );
    let pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("media_grid".into()),
        layout: vec![layout.clone()],
        shader: load_embedded_asset!(asset_server.as_ref(), "media_grid.wesl"),
        shader_defs: vec![
            // The shared modules bind at the material group; here everything is group 0.
            ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 0),
            ShaderDefVal::UInt(
                "MAX_CASCADES_PER_LIGHT".into(),
                MAX_CASCADES_PER_LIGHT as u32,
            ),
        ],
        entry_point: Some("fill_media_grid".into()),
        ..default()
    });
    commands.insert_resource(MediaGridPipeline { layout, pipeline });
    commands.init_resource::<MediaGridBuffers>();
}

/// Write the fog clouds, and each view's grid placement and lamps.
#[allow(clippy::too_many_arguments)]
fn write_media_buffers(
    frame: Res<MediaFrame>,
    scene_buffers: Res<SceneBuffers>,
    lamps: Query<(Entity, &ExtractedSliceLamp)>,
    lights: Res<GlobalClusterableObjectMeta>,
    gpu_buffers: Res<RenderAssets<GpuShaderBuffer>>,
    mut buffers: ResMut<MediaGridBuffers>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
) {
    if let Some(fog_buffer) = gpu_buffers.get(&scene_buffers.fog_clouds) {
        let mut bytes = encase::StorageBuffer::new(Vec::<u8>::new());
        bytes
            .write(&frame.fog_clouds)
            .expect("the fog clouds fit their buffer");
        render_queue.write_buffer(&fog_buffer.buffer, 0, bytes.as_ref());
    }

    let buffers = buffers.as_mut();
    buffers.views.resize_with(frame.views.len(), default);
    buffers.lamps.resize_with(frame.views.len(), default);
    for (index, view) in frame.views.iter().enumerate() {
        let numbered = lamps.iter().filter_map(|(entity, lamp)| {
            let &light_id = lights.entity_to_index.get(&entity)?;
            Some((lamp, light_id))
        });
        let mut view_lamps = lamps_drawn_by(&view.layers, numbered);
        let lamp_count = view_lamps.len() as u32;
        // Storage buffers can't be empty: a lamp of no range lights nothing.
        if view_lamps.is_empty() {
            view_lamps.push(GpuMediaLamp::NONE);
        }
        buffers.views[index].set(GpuMediaGridView {
            origin_texel: view.origin_texel(GRID_TEXELS),
            texel_size: GRID_TEXEL_SIZE,
            view_index: index as u32,
            first_layer: index as u32 * GRID_LAYERS_PER_VIEW,
            lamp_count,
            bottom: GRID_BOTTOM,
            layer_step: GRID_LAYER_STEP,
            heights: GRID_HEIGHTS,
            block: frame.mode.media_block(),
            first_workgroup: frame.lit_workgroups(index).min,
            camera: view.camera_position,
            haze_thickness: frame.haze.thickness,
            haze_weights: frame.haze.weights(),
        });
        buffers.views[index].write_buffer(&render_device, &render_queue);
        buffers.lamps[index].set(view_lamps);
        buffers.lamps[index].write_buffer(&render_device, &render_queue);
    }
}

/// The lamps a view with `layers` draws, of `lamps` (each with the index Bevy gave its
/// light): a lamp lights only the grids of the views that draw its owner, so a glow never
/// reveals a ship to a player who can't see it. Lamps past `MAX_LAMPS` have no slice row.
fn lamps_drawn_by<'a>(
    layers: &RenderLayers,
    lamps: impl Iterator<Item = (&'a ExtractedSliceLamp, usize)>,
) -> Vec<GpuMediaLamp> {
    lamps
        .filter(|(lamp, light_id)| layers.intersects(&lamp.layers) && *light_id < MAX_LAMPS)
        .map(|(lamp, light_id)| GpuMediaLamp::new(lamp, light_id))
        .collect()
}

/// A bind group for each view's camera, with its own star shadow map and lights.
#[allow(clippy::too_many_arguments)]
fn prepare_media_grid_bind_groups(
    mut commands: Commands,
    frame: Res<MediaFrame>,
    pipeline: Res<MediaGridPipeline>,
    buffers: Res<MediaGridBuffers>,
    grid: Res<MediaGrid>,
    scene_buffers: Res<SceneBuffers>,
    images: Res<RenderAssets<GpuImage>>,
    gpu_buffers: Res<RenderAssets<GpuShaderBuffer>>,
    light_meta: Res<LightMeta>,
    shadow_samplers: Res<ShadowSamplers>,
    views: Query<(
        Entity,
        &MainEntity,
        &ViewShadowBindings,
        &ViewLightsUniformOffset,
    )>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
) {
    let (Some(grid_image), Some(slice_lamps), Some(slice_rows), Some(fog_clouds), Some(lights)) = (
        images.get(&grid.light),
        gpu_buffers.get(&scene_buffers.slice_lamps),
        gpu_buffers.get(&scene_buffers.slice_rows),
        gpu_buffers.get(&scene_buffers.fog_clouds),
        light_meta.view_gpu_lights.binding(),
    ) else {
        return;
    };
    let layout = pipeline_cache.get_bind_group_layout(&pipeline.layout);
    for (entity, main_entity, shadows, lights_offset) in &views {
        let Some(index) = frame
            .views
            .iter()
            .position(|view| view.camera == main_entity.id())
        else {
            continue;
        };
        let (Some(view_uniform), Some(lamps)) = (
            buffers.views.get(index).and_then(UniformBuffer::binding),
            buffers.lamps.get(index).and_then(StorageBuffer::binding),
        ) else {
            continue;
        };
        let bind_group = render_device.create_bind_group(
            "media_grid",
            &layout,
            &BindGroupEntries::with_indices((
                (0, view_uniform),
                (1, lamps),
                (2, lights.clone()),
                (3, &shadows.directional_light_depth_texture_view),
                (4, &shadow_samplers.directional_light_comparison_sampler),
                (5, &grid_image.texture_view),
                (120, slice_lamps.buffer.as_entire_binding()),
                (121, slice_rows.buffer.as_entire_binding()),
                (122, fog_clouds.buffer.as_entire_binding()),
            )),
        );
        commands.entity(entity).insert(MediaGridBindGroup {
            bind_group,
            lights_offset: lights_offset.offset,
            workgroups: frame.lit_workgroups(index).size(),
        });
    }
}

/// Fill the lit part of the view's grid, now that its star shadow map is drawn.
fn fill_media_grid(
    view: ViewQuery<&MediaGridBindGroup>,
    pipeline: Res<MediaGridPipeline>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let bind_group = view.into_inner();
    let Some(compute_pipeline) = pipeline_cache.get_compute_pipeline(pipeline.pipeline) else {
        return;
    };
    let mut pass = ctx
        .command_encoder()
        .begin_compute_pass(&ComputePassDescriptor {
            label: Some("media_grid"),
            timestamp_writes: None,
        });
    pass.set_pipeline(compute_pipeline);
    pass.set_bind_group(0, &bind_group.bind_group, &[bind_group.lights_offset]);
    let UVec2 { x, y } = bind_group.workgroups;
    pass.dispatch_workgroups(x, y, GRID_LAYERS_PER_VIEW);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{PlayerView, widest_view};
    use crate::lighting::slice_rows::LampShows;

    /// World size (m) of a view's grid.
    const GRID_SIZE: Vec2 = Vec2::new(
        GRID_TEXELS.x as f32 * GRID_TEXEL_SIZE,
        GRID_TEXELS.y as f32 * GRID_TEXEL_SIZE,
    );

    #[test]
    fn fog_clouds_pack_their_blobs_in_order() {
        let blob = |x: f32| FogBlob {
            center: Vec2::new(x, 0.0),
            radius: 2.0,
            density: 1.0,
        };
        let first = FogCloud::new(FogKind::Patch, vec![blob(0.0), blob(3.0)]);
        let second = FogCloud::new(FogKind::Heap, vec![blob(50.0)]);
        let packed = GpuFogClouds::new([&first, &second]);
        assert_eq!(packed.cloud_count, 2);
        assert_eq!(packed.clouds[1].first_blob, 2);
        assert_eq!(packed.clouds[1].blob_count, 1);
        assert_eq!(packed.blobs[2].x, 50.0);
        assert_eq!(packed.clouds[0].center, Vec2::new(1.5, 0.0));
    }

    #[test]
    fn each_view_gets_only_the_lamps_it_draws() {
        let lamp = |layers: RenderLayers| ExtractedSliceLamp {
            position: Vec3::ZERO,
            range: 5.0,
            color: Vec3::ONE,
            radius: 0.1,
            softening: 0.5,
            cone: None,
            faintness: 0,
            shows: LampShows::WithOwner,
            within: 0,
            layers,
        };
        let everywhere = lamp(RenderLayers::default());
        let first_only = lamp(RenderLayers::layer(PlayerView::own_layer(0)));
        let second_only = lamp(RenderLayers::layer(PlayerView::own_layer(1)));
        let hidden = lamp(RenderLayers::none());
        let lamps = [
            (&everywhere, 0),
            (&first_only, 1),
            (&second_only, 2),
            (&hidden, 3),
            (&everywhere, MAX_LAMPS),
        ];
        let drawn = |view: usize| {
            let layers = PlayerView {
                index: view,
                ship: Entity::PLACEHOLDER,
            }
            .render_layers();
            let lamps = lamps_drawn_by(&layers, lamps.iter().copied());
            lamps.iter().map(|lamp| lamp.light_id).collect::<Vec<_>>()
        };
        assert_eq!(drawn(0), vec![0, 1]);
        assert_eq!(drawn(1), vec![0, 2]);
    }

    #[test]
    fn the_grid_covers_every_view() {
        // The camera is up to an eco block off the grid's centre, and filtering reads the
        // next texel.
        let needed = widest_view(GRID_BOTTOM) + 3.0 * GRID_TEXEL_SIZE;
        assert!(needed.cmple(0.5 * GRID_SIZE).all(), "{needed}");
    }

    const WIDE: f32 = 16.0 / 9.0;

    /// A frame of views with these camera positions, each `aspect_ratio` wide.
    fn frame_of(cameras: &[Vec3], aspect_ratio: f32, mode: GraphicsMode) -> MediaFrame {
        let block = mode.media_block() as i32;
        let projection = PerspectiveProjection {
            fov: 45_f32.to_radians(),
            aspect_ratio,
            ..default()
        };
        let views = cameras.iter().map(|&camera| {
            let texel = (camera.truncate() / GRID_TEXEL_SIZE).floor().as_ivec2();
            MediaFrameView {
                camera: Entity::PLACEHOLDER,
                camera_position: camera,
                center_texel: texel.div_euclid(IVec2::splat(block)) * block,
                shown: shown_by(&projection, camera),
                layers: RenderLayers::default(),
            }
        });
        MediaFrame {
            views: views.collect(),
            mode,
            ..default()
        }
    }

    /// Whether the texel read at `point` is lit in view `index`'s grid this frame.
    fn is_lit(frame: &MediaFrame, index: usize, point: Vec2) -> bool {
        let texel = (point / GRID_TEXEL_SIZE).floor().as_ivec2();
        let in_grid = (texel - frame.views[index].origin_texel(GRID_TEXELS))
            .rem_euclid(GRID_TEXELS.as_ivec2())
            .as_uvec2();
        let workgroup = in_grid / (WORKGROUP_SIZE * frame.mode.media_block());
        let lit = frame.lit_workgroups(index);
        workgroup.cmpge(lit.min).all() && workgroup.cmplt(lit.max).all()
    }

    /// Points all over `area`, its edges included.
    fn points_in(area: Rect) -> impl Iterator<Item = Vec2> {
        let steps = 0..=24;
        steps.clone().flat_map(move |x| {
            steps
                .clone()
                .map(move |y| area.min + area.size() * Vec2::new(x as f32, y as f32) / 24.0)
        })
    }

    #[test]
    fn the_lit_part_covers_the_view() {
        let ship = Vec2::new(-37.3, 181.9);
        for mode in [GraphicsMode::Full, GraphicsMode::Eco] {
            let grid = GRID_TEXELS / (WORKGROUP_SIZE * mode.media_block());
            for (aspect_ratio, height) in [
                (WIDE, 70.0),
                (2.0 * WIDE, 70.0),
                (WIDE, 20.0),
                (WIDE, 640.0),
            ] {
                let frame = frame_of(&[ship.extend(height)], aspect_ratio, mode);
                for point in points_in(frame.views[0].shown) {
                    assert!(is_lit(&frame, 0, point), "{aspect_ratio} {height} {point}");
                }
                let lit = frame.lit_workgroups(0);
                assert!(lit.max.cmple(grid).all(), "{lit:?}");
            }
            // The point of it all: a usual view lights less than half of the grid.
            let usual = frame_of(&[ship.extend(70.0)], WIDE, mode);
            let lit = usual.lit_workgroups(0).size();
            assert!(2 * lit.element_product() < grid.element_product(), "{lit}");
        }
    }

    #[test]
    fn what_split_views_show_is_lit_in_the_grid_it_is_read_from() {
        for offset in [
            Vec2::ZERO,
            Vec2::new(60.0, 0.0),
            Vec2::new(90.0, 20.0),
            Vec2::new(-70.0, 60.0),
            Vec2::new(0.0, 110.0),
            Vec2::new(400.0, 0.0),
        ] {
            let cameras = [Vec3::new(0.0, 0.0, 85.0), offset.extend(85.0)];
            let frame = frame_of(&cameras, 0.5 * WIDE, GraphicsMode::Full);
            for (index, view) in frame.views.iter().enumerate() {
                for point in points_in(view.shown) {
                    // Materials read the grid of the view drawing them.
                    assert!(is_lit(&frame, index, point), "{offset} {point}");
                    // Particles read the one nearest their effect's origin.
                    for direction in 0..8 {
                        let angle = direction as f32 * std::f32::consts::FRAC_PI_4;
                        let origin = point + EFFECT_REACH * Vec2::from_angle(angle);
                        let read = frame.view_nearest(origin) as usize;
                        assert!(is_lit(&frame, read, point), "{offset} {point} {origin}");
                    }
                }
            }
        }
    }

    /// The value of `const <name>` in `source`, as written.
    fn wgsl_constant<'a>(source: &'a str, name: &str) -> &'a str {
        let declaration = source
            .lines()
            .find(|line| line.starts_with(&format!("const {name}:")))
            .unwrap_or_else(|| panic!("{name} is declared"));
        let value = declaration.split('=').nth(1).expect("it has a value");
        value.trim().trim_end_matches(';').trim_end_matches('u')
    }

    #[test]
    fn the_shaders_read_the_grid_as_it_is_laid_out() {
        let constant = |name| wgsl_constant(super::super::MEDIA_WGSL, name);
        assert_eq!(
            constant("MEDIA_GRID_SIZE"),
            format!("vec2({:?}, {:?})", GRID_SIZE.x, GRID_SIZE.y)
        );
        assert_eq!(constant("MEDIA_GRID_BOTTOM").parse(), Ok(GRID_BOTTOM));
        assert_eq!(
            constant("MEDIA_GRID_LAYER_STEP").parse(),
            Ok(GRID_LAYER_STEP)
        );
        assert_eq!(constant("MEDIA_GRID_HEIGHTS").parse(), Ok(GRID_HEIGHTS));
        assert_eq!(
            constant("MEDIA_GRID_LAYERS_PER_VIEW").parse(),
            Ok(GRID_LAYERS_PER_VIEW)
        );
        let pass = include_str!("media_grid.wesl");
        assert_eq!(
            wgsl_constant(pass, "HAZE_HEIGHTS").parse(),
            Ok(HAZE_HEIGHTS)
        );
        let fog_shade = include_str!("fog_shade.wesl");
        assert!(fog_shade.contains(&format!("array<FogCloudShade, {MAX_FOG_CLOUDS}>")));
        assert!(fog_shade.contains(&format!("array<vec4<f32>, {MAX_FOG_BLOBS}>")));
    }
}
