//! 2D ray-traced lighting (PLAN §7.4): the renderer traces the sim's own light model
//! (`kyper_sim::light`) instead of using Bevy's 3D lights and shadow maps.
//!
//! Each frame, on the GPU (`pipeline`):
//! 1. Occluder hulls are drawn into a height texture (each occluder's half-height `h/2`).
//! 2. A distance field to the hull edges is built with the jump-flood algorithm.
//! 3. Each texel marches towards the star, stepping by the distance field. The ray rises
//!    at `tan(elevation)`, and the texel is in shadow where an occluder is above the ray: the
//!    sim's shadow test. A few deeper start heights give soft, volume-like trails.
//! 4. Light sources (ship lights, sentry searchlights) are marched in the plane, each a pool
//!    plus a cone; any occluder blocks them.
//!
//! The field is a square of texels around the camera, snapped to whole texels. The light
//! texture is addressed toroidally (world texel modulo the field size), so materials
//! sample it by world XY alone and never need to know where the field currently is.

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::{
        extract_resource::ExtractResource,
        render_resource::{Extent3d, ShaderType, TextureDimension, TextureFormat, TextureUsages},
        RenderApp,
    },
    transform::TransformSystems,
};
use kyper_sim::prelude::*;

use crate::camera::FollowCamera;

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

/// The textures of the lighting pass. Only `light` is meant to be sampled by materials.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct LightFieldTextures {
    /// Half-height of the occluder covering each texel (0 = open space). Field-local.
    heights: Handle<Image>,
    /// Jump-flood ping-pong: nearest hull-edge texel for each texel. Field-local.
    edge_seeds: [Handle<Image>; 2],
    /// Light reaching each texel, addressed toroidally by world position:
    /// r = star (hard, the sim's test), g = star (soft, averaged over the dust depths),
    /// b = light sources.
    pub light: Handle<Image>,
}

impl FromWorld for LightFieldTextures {
    fn from_world(world: &mut World) -> Self {
        let mut images = world.resource_mut::<Assets<Image>>();
        let mut texture = |format: TextureFormat| {
            let mut image = Image::new_uninit(
                Extent3d {
                    width: FIELD_TEXELS,
                    height: FIELD_TEXELS,
                    depth_or_array_layers: 1,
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
            images.add(image)
        };
        Self {
            heights: texture(TextureFormat::R32Float),
            edge_seeds: [texture(TextureFormat::Rg32Float), texture(TextureFormat::Rg32Float)],
            light: texture(TextureFormat::Rgba16Float),
        }
    }
}

/// Everything the lighting pass needs to know about the current frame.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
struct LightFieldFrame {
    uniform: LightFieldUniform,
    occluders: Vec<GpuOccluder>,
    /// Hull vertices of all `occluders`, in world space, counter-clockwise.
    vertices: Vec<Vec2>,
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
    /// Per light: x = pool radius, y = cone range, z = cone half angle.
    light_source_shapes: [Vec4; MAX_LIGHT_SOURCES],
}

#[derive(ShaderType, Clone, Copy)]
struct GpuOccluder {
    bounds_min: Vec2,
    bounds_max: Vec2,
    half_height: f32,
    first_vertex: u32,
    vertex_count: u32,
}

/// Follow the camera, and collect the occluders and light sources the field covers. Uses the
/// interpolated transforms, so shadows stay glued to the meshes.
fn update_light_field_frame(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    camera: Option<Single<&GlobalTransform, With<FollowCamera>>>,
    occluders: Query<(&GlobalTransform, &Occluder)>,
    light_sources: Query<(&GlobalTransform, &LightSource, &Visibility)>,
    mut frame: ResMut<LightFieldFrame>,
) {
    let Some(camera) = camera else { return };
    let center_texel = (camera.translation().truncate() / TEXEL_SIZE).floor().as_ivec2();
    let origin_texel = center_texel - IVec2::splat(FIELD_TEXELS as i32 / 2);
    let field_min = origin_texel.as_vec2() * TEXEL_SIZE;
    let field_max = field_min + Vec2::splat(FIELD_SIZE);

    let frame = &mut *frame;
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
        if bounds_max.cmplt(field_min).any() || bounds_min.cmpgt(field_max).any() {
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

    // Lights of things the local player can't see aren't drawn: a glow must not reveal them.
    let mut light_source_poses = [Vec4::ZERO; MAX_LIGHT_SOURCES];
    let mut light_source_shapes = [Vec4::ZERO; MAX_LIGHT_SOURCES];
    let mut light_source_count = 0;
    let shown = light_sources.iter().filter(|(.., visibility)| **visibility != Visibility::Hidden);
    for ((transform, light, _), (pose, shape)) in
        shown.zip(light_source_poses.iter_mut().zip(&mut light_source_shapes))
    {
        let direction = light.cone_direction;
        *pose = transform.translation().truncate().extend(direction.x).extend(direction.y);
        *shape = Vec4::new(light.pool_radius, light.cone_range, light.cone_half_angle, 0.0);
        light_source_count += 1;
    }

    frame.uniform = LightFieldUniform {
        origin_texel,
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
