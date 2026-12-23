//! The fog clouds as sheets: a prototype to compare with the volume (`fog_material`)
//! ([`FogStyle`]; `KYPER_FOG=volume|sheets` picks one at startup).
//!
//! The views look straight down, so few heights are enough to give a cloud depth. Per view,
//! two compute passes write maps around the camera (`fog_sheets.wesl`): first the volume's
//! density at four heights, then how much of the star's light reaches each, marched through
//! all four as far as the low star throws a billow's shadow. One quad over the arena draws
//! them (`fog_sheets_material.wesl`): each view ray blends from sheet to sheet, without
//! reading any noise. The sheets shift against each other as the camera moves, and the wisps
//! of one show through the gaps of another.
//!
//! Looks only: concealment is the sim's.

use bevy::{
    asset::{RenderAssetUsages, embedded_asset, embedded_path, load_embedded_asset},
    core_pipeline::schedule::{Core3d, Core3dSystems},
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::{
        Render, RenderApp, RenderStartup, RenderSystems,
        extract_resource::{ExtractResource, ExtractResourcePlugin},
        render_asset::RenderAssets,
        render_resource::{
            binding_types::{
                sampler, storage_buffer_read_only, texture_2d_array, texture_3d,
                texture_storage_2d_array, uniform_buffer,
            },
            *,
        },
        renderer::{RenderContext, RenderDevice, RenderQueue, ViewQuery},
        storage::{GpuShaderBuffer, ShaderBuffer},
        sync_world::MainEntity,
        texture::GpuImage,
    },
    shader::{ShaderDefVal, ShaderRef},
};
use kyper_sim::arena::ArenaConfig;
use kyper_sim::prelude::*;

use super::fog_material::{FOG_TOP, FogNoise};
use super::materials::shader;
use super::media_grid::{GRID_TEXEL_SIZE, GpuFogClouds, MediaFrame};
use super::{AMBIENT_COLOR, MediaGrid, MediaSystems, STAR_COLOR, SceneBuffers};
use crate::camera::{MAX_VIEWS, farthest_seen};

/// Texels along x and y of a view's maps, each the size of a media grid texel.
const MAP_TEXELS: UVec2 = UVec2::new(928, 576);
/// World size (m) of a view's maps, 232 × 144 m: all that a view ever sees (`widest_view`),
/// and around it room for the march towards the star, which reads the fog up to 35 m away
/// (less at the sides, which only the widest windows show).
const MAP_SIZE: Vec2 = Vec2::new(
    MAP_TEXELS.x as f32 * GRID_TEXEL_SIZE,
    MAP_TEXELS.y as f32 * GRID_TEXEL_SIZE,
);

const WORKGROUP_SIZE: u32 = 8;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "fog_sheets.wesl");
    embedded_asset!(app, "fog_sheets_material.wesl");
    app.register_type::<FogStyle>()
        .insert_resource(FogStyle::from_env())
        .init_resource::<FogSheetsMaps>()
        .init_resource::<FogSheetsFrame>()
        .add_plugins(MaterialPlugin::<FogSheetsMaterial>::default())
        .add_systems(PostUpdate, update_sheets_frame);
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    app.add_plugins((
        ExtractResourcePlugin::<FogSheetsMaps>::default(),
        ExtractResourcePlugin::<FogSheetsFrame>::default(),
    ));
    app.sub_app_mut(RenderApp)
        .add_systems(RenderStartup, init_sheets_pipelines)
        .add_systems(
            Render,
            prepare_sheets_bind_groups.in_set(RenderSystems::PrepareBindGroups),
        )
        .add_systems(
            Core3d,
            draw_sheets_maps
                .in_set(MediaSystems)
                .before(Core3dSystems::MainPass),
        );
}

/// How the fog clouds are drawn (F2).
#[derive(Resource, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[reflect(Resource)]
pub enum FogStyle {
    /// Marched through as a volume (`FogMaterial`).
    #[default]
    Volume,
    /// A few sheets at different heights (`FogSheetsMaterial`).
    Sheets,
}

impl FogStyle {
    /// `KYPER_FOG=volume|sheets`.
    fn from_env() -> Self {
        match std::env::var("KYPER_FOG").ok().as_deref() {
            Some("volume") | None => Self::Volume,
            Some("sheets") => Self::Sheets,
            Some(other) => {
                warn!("KYPER_FOG={other}: expected volume or sheets");
                Self::Volume
            }
        }
    }
}

/// The sheets's maps, a layer per view, and the noise they are made from.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct FogSheetsMaps {
    /// The fog's density, a sheet per channel.
    density: Handle<Image>,
    /// The star's share, a sheet per channel.
    starlight: Handle<Image>,
    noise: Handle<Image>,
}

