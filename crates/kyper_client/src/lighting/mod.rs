//! 2D ray-traced lighting (PLAN §7.4): the renderer traces the sim's own light model
//! (`kyper_sim::light`) instead of using Bevy's 3D lights and shadow maps.
//!
//! Each frame, on the GPU (`pipeline`):
//! 1. Occluder hulls are drawn into a height texture (each occluder's half-height `h/2`).
//! 2. A distance field to the hull edges is built with the jump-flood algorithm.
//! 3. Each texel marches towards the star, stepping by the distance field. The ray rises
//!    at `tan(elevation)`, and the texel is in shadow where an occluder is above the ray: the
//!    sim's shadow test. A few deeper start heights give soft, volume-like trails.
//! 4. Light sources (ship lights, sentry searchlights, and the client's own `LightFlash`es) are
//!    marched in the plane, each a pool plus a cone; any occluder blocks them.
//!
//! The field is a square of texels around the camera, snapped to whole texels. The light
//! texture is addressed toroidally (world texel modulo the field size), so materials
//! sample it by world XY alone and never need to know where the field currently is.
//!
//! Split-screen traces one field per view, around each camera, into its own layer of the
//! light texture. The occluders and light sources are collected once for all of them, and
//! the passes reuse the height and distance-field textures one field after the other.
//! Materials sample the layer whose field centre is nearest the view drawing them.

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::{
        extract_resource::ExtractResource,
        render_resource::{
            Extent3d, ShaderType, TextureDimension, TextureFormat, TextureUsages, TextureViewDescriptor,
            TextureViewDimension,
        },
        RenderApp,
    },
    transform::TransformSystems,
};
use kyper_sim::prelude::*;

use crate::camera::{FollowCamera, MAX_VIEWS};

mod materials;
mod pipeline;

pub use materials::{GlowMaterial, LitMaterial, StarShadow};

/// Texels along each side of the field.
pub const FIELD_TEXELS: u32 = 1024;
/// World size (m) of one texel.
pub const TEXEL_SIZE: f32 = 0.125;
/// World size (m) of the field. Covers a 16:9 view from the follow camera plus a margin
/// longer than the longest star shadow, so occluders just off screen still cast.
pub const FIELD_SIZE: f32 = FIELD_TEXELS as f32 * TEXEL_SIZE;
/// Light sources beyond this many are not drawn.
const MAX_LIGHT_SOURCES: usize = 24;

pub fn plugin(app: &mut App) {
    app.init_resource::<LightFieldTextures>()
        .init_resource::<LightFieldFrame>()
        .add_plugins(materials::plugin)
        .add_systems(
            PostUpdate,
            update_light_field_frame.after(TransformSystems::Propagate),
        );
    if app.get_sub_app(RenderApp).is_some() {
        pipeline::build(app);
    }
}

/// A brief pool of light that only the client draws, such as an explosion's flash. Lights the
/// scene like a sim `LightSource` pool, scaled by `brightness`, but the sim knows nothing of it.
#[derive(Component, Debug, Clone, Copy)]
pub struct LightFlash {
    pub radius: f32,
    /// 1 is as bright as a ship light's pool.
    pub brightness: f32,
    /// Tints the light, relative to the sim's light sources (white).
    pub color: LinearRgba,
}

/// The textures of the lighting pass. Only `light` is meant to be sampled by materials.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct LightFieldTextures {
    /// Half-height of the occluder covering each texel (0 = open space). Field-local.
    heights: Handle<Image>,
    /// Jump-flood ping-pong: nearest hull-edge texel for each texel. Field-local.
    edge_seeds: [Handle<Image>; 2],
    /// Light reaching each texel, addressed toroidally by world position, one layer per
    /// field: r = star (hard, the sim's test), g = star (soft, averaged over the dust
    /// depths), b = light sources, a = star ceiling.
    pub light: Handle<Image>,
}

