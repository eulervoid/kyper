//! 2D ray-traced lighting (PLAN §7.4): the renderer traces the sim's own light model
//! (`kyper_sim::light`) instead of using Bevy's 3D lights and shadow maps.
//!
//! Each frame, on the GPU (`pipeline`):
//! 1. Occluder hulls are drawn into a height texture (each occluder's half-height `h/2`).
//! 2. A distance field to the hull edges is built with the jump-flood algorithm.
//! 3. Each texel marches towards the star, stepping by the distance field. The ray rises
//!    at `tan(elevation)`, and the texel is in shadow where an occluder is above the ray: the
//!    sim's shadow test. A few deeper start heights give soft, volume-like trails.
//! 4. Light sources (ship lights, sentry searchlights, and the client's own `LightPool`s:
//!    blast flashes, engines, projectiles) are marched in the plane, each a pool plus a cone
//!    in its own colour; any occluder blocks them.
//!
//! The result is two textures: `star_light` and `source_light`. The field is a square of
//! texels around the camera, snapped to whole texels. Both textures are addressed toroidally (world texel modulo the field size), so materials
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
pub const FIELD_TEXELS: u32 = 1280;
/// World size (m) of one texel.
pub const TEXEL_SIZE: f32 = 0.125;
/// World size (m) of the field. Covers a 16:9 view from the follow camera plus a margin
/// longer than the longest star shadow, so occluders just off screen still cast.
pub const FIELD_SIZE: f32 = FIELD_TEXELS as f32 * TEXEL_SIZE;
/// Light sources beyond this many are not drawn. The sim's come first.
const MAX_LIGHT_SOURCES: usize = 48;
/// The colour of the sim's light sources (ship lights, sentry searchlights): a cool white.
const SIM_LIGHT_COLOR: LinearRgba = LinearRgba::rgb(1.1, 1.15, 1.25);
/// The star's light where `star_light` says it reaches, for everything lit by the field:
/// lit materials, smoke and blast dust. (Glow materials pick their own glow per material.)
pub const STAR_COLOR: Vec3 = Vec3::new(1.9, 1.8, 1.65);
/// Light from everywhere: faint starlight scattered back by the dust.
pub const AMBIENT_COLOR: Vec3 = Vec3::new(0.02, 0.022, 0.03);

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

/// A pool of coloured light that only the client draws: an explosion's flash, an engine's
/// glow, a projectile's. Lights the scene like a sim `LightSource` pool, but the sim knows
/// nothing of it, so it never reveals anyone; and like everything drawn, it is left out
/// while hidden (a hidden ship's engines cast no light).
#[derive(Component, Debug, Clone, Copy)]
#[require(Transform, Visibility)]
pub struct LightPool {
    pub radius: f32,
    /// 1 is as bright as a ship light's pool. 0 casts nothing.
    pub brightness: f32,
    /// Its colour, on the scale of `SIM_LIGHT_COLOR`.
    pub color: LinearRgba,
}

/// The textures of the lighting pass. Only `star_light` and `source_light` are meant to be
/// sampled by materials.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct LightFieldTextures {
    /// Half-height of the occluder covering each texel (0 = open space). Field-local.
    heights: Handle<Image>,
    /// Jump-flood ping-pong: nearest hull-edge texel for each texel. Field-local.
    edge_seeds: [Handle<Image>; 2],
    /// The star's light reaching each texel, addressed toroidally by world position, one
    /// layer per field: r = hard (the sim's test), g = soft (averaged over the dust depths),
    /// b = star ceiling (the lowest height the star reaches there).
    pub star_light: Handle<Image>,
    /// The light sources' light reaching each texel, in colour (rgb), addressed like
    /// `star_light`.
    pub source_light: Handle<Image>,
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
            star_light: texture(TextureFormat::Rgba16Float, MAX_VIEWS),
            source_light: texture(TextureFormat::Rgba16Float, MAX_VIEWS),
        }
    }
}