impl FromWorld for FogSheetsMaps {
    fn from_world(world: &mut World) -> Self {
        let noise = world.resource::<FogNoise>().0.clone();
        let mut images = world.resource_mut::<Assets<Image>>();
        Self {
            density: images.add(map_image()),
            starlight: images.add(map_image()),
            noise,
        }
    }
}

/// A map laid out as the media grid is, toroidal, but larger.
fn map_image() -> Image {
    let mut image = Image::new_uninit(
        Extent3d {
            width: MAP_TEXELS.x,
            height: MAP_TEXELS.y,
            depth_or_array_layers: MAX_VIEWS as u32,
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
    image
}

/// What draws the sheets, on one quad for all clouds.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct FogSheetsMaterial {
    #[uniform(0)]
    params: FogSheetsParams,
    #[texture(1, dimension = "2d_array")]
    #[sampler(2)]
    density: Handle<Image>,
    #[texture(3, dimension = "2d_array")]
    #[sampler(4)]
    starlight: Handle<Image>,
    #[texture(5, dimension = "3d")]
    #[sampler(6)]
    noise: Handle<Image>,
    /// `SceneBuffers`: which view draws it and what its ship sees.
    #[storage(120, read_only)]
    slice_lamps: Handle<ShaderBuffer>,
    #[storage(121, read_only)]
    slice_rows: Handle<ShaderBuffer>,
    /// `MediaGrid`.
    #[texture(123, dimension = "2d_array")]
    #[sampler(124)]
    media_grid: Handle<Image>,
}

/// Must match `FogSheetsParams` in `fog_sheets_material.wesl`.
#[derive(ShaderType, Clone)]
struct FogSheetsParams {
    ambient_color: Vec3,
    star_color: Vec3,
    size: Vec2,
}

impl FogSheetsMaterial {
    pub fn new(maps: &FogSheetsMaps, grid: &MediaGrid, scene_buffers: &SceneBuffers) -> Self {
        Self {
            params: FogSheetsParams {
                ambient_color: AMBIENT_COLOR,
                star_color: STAR_COLOR,
                size: MAP_SIZE,
            },
            density: maps.density.clone(),
            starlight: maps.starlight.clone(),
            noise: maps.noise.clone(),
            slice_lamps: scene_buffers.slice_lamps.clone(),
            slice_rows: scene_buffers.slice_rows.clone(),
            media_grid: grid.light.clone(),
        }
    }

    /// The quad it is drawn on, at the fog's top: every view ray enters the fog there.
    pub fn quad(arena: &ArenaConfig) -> (Mesh, Transform) {
        let quad = Rectangle::from_size(2.0 * farthest_seen(arena, FOG_TOP));
        (quad.into(), Transform::from_xyz(0.0, 0.0, FOG_TOP))
    }
}

impl Material for FogSheetsMaterial {
    fn fragment_shader() -> ShaderRef {
        shader(embedded_path!("fog_sheets_material.wesl"))
    }

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }
}

/// What the maps need to know about the current frame, besides `MediaFrame`.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
struct FogSheetsFrame {
    style: FogStyle,
    towards_star: Vec3,
    time: f32,
}

fn update_sheets_frame(
    style: Res<FogStyle>,
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    time: Res<Time>,
    mut frame: ResMut<FogSheetsFrame>,
) {
    *frame = FogSheetsFrame {
        style: *style,
        towards_star: config.star_vector(*tick),
        time: time.elapsed_secs_wrapped(),
    };
}

/// Must match `FogSheetsView` in `fog_sheets.wesl`.
#[derive(ShaderType, Clone, Copy)]
struct GpuFogSheetsView {
    origin_texel: IVec2,
    texel_size: f32,
    layer: u32,
    towards_star: Vec3,
    time: f32,
}

#[derive(Resource)]
struct FogSheetsPipelines {
    fill_layout: BindGroupLayoutDescriptor,
    fill: CachedComputePipelineId,
    light_layout: BindGroupLayoutDescriptor,
    light: CachedComputePipelineId,
}

/// On a view's camera while its sheets is drawn.
#[derive(Component)]
struct FogSheetsBindGroups {
    fill: BindGroup,
    light: BindGroup,
}