impl FromWorld for LightFieldTextures {
    fn from_world(world: &mut World) -> Self {
        let mut images = world.resource_mut::<Assets<Image>>();
        let mut texture = |format: TextureFormat, layers: usize| {
            let mut image = Image::new_uninit(
                Extent3d {
                    width: FIELD_TEXELS,
                    height: FIELD_TEXELS,
                    depth_or_array_layers: layers as u32,
                },
                TextureDimension::D2,
                format,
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
                dimension: Some(if layers > 1 { TextureViewDimension::D2Array } else { TextureViewDimension::D2 }),
                ..default()
            });
            images.add(image)
        };
        Self {
            heights: texture(TextureFormat::R32Float, 1),
            edge_seeds: [texture(TextureFormat::Rg32Float, 1), texture(TextureFormat::Rg32Float, 1)],
            light: texture(TextureFormat::Rgba16Float, MAX_VIEWS),
        }
    }
}

/// Everything the lighting pass needs to know about the current frame.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
struct LightFieldFrame {
    /// World texel of each field's lower-left texel: one field per view, in the order of
    /// the light texture's layers. None without a camera.
    field_origins: Vec<IVec2>,
    /// Shared by all fields, but for `origin_texel`, which each field sets to its own.
    uniform: LightFieldUniform,
    occluders: Vec<GpuOccluder>,
    /// Hull vertices of all `occluders`, in world space, counter-clockwise.
    vertices: Vec<Vec2>,
    /// What materials need to colour the light sources' light, in the uniform's order.
    light_source_tints: LightSourceTints,
}

impl LightFieldFrame {
    /// World position of each field's centre, in layer order.
    fn field_centers(&self) -> impl Iterator<Item = Vec2> + '_ {
        self.field_origins
            .iter()
            .map(|origin| (*origin + IVec2::splat(FIELD_TEXELS as i32 / 2)).as_vec2() * TEXEL_SIZE)
    }
}

/// Per light source, for materials: `spots` xy = position, z = reach (m), w = brightness;
/// `colors` rgb = tint. Materials can't tell from the light texture which light lit a
/// point, so they mix the tints, weighted by brightness and closeness.
#[derive(Clone, Copy, PartialEq, Default)]
pub(crate) struct LightSourceTints {
    pub spots: [Vec4; MAX_LIGHT_SOURCES],
    pub colors: [Vec4; MAX_LIGHT_SOURCES],
}

#[derive(ShaderType, Clone, Default)]
struct LightFieldUniform {
    /// World texel coordinate of the field's lower-left texel.
    origin_texel: IVec2,
    texel_size: f32,
    occluder_count: u32,
    /// Unit vector in the plane towards the star.
    star_direction: Vec2,
    tan_elevation: f32,
    /// Half-height of the tallest possible occluder: no shadow ray needs to rise above it.
    max_half_height: f32,
    light_source_count: u32,
    /// Per light: xy = position, zw = cone direction.
    light_source_poses: [Vec4; MAX_LIGHT_SOURCES],
    /// Per light: x = pool radius, y = cone range, z = cone half angle, w = brightness.
    light_source_shapes: [Vec4; MAX_LIGHT_SOURCES],
}

/// One light source, as the light pass and the materials see it.
struct GpuLightSource {
    pose: Vec4,
    shape: Vec4,
    spot: Vec4,
    color: LinearRgba,
}

#[derive(ShaderType, Clone, Copy)]
struct GpuOccluder {
    bounds_min: Vec2,
    bounds_max: Vec2,
    half_height: f32,
    first_vertex: u32,
    vertex_count: u32,
}

