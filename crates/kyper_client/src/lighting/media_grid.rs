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
//! - Above the height layers, one layer says whether the view's ship sees each texel (its
//!   sight row), so particles get the fog of war.
//!
//! The grid is one `Rgba16Float` 2D array, [`GRID_LAYERS_PER_VIEW`] layers per view (not 8
//! bits: the faint end of smooth light would band). Its texels are addressed toroidally by
//! world texel, so readers sample it by world XY alone, between the two height layers around
//! them (`media_grid_light` in `media.wesl`). Particles read everything from it; the fog
//! clouds and glow materials read the lamps from it, but take the star from the shadow map
//! per pixel: at the star's 7° a layer apart shifts a shadow by about 4 m, so the grid's star
//! is only good enough for the soft particles. All of them shade with `media.wesl`.
//!
//! The fog clouds' blobs are written here too, for every material that dims light by the
//! fog (`SceneBuffers::fog_clouds`).
//!
//! [`PlaneLamp`]: super::slice_rows::PlaneLamp

use bevy::{
    asset::{RenderAssetUsages, embedded_asset, load_embedded_asset},
    camera::visibility::RenderLayers,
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
use super::slice_rows::{ExtractedSliceLamp, GpuSliceLamps};
use super::{MediaSystems, SceneBuffers, slice_rows::MAX_LAMPS};
use crate::camera::{FollowCamera, MAX_VIEWS};
use crate::graphics::GraphicsMode;

/// Texels along x and y of a view's grid.
const GRID_TEXELS: UVec2 = UVec2::new(880, 416);
/// World size (m) of one texel.
pub(super) const GRID_TEXEL_SIZE: f32 = 0.25;
/// World size (m) of a view's grid, 220 × 104 m: all that a view ever sees (`widest_view`),
/// as past it the grid repeats. In split-screen a particle may read the other view's grid
/// (`MediaFrame::view_nearest`) a few metres from its effect's origin, so there is some more
/// room above and below.
const GRID_SIZE: Vec2 = Vec2::new(
    GRID_TEXELS.x as f32 * GRID_TEXEL_SIZE,
    GRID_TEXELS.y as f32 * GRID_TEXEL_SIZE,
);
/// Height (m) of the lowest layer (below the deepest dust motes), and between layers: fine
/// enough for a cone 1 m up, which lights a slab only a few metres thick. The highest is the
/// fog's top.
const GRID_BOTTOM: f32 = -2.0;
const GRID_LAYER_STEP: f32 = 0.5;
/// Height layers per view.
const GRID_HEIGHTS: u32 = 13;
/// Layers per view in the grid texture: the heights, then the sight layer.
const GRID_LAYERS_PER_VIEW: u32 = GRID_HEIGHTS + 1;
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
            update_media_frame.after(TransformSystems::Propagate),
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
    /// a = the star's share; then r = in the view's ship's sight (0..1).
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
    /// How coarsely the grid is lit (`GraphicsMode::media_block`).
    mode: GraphicsMode,
}

#[derive(Clone, Debug)]
pub(super) struct MediaFrameView {
    /// The view's camera, in the main world.
    pub camera: Entity,
    /// World texel coordinate of the middle of the grid (and of the fog sheets' maps).
    center_texel: IVec2,
    /// What the view draws: only these lamps light its grid.
    layers: RenderLayers,
}

impl MediaFrame {
    /// The view whose grid `point` lies deepest in: the one to read the light at `point`
    /// from, whichever view draws it.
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
}

impl MediaFrameView {
    /// World texel coordinate of the lower-left texel of a map of `texels` around the view.
    pub fn origin_texel(&self, texels: UVec2) -> IVec2 {
        self.center_texel - texels.as_ivec2() / 2
    }

    /// How far `point` is from the grid's centre: 0 there, 1 at the grid's edge.
    fn share_from_center(&self, point: Vec2) -> f32 {
        let offset = point - self.center_texel.as_vec2() * GRID_TEXEL_SIZE;
        (offset.abs() / (0.5 * GRID_SIZE)).max_element()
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

/// Follow the cameras and the fog clouds. Uses the interpolated transforms, so the
/// light stays on what gives it off.
fn update_media_frame(
    cameras: Query<(Entity, &Camera, &GlobalTransform, Option<&RenderLayers>), With<FollowCamera>>,
    clouds: Query<&FogCloud>,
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
        .map(|(entity, _, transform, layers)| {
            let center_texel = (transform.translation().truncate() / GRID_TEXEL_SIZE)
                .floor()
                .as_ivec2();
            MediaFrameView {
                camera: *entity,
                // On a block corner, and so is the origin (half the grid is whole blocks), so
                // the blocks stay put in the world as the camera moves.
                center_texel: center_texel.div_euclid(IVec2::splat(block)) * block,
                layers: layers.cloned().unwrap_or_default(),
            }
        })
        .collect();
    frame.fog_clouds = GpuFogClouds::new(clouds);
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

/// The bind group a view's camera fills its grid with, and its lights uniform's offset.
#[derive(Component)]
struct MediaGridBindGroup {
    bind_group: BindGroup,
    lights_offset: u32,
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
        });
    }
}

/// Fill the view's part of the grid, now that its star shadow map is drawn.
fn fill_media_grid(
    view: ViewQuery<&MediaGridBindGroup>,
    frame: Res<MediaFrame>,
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
    let group_texels = WORKGROUP_SIZE * frame.mode.media_block();
    pass.dispatch_workgroups(
        GRID_TEXELS.x.div_ceil(group_texels),
        GRID_TEXELS.y.div_ceil(group_texels),
        GRID_LAYERS_PER_VIEW,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::{PlayerView, widest_view};
    use crate::lighting::slice_rows::LampShows;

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

    #[test]
    fn what_a_split_view_shows_lies_in_the_grid_it_is_lit_from() {
        let view = |center: Vec2| MediaFrameView {
            camera: Entity::PLACEHOLDER,
            center_texel: (center / GRID_TEXEL_SIZE).as_ivec2(),
            layers: RenderLayers::default(),
        };
        // Nearer to the first centre in metres, but past the first grid's edge.
        let frame = MediaFrame {
            views: vec![view(Vec2::ZERO), view(Vec2::new(70.0, 60.0))],
            ..default()
        };
        assert_eq!(frame.view_nearest(Vec2::new(8.0, 55.0)), 1);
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
        let fog_shade = include_str!("fog_shade.wesl");
        assert!(fog_shade.contains(&format!("array<FogCloudShade, {MAX_FOG_CLOUDS}>")));
        assert!(fog_shade.contains(&format!("array<vec4<f32>, {MAX_FOG_BLOBS}>")));
    }
}