fn init_sheets_pipelines(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    pipeline_cache: Res<PipelineCache>,
) {
    let filtered = TextureSampleType::Float { filterable: true };
    let written =
        || texture_storage_2d_array(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly);
    let fill_layout = BindGroupLayoutDescriptor::new(
        "fill_fog_sheets",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, uniform_buffer::<GpuFogSheetsView>(false)),
                (1, texture_3d(filtered)),
                (2, sampler(SamplerBindingType::Filtering)),
                (3, written()),
                (122, storage_buffer_read_only::<GpuFogClouds>(false)),
            ),
        ),
    );
    let light_layout = BindGroupLayoutDescriptor::new(
        "light_fog_sheets",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, uniform_buffer::<GpuFogSheetsView>(false)),
                (4, texture_2d_array(filtered)),
                (5, sampler(SamplerBindingType::Filtering)),
                (6, written()),
            ),
        ),
    );
    let pipeline = |entry_point: &'static str, layout: &BindGroupLayoutDescriptor| {
        pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(entry_point.into()),
            layout: vec![layout.clone()],
            shader: load_embedded_asset!(asset_server.as_ref(), "fog_sheets.wesl"),
            // The shared modules bind at the material group; here everything is group 0.
            shader_defs: vec![ShaderDefVal::UInt("MATERIAL_BIND_GROUP".into(), 0)],
            entry_point: Some(entry_point.into()),
            ..default()
        })
    };
    let fill = pipeline("fill_sheets", &fill_layout);
    let light = pipeline("light_sheets", &light_layout);
    commands.insert_resource(FogSheetsPipelines {
        fill_layout,
        fill,
        light_layout,
        light,
    });
}

#[allow(clippy::too_many_arguments)]
fn prepare_sheets_bind_groups(
    mut commands: Commands,
    frame: Res<FogSheetsFrame>,
    media_frame: Res<MediaFrame>,
    maps: Res<FogSheetsMaps>,
    pipelines: Res<FogSheetsPipelines>,
    pipeline_cache: Res<PipelineCache>,
    scene_buffers: Res<SceneBuffers>,
    images: Res<RenderAssets<GpuImage>>,
    gpu_buffers: Res<RenderAssets<GpuShaderBuffer>>,
    cameras: Query<(Entity, &MainEntity)>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
) {
    let (Some(density), Some(starlight), Some(noise), Some(fog_clouds)) = (
        images.get(&maps.density),
        images.get(&maps.starlight),
        images.get(&maps.noise),
        gpu_buffers.get(&scene_buffers.fog_clouds),
    ) else {
        return;
    };
    for (index, view) in media_frame.views.iter().enumerate() {
        let Some((camera, _)) = cameras.iter().find(|(_, main)| main.id() == view.camera) else {
            continue;
        };
        if frame.style != FogStyle::Sheets {
            commands.entity(camera).remove::<FogSheetsBindGroups>();
            continue;
        }
        let mut uniform = UniformBuffer::from(GpuFogSheetsView {
            origin_texel: view.origin_texel(MAP_TEXELS),
            texel_size: GRID_TEXEL_SIZE,
            layer: index as u32,
            towards_star: frame.towards_star,
            time: frame.time,
        });
        uniform.write_buffer(&render_device, &render_queue);
        let Some(uniform) = uniform.binding() else {
            continue;
        };
        let fill = render_device.create_bind_group(
            "fill_fog_sheets",
            &pipeline_cache.get_bind_group_layout(&pipelines.fill_layout),
            &BindGroupEntries::with_indices((
                (0, uniform.clone()),
                (1, &noise.texture_view),
                (2, &noise.sampler),
                (3, &density.texture_view),
                (122, fog_clouds.buffer.as_entire_binding()),
            )),
        );
        let light = render_device.create_bind_group(
            "light_fog_sheets",
            &pipeline_cache.get_bind_group_layout(&pipelines.light_layout),
            &BindGroupEntries::with_indices((
                (0, uniform),
                (4, &density.texture_view),
                (5, &density.sampler),
                (6, &starlight.texture_view),
            )),
        );
        commands
            .entity(camera)
            .insert(FogSheetsBindGroups { fill, light });
    }
}

fn draw_sheets_maps(
    view: ViewQuery<&FogSheetsBindGroups>,
    pipelines: Res<FogSheetsPipelines>,
    pipeline_cache: Res<PipelineCache>,
    mut ctx: RenderContext,
) {
    let bind_groups = view.into_inner();
    let (Some(fill), Some(light)) = (
        pipeline_cache.get_compute_pipeline(pipelines.fill),
        pipeline_cache.get_compute_pipeline(pipelines.light),
    ) else {
        return;
    };
    let mut pass = ctx
        .command_encoder()
        .begin_compute_pass(&ComputePassDescriptor {
            label: Some("fog_sheets"),
            timestamp_writes: None,
        });
    let groups = MAP_TEXELS.map(|texels| texels.div_ceil(WORKGROUP_SIZE));
    for (pipeline, bind_group) in [(fill, &bind_groups.fill), (light, &bind_groups.light)] {
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, bind_group, &[]);
        pass.dispatch_workgroups(groups.x, groups.y, 1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::camera::widest_view;

    #[test]
    fn the_fog_fades_out_past_every_view() {
        // Where `fog_sheets_material.wesl` starts to fade it.
        assert!(include_str!("fog_sheets_material.wesl").contains("smoothstep(0.85, 0.91,"));
        let view = widest_view(FOG_TOP);
        assert!(view.cmple(0.85 * 0.5 * MAP_SIZE).all(), "{view}");
    }
}