/// Follow the cameras, and collect the occluders and light sources the fields cover. Uses
/// the interpolated transforms, so shadows stay glued to the meshes.
fn update_light_field_frame(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    cameras: Query<(&Camera, &GlobalTransform), With<FollowCamera>>,
    occluders: Query<(&GlobalTransform, &Occluder)>,
    light_sources: Query<(&GlobalTransform, &LightSource, &Visibility)>,
    flashes: Query<(&GlobalTransform, &LightFlash)>,
    mut frame: ResMut<LightFieldFrame>,
) {
    let frame = &mut *frame;
    let mut cameras: Vec<_> = cameras.iter().filter(|(camera, _)| camera.is_active).collect();
    cameras.sort_by_key(|(camera, _)| camera.order);
    frame.field_origins.clear();
    frame.field_origins.extend(cameras.iter().take(MAX_VIEWS).map(|(_, transform)| {
        let center_texel = (transform.translation().truncate() / TEXEL_SIZE).floor().as_ivec2();
        center_texel - IVec2::splat(FIELD_TEXELS as i32 / 2)
    }));
    let field_bounds: Vec<(Vec2, Vec2)> = frame
        .field_origins
        .iter()
        .map(|origin| {
            let min = origin.as_vec2() * TEXEL_SIZE;
            (min, min + Vec2::splat(FIELD_SIZE))
        })
        .collect();

    frame.occluders.clear();
    frame.vertices.clear();
    for (transform, occluder) in &occluders {
        let first_vertex = frame.vertices.len();
        frame
            .vertices
            .extend(occluder.vertices().iter().map(|v| transform.transform_point(v.extend(0.0)).truncate()));
        let hull = &frame.vertices[first_vertex..];
        let bounds_min = hull.iter().copied().fold(Vec2::MAX, Vec2::min);
        let bounds_max = hull.iter().copied().fold(Vec2::MIN, Vec2::max);
        let in_a_field = field_bounds
            .iter()
            .any(|(field_min, field_max)| bounds_max.cmpge(*field_min).all() && bounds_min.cmple(*field_max).all());
        if !in_a_field {
            frame.vertices.truncate(first_vertex);
            continue;
        }
        frame.occluders.push(GpuOccluder {
            bounds_min,
            bounds_max,
            half_height: occluder.height() * 0.5,
            first_vertex: first_vertex as u32,
            vertex_count: hull.len() as u32,
        });
    }

    // Lights of things no local player can see aren't drawn: a glow must not reveal them.
    // Flashes are only spawned where the local players see them.
    let shown = light_sources
        .iter()
        .filter(|(.., visibility)| **visibility != Visibility::Hidden)
        .map(|(transform, light, _)| {
            let direction = light.cone_direction;
            let position = transform.translation().truncate();
            let reach = light.pool_radius.max(light.cone_range * 0.5);
            GpuLightSource {
                pose: position.extend(direction.x).extend(direction.y),
                shape: Vec4::new(light.pool_radius, light.cone_range, light.cone_half_angle, 1.0),
                spot: position.extend(reach).extend(1.0),
                color: LinearRgba::WHITE,
            }
        });
    let flashes = flashes.iter().map(|(transform, flash)| {
        let position = transform.translation().truncate();
        GpuLightSource {
            pose: position.extend(0.0).extend(0.0),
            shape: Vec4::new(flash.radius, 0.0, 0.0, flash.brightness),
            spot: position.extend(flash.radius * 0.5).extend(flash.brightness),
            color: flash.color,
        }
    });
    let mut light_source_poses = [Vec4::ZERO; MAX_LIGHT_SOURCES];
    let mut light_source_shapes = [Vec4::ZERO; MAX_LIGHT_SOURCES];
    let mut tints = LightSourceTints::default();
    let mut light_source_count = 0;
    for (index, light) in shown.chain(flashes).take(MAX_LIGHT_SOURCES).enumerate() {
        light_source_poses[index] = light.pose;
        light_source_shapes[index] = light.shape;
        tints.spots[index] = light.spot;
        tints.colors[index] = light.color.to_vec4();
        light_source_count += 1;
    }
    frame.light_source_tints = tints;

    frame.uniform = LightFieldUniform {
        origin_texel: IVec2::ZERO,
        texel_size: TEXEL_SIZE,
        occluder_count: frame.occluders.len() as u32,
        star_direction: config.star_direction(*tick),
        tan_elevation: config.star_elevation.tan(),
        max_half_height: Occluder::MAX_HEIGHT * 0.5,
        light_source_count,
        light_source_poses,
        light_source_shapes,
    };
}