/// Everything the lighting pass needs to know about the current frame.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(crate) struct LightFieldFrame {
    /// World texel of each field's lower-left texel: one field per view, in the order of
    /// the light texture's layers. None without a camera.
    field_origins: Vec<IVec2>,
    /// Shared by all fields, but for `origin_texel`, which each field sets to its own.
    uniform: LightFieldUniform,
    occluders: Vec<GpuOccluder>,
    /// Hull vertices of all `occluders`, in world space, counter-clockwise.
    vertices: Vec<Vec2>,
    /// Where the light sources are, for materials, in the uniform's order.
    light_source_spots: LightSourceSpots,
}

impl LightFieldFrame {
    /// The layer of the light texture whose field is centred nearest `point`: the one to
    /// read the light at `point` from.
    pub(crate) fn layer_nearest(&self, point: Vec2) -> u32 {
        self.field_centers()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.distance_squared(point).total_cmp(&b.distance_squared(point)))
            .map_or(0, |(layer, _)| layer as u32)
    }

    /// World position of each field's centre, in layer order.
    fn field_centers(&self) -> impl Iterator<Item = Vec2> + '_ {
        self.field_origins
            .iter()
            .map(|origin| (*origin + IVec2::splat(FIELD_TEXELS as i32 / 2)).as_vec2() * TEXEL_SIZE)
    }
}

/// Per light source, for lit materials: xy = position. The light texture says how much
/// light arrives, not from where, so surfaces use these to shade by which way they face
/// the lights.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct LightSourceSpots(pub [Vec4; MAX_LIGHT_SOURCES]);

impl Default for LightSourceSpots {
    fn default() -> Self {
        Self([Vec4::ZERO; MAX_LIGHT_SOURCES])
    }
}

#[derive(ShaderType, Clone)]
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
    /// Per light: rgb = colour.
    light_source_colors: [Vec4; MAX_LIGHT_SOURCES],
}

// Arrays this long have no derived `Default`.
impl Default for LightFieldUniform {
    fn default() -> Self {
        Self {
            origin_texel: IVec2::ZERO,
            texel_size: TEXEL_SIZE,
            occluder_count: 0,
            star_direction: Vec2::X,
            tan_elevation: 0.0,
            max_half_height: 0.0,
            light_source_count: 0,
            light_source_poses: [Vec4::ZERO; MAX_LIGHT_SOURCES],
            light_source_shapes: [Vec4::ZERO; MAX_LIGHT_SOURCES],
            light_source_colors: [Vec4::ZERO; MAX_LIGHT_SOURCES],
        }
    }
}

/// One light source, as the light pass and the materials see it.
struct GpuLightSource {
    pose: Vec4,
    shape: Vec4,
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
    pools: Query<(&GlobalTransform, &LightPool, &InheritedVisibility)>,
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
    let shown = light_sources
        .iter()
        .filter(|(.., visibility)| **visibility != Visibility::Hidden)
        .map(|(transform, light, _)| {
            let direction = light.cone_direction;
            let position = transform.translation().truncate();
            GpuLightSource {
                pose: position.extend(direction.x).extend(direction.y),
                shape: Vec4::new(light.pool_radius, light.cone_range, light.cone_half_angle, 1.0),
                color: SIM_LIGHT_COLOR,
            }
        });
    let pools = pools
        .iter()
        .filter(|(_, pool, visibility)| visibility.get() && pool.brightness > 0.0)
        .map(|(transform, pool, _)| GpuLightSource {
            pose: transform.translation().truncate().extend(0.0).extend(0.0),
            shape: Vec4::new(pool.radius, 0.0, 0.0, pool.brightness),
            color: pool.color,
        });
    let mut light_source_poses = [Vec4::ZERO; MAX_LIGHT_SOURCES];
    let mut light_source_shapes = [Vec4::ZERO; MAX_LIGHT_SOURCES];
    let mut light_source_colors = [Vec4::ZERO; MAX_LIGHT_SOURCES];
    let mut spots = LightSourceSpots::default();
    let mut light_source_count = 0;
    for (index, light) in shown.chain(pools).take(MAX_LIGHT_SOURCES).enumerate() {
        light_source_poses[index] = light.pose;
        light_source_shapes[index] = light.shape;
        light_source_colors[index] = light.color.to_vec4();
        spots.0[index] = light.pose.truncate().truncate().extend(0.0).extend(0.0);
        light_source_count += 1;
    }
    frame.light_source_spots = spots;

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
        light_source_colors,
    };
}
