//! Lighting (PLAN §7.4). The star is Bevy's sun with a soft shadow map (`star`), and
//! everything drawn in the world uses one material, `SceneMaterial`, which adds the game's
//! rules to Bevy's `StandardMaterial`. The lamps, the sight shadows and the star in the plane
//! for particles still come from a 2D ray-traced light field, until Bevy's lights replace it:
//!
//! Each frame, on the GPU (`pipeline`):
//! 1. Occluder hulls are drawn into an occluder map: which occluder covers each texel, and its
//!    half-height `h/2`.
//! 2. A distance field to the hull edges is built with the jump-flood algorithm.
//! 3. Each texel marches towards the star, stepping by the distance field. The ray rises
//!    at `tan(elevation)`, and the texel is in shadow where an occluder is above the ray. A
//!    few deeper start heights give soft, volume-like trails. Only particles and the glow
//!    materials read it; surfaces and fog clouds read the star's shadow map.
//! 4. Light sources (ship lights, sentry searchlights, and the client's own `LightPool`s:
//!    blast flashes, engines, projectiles) are marched in the plane, each a pool plus a cone
//!    in its own colour; any occluder blocks them.
//! 5. Each texel marches towards the view's ship in the plane: where an occluder is in the
//!    way, the ship can't see there, the sim's line-of-sight test. Materials draw those sight
//!    shadows as fog. The sim's sensor radius is not drawn: the shadows run on through it,
//!    and what the sensor reveals behind rocks is drawn fogged.
//! 6. Fog clouds (`kyper_sim::fog`) absorb light: the star's ray and each light source's
//!    are dimmed by the fog they cross, integrated in closed form per blob. Looks only: the
//!    sim's light and sight tests ignore fog.
//!
//! The result is four textures: `star_light`, `source_light`, `sight` and `cloud_shade`. The field is a square of
//! texels around the camera, snapped to whole texels. The textures are addressed toroidally (world texel modulo the field size), so materials
//! sample them by world XY alone and never need to know where the field currently is.
//!
//! Split-screen traces one field per view, around each camera, into its own layer of the
//! light texture. The occluders are collected once for all of them; each field gets the
//! light sources on its camera's render layers, the ones its view's player sees. The passes
//! reuse the height and distance-field textures one field after the other.
//! Materials sample the layer whose field centre is nearest the view drawing them.

use bevy::{
    asset::RenderAssetUsages,
    camera::visibility::RenderLayers,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    mesh::MeshTag,
    prelude::*,
    render::{
        RenderApp,
        extract_resource::ExtractResource,
        render_resource::{
            Extent3d, ShaderType, TextureDimension, TextureFormat, TextureUsages,
            TextureViewDescriptor, TextureViewDimension,
        },
    },
    transform::TransformSystems,
};
use kyper_sim::geometry::convex_hull;
use kyper_sim::prelude::*;
use kyper_sim::salvage::Derelict;
use kyper_sim::ship_stats::ModuleConfig;

use crate::camera::{FollowCamera, MAX_VIEWS, PlayerView};
use crate::glimpse::tag_clarity;
use crate::render::RevealAll;

mod fog_material;
mod materials;
mod noise_texture;
mod pipeline;
mod rock_texture;
mod scene_material;
mod star;

pub use fog_material::{FOG_BOTTOM, FOG_TOP, FogMaterial, FogNoise};
pub use materials::GlowMaterial;
pub use rock_texture::RockTexture;
pub use scene_material::{
    SceneMaterial, SightFog, additive_glow, rock_scene_material, scene_material,
};
pub use star::StarLooks;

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
/// The star's light: the sun's colour and brightness (`star`), and what fog clouds, smoke and
/// blast dust take where it reaches. (Glow materials pick their own glow per material.)
pub const STAR_COLOR: Vec3 = Vec3::new(1.9, 1.8, 1.65);
/// Light from everywhere: faint starlight scattered back by the dust.
pub const AMBIENT_COLOR: Vec3 = Vec3::new(0.02, 0.022, 0.03);

pub fn plugin(app: &mut App) {
    app.init_resource::<LightFieldTextures>()
        .init_resource::<LightFieldFrame>()
        .init_resource::<RockTexture>()
        .add_observer(asteroid_occluder)
        .add_observer(derelict_occluder)
        .add_plugins((
            materials::plugin,
            scene_material::plugin,
            fog_material::plugin,
            star::plugin,
        ))
        .add_systems(
            PostUpdate,
            update_light_field_frame.after(TransformSystems::Propagate),
        );
    if app.get_sub_app(RenderApp).is_some() {
        pipeline::build(app);
    }
}

/// A vertical prism the light field traces for a solid body: its outline from above and
/// its height, centred on the plane. The sim plays on the body's slices
/// (`kyper_sim::slice`), derived from its mesh; until Bevy's 3D pipeline replaces the light
/// field (PLAN §7.4), the field still draws prisms, so its shadows only roughly follow the
/// sim's star footprints.
#[derive(Component, Debug, Clone)]
pub struct Occluder {
    /// Convex outline in local space, counter-clockwise.
    vertices: Vec<Vec2>,
    height: f32,
}

fn asteroid_occluder(
    insert: On<Insert<AsteroidShape>>,
    shapes: Query<&AsteroidShape>,
    mut commands: Commands,
) {
    if let Ok(shape) = shapes.get(insert.entity) {
        commands.entity(insert.entity).insert(Occluder {
            vertices: shape.vertices.clone(),
            height: shape.height,
        });
    }
}

fn derelict_occluder(
    insert: On<Insert<Derelict>>,
    derelicts: Query<&Derelict>,
    modules: Res<ModuleConfig>,
    mut commands: Commands,
) {
    if let Ok(derelict) = derelicts.get(insert.entity) {
        commands.entity(insert.entity).insert(Occluder {
            vertices: convex_hull(&derelict.kind.outline(&modules)),
            height: derelict.kind.height(),
        });
    }
}

/// A pool of coloured light that only the client draws: an explosion's flash, an engine's
/// glow, a projectile's. Lights the scene like a sim `LightSource` pool, but the sim knows
/// nothing of it, so it never reveals anyone; and like everything drawn, it is left out
/// while hidden, and out of the fields of the views that don't draw it (a ship's engines
/// cast no light for a player who can't see the ship).
#[derive(Component, Debug, Clone, Copy)]
#[require(Transform, Visibility)]
pub struct LightPool {
    pub radius: f32,
    /// 1 is as bright as a ship light's pool. 0 casts nothing.
    pub brightness: f32,
    /// Its colour, on the scale of `SIM_LIGHT_COLOR`.
    pub color: LinearRgba,
}

impl LightPool {
    /// The point light it shines as (`kyper_sim::Lamp::pool`).
    pub fn lamp(&self) -> Lamp {
        Lamp::pool(self.radius, self.brightness)
    }
}

/// The textures of the lighting pass. Only `star_light` and `source_light` are meant to be
/// sampled by materials.
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct LightFieldTextures {
    /// The topmost occluder covering each texel: r = its half-height, g = its index in the
    /// frame's occluders (0 and -1 in open space). Field-local.
    occluder_map: Handle<Image>,
    /// Jump-flood ping-pong: nearest hull-edge texel for each texel. Field-local.
    edge_seeds: [Handle<Image>; 2],
    /// The star's light reaching each texel in the plane, addressed toroidally by world
    /// position, one layer per field: r = hard (the sim's test, on the prisms), g = soft
    /// (averaged over the dust depths). Only for what can't read Bevy's star shadow map yet:
    /// particles and the glow materials (see `star_light` in `light_field.wesl`).
    pub star_light: Handle<Image>,
    /// The light sources' light reaching each texel, in colour (rgb), addressed like
    /// `star_light`.
    pub source_light: Handle<Image>,
    /// Whether the view's ship sees each texel, addressed like `star_light`: r = 1 in sight,
    /// 0 in sight shadow. 1 everywhere without a ship to see from. (Rgba8 because that is
    /// the smallest format every backend can write from a compute shader.)
    pub sight: Handle<Image>,
    /// How much of the star's light the fog clouds let through to each texel, addressed
    /// like `star_light`: r = the share (0..1) left after the fog the star's ray crosses
    /// on its way up through the fog's layer. 1 outside clouds. (Rgba16Float: in 8 bits the
    /// share's steps showed as bands following a cloud's outline in its darker parts.)
    pub cloud_shade: Handle<Image>,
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
                dimension: Some(if layers > 1 {
                    TextureViewDimension::D2Array
                } else {
                    TextureViewDimension::D2
                }),
                ..default()
            });
            images.add(image)
        };
        Self {
            occluder_map: texture(TextureFormat::Rg32Float, 1),
            edge_seeds: [
                texture(TextureFormat::Rg32Float, 1),
                texture(TextureFormat::Rg32Float, 1),
            ],
            star_light: texture(TextureFormat::Rgba16Float, MAX_VIEWS),
            source_light: texture(TextureFormat::Rgba16Float, MAX_VIEWS),
            sight: texture(TextureFormat::Rgba8Unorm, MAX_VIEWS),
            cloud_shade: texture(TextureFormat::Rgba16Float, MAX_VIEWS),
        }
    }
}

/// Everything the lighting pass needs to know about the current frame.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(crate) struct LightFieldFrame {
    /// One field per view, in the order of the light texture's layers: where it lies and
    /// the light sources its view's player sees. None without a camera.
    fields: Vec<LightFieldUniform>,
    occluders: Vec<GpuOccluder>,
    /// Hull vertices of all `occluders`, in world space, counter-clockwise.
    vertices: Vec<Vec2>,
    /// The blobs of the fog clouds that can shade a field: xy = centre, z = radius,
    /// w = density.
    fog_blobs: Vec<Vec4>,
}

impl LightFieldFrame {
    /// The layer of the light texture whose field is centred nearest `point`: the one to
    /// read the light at `point` from.
    pub(crate) fn layer_nearest(&self, point: Vec2) -> u32 {
        self.field_centers()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                a.distance_squared(point)
                    .total_cmp(&b.distance_squared(point))
            })
            .map_or(0, |(layer, _)| layer as u32)
    }

    /// World position of each field's centre, in layer order.
    fn field_centers(&self) -> impl Iterator<Item = Vec2> + '_ {
        self.fields.iter().map(|field| {
            (field.origin_texel + IVec2::splat(FIELD_TEXELS as i32 / 2)).as_vec2() * TEXEL_SIZE
        })
    }

    /// Unit vector towards the star, in 3D (the same for every field). Straight up without
    /// a field.
    pub(super) fn star_direction(&self) -> Vec3 {
        self.fields.first().map_or(Vec3::Z, |field| {
            field.star_direction.extend(field.tan_elevation).normalize()
        })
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
    /// Where the view's ship sees from, if `sight_from_ship` is 1.
    sight_origin: Vec2,
    /// 1: the field's sight shadows are traced from `sight_origin`; 0: no fog (no ship to
    /// see from, or everything revealed).
    sight_from_ship: u32,
    /// Height (m) of the layer the fog clouds fill: the star's ray crosses fog until it
    /// rises above it.
    fog_top: f32,
    /// Per light: xy = position, zw = cone direction.
    light_source_poses: [Vec4; MAX_LIGHT_SOURCES],
    /// Per light, its pool (`kyper_sim::Lamp`): x = height, y = intensity, z = range
    /// (intensity 0: none).
    light_source_pools: [Vec4; MAX_LIGHT_SOURCES],
    /// Per light, its cone (`kyper_sim::ConeLamp`): x = height, y = intensity, z = range,
    /// w = cos of its outer angle; and the cos of its inner angle in `light_source_colors`'
    /// alpha (intensity 0: none).
    light_source_cones: [Vec4; MAX_LIGHT_SOURCES],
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
            sight_origin: Vec2::ZERO,
            sight_from_ship: 0,
            fog_top: FOG_TOP - FOG_BOTTOM,
            light_source_poses: [Vec4::ZERO; MAX_LIGHT_SOURCES],
            light_source_pools: [Vec4::ZERO; MAX_LIGHT_SOURCES],
            light_source_cones: [Vec4::ZERO; MAX_LIGHT_SOURCES],
            light_source_colors: [Vec4::ZERO; MAX_LIGHT_SOURCES],
        }
    }
}

/// One light source, as the light pass and the materials see it.
struct GpuLightSource {
    pose: Vec4,
    pool: Vec4,
    cone: Vec4,
    /// rgb = colour, a = the cos of the cone's inner angle.
    color: Vec4,
}

impl GpuLightSource {
    fn new(position: Vec2, pool: Option<Lamp>, cone: Option<ConeLamp>, color: LinearRgba) -> Self {
        let direction = cone.map_or(Vec2::X, |cone| cone.direction);
        let pool = pool.map_or(Vec4::ZERO, |pool| {
            Vec4::new(pool.height, pool.intensity, pool.range, 0.0)
        });
        let (cone, cos_inner) = cone.map_or((Vec4::ZERO, 1.0), |cone| {
            let lamp = cone.lamp;
            let shape = Vec4::new(
                lamp.height,
                lamp.intensity,
                lamp.range,
                cone.outer_angle.cos(),
            );
            (shape, cone.inner_angle.cos())
        });
        Self {
            pose: position.extend(direction.x).extend(direction.y),
            pool,
            cone,
            color: color.to_vec3().extend(cos_inner),
        }
    }
}

#[derive(ShaderType, Clone, Copy)]
struct GpuOccluder {
    bounds_min: Vec2,
    bounds_max: Vec2,
    half_height: f32,
    first_vertex: u32,
    vertex_count: u32,
}

/// Follow the cameras, and collect the occluders and light sources the fields cover and
/// the ships the views see from. Uses the interpolated transforms, so shadows stay glued to
/// the meshes.
fn update_light_field_frame(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    reveal: Res<RevealAll>,
    cameras: Query<
        (
            &Camera,
            &GlobalTransform,
            Option<&RenderLayers>,
            Option<&PlayerView>,
        ),
        With<FollowCamera>,
    >,
    ships: Query<&GlobalTransform, (With<Ship>, Without<ShipInactive>)>,
    occluders: Query<(&GlobalTransform, &Occluder)>,
    clouds: Query<&FogCloud>,
    light_sources: Query<(
        &GlobalTransform,
        &LightSource,
        &Visibility,
        Option<&RenderLayers>,
        Option<&MeshTag>,
    )>,
    pools: Query<(
        &GlobalTransform,
        &LightPool,
        &InheritedVisibility,
        Option<&RenderLayers>,
        Option<&MeshTag>,
    )>,
    mut frame: ResMut<LightFieldFrame>,
) {
    let frame = &mut *frame;
    let mut cameras: Vec<_> = cameras
        .iter()
        .filter(|(camera, ..)| camera.is_active)
        .collect();
    cameras.sort_by_key(|(camera, ..)| camera.order);
    cameras.truncate(MAX_VIEWS);
    let field_origins: Vec<IVec2> = cameras
        .iter()
        .map(|(_, transform, ..)| {
            let center_texel = (transform.translation().truncate() / TEXEL_SIZE)
                .floor()
                .as_ivec2();
            center_texel - IVec2::splat(FIELD_TEXELS as i32 / 2)
        })
        .collect();
    let field_bounds: Vec<(Vec2, Vec2)> = field_origins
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
        frame.vertices.extend(
            occluder
                .vertices
                .iter()
                .map(|v| transform.transform_point(v.extend(0.0)).truncate()),
        );
        let hull = &frame.vertices[first_vertex..];
        let bounds_min = hull.iter().copied().fold(Vec2::MAX, Vec2::min);
        let bounds_max = hull.iter().copied().fold(Vec2::MIN, Vec2::max);
        let in_a_field = field_bounds.iter().any(|(field_min, field_max)| {
            bounds_max.cmpge(*field_min).all() && bounds_min.cmple(*field_max).all()
        });
        if !in_a_field {
            frame.vertices.truncate(first_vertex);
            continue;
        }
        frame.occluders.push(GpuOccluder {
            bounds_min,
            bounds_max,
            half_height: occluder.height * 0.5,
            first_vertex: first_vertex as u32,
            vertex_count: hull.len() as u32,
        });
    }

    // A cloud shades a field if it lies in it, or near enough for the star's ray from the
    // field to cross it before it rises above the fog.
    let tan_elevation = config.star_elevation.tan().max(1e-3);
    let star_reach = (FOG_TOP - FOG_BOTTOM) / tan_elevation;
    frame.fog_blobs.clear();
    for cloud in &clouds {
        let bounds = cloud.bounds();
        let near_a_field = field_bounds.iter().any(|(field_min, field_max)| {
            let field = Rect::from_corners(*field_min, *field_max).inflate(star_reach);
            !field.intersect(bounds).is_empty()
        });
        if near_a_field {
            frame.fog_blobs.extend(
                cloud
                    .blobs()
                    .iter()
                    .map(|blob| blob.center.extend(blob.radius).extend(blob.density)),
            );
        }
    }

    // A field only gets the lights its camera draws: those of things its view's player
    // sees, as bright as clearly as it draws them (their `MeshTag`, `crate::glimpse`). A
    // glow must not reveal them.
    let default_layers = RenderLayers::default();
    let shown = light_sources
        .iter()
        .filter(|(_, _, visibility, ..)| **visibility != Visibility::Hidden)
        .map(|(transform, light, _, layers, tag)| {
            let position = transform.translation().truncate();
            let source = GpuLightSource::new(position, light.pool(), light.cone(), SIM_LIGHT_COLOR);
            (source, layers.unwrap_or(&default_layers), tag)
        });
    let pools = pools
        .iter()
        .filter(|(_, pool, visibility, ..)| visibility.get() && pool.brightness > 0.0)
        .map(|(transform, pool, _, layers, tag)| {
            let position = transform.translation().truncate();
            let source = GpuLightSource::new(position, Some(pool.lamp()), None, pool.color);
            (source, layers.unwrap_or(&default_layers), tag)
        });
    let light_sources: Vec<_> = shown.chain(pools).collect();

    let shared = LightFieldUniform {
        origin_texel: IVec2::ZERO,
        texel_size: TEXEL_SIZE,
        occluder_count: frame.occluders.len() as u32,
        star_direction: config.star_direction(*tick),
        tan_elevation: config.star_elevation.tan(),
        max_half_height: AsteroidShape::MAX_HEIGHT * 0.5,
        ..default()
    };
    frame.fields.clear();
    for (field_index, ((_, _, camera_layers, view), origin_texel)) in
        cameras.iter().zip(field_origins).enumerate()
    {
        let view_index = view.map_or(field_index, |view| view.index);
        let camera_layers = camera_layers.unwrap_or(&default_layers);
        let mut field = LightFieldUniform {
            origin_texel,
            ..shared.clone()
        };
        // Fog only from an active ship, and none while everything is revealed.
        let sight_origin = view
            .and_then(|view| ships.get(view.ship).ok())
            .filter(|_| !reveal.0);
        if let Some(ship) = sight_origin {
            field.sight_origin = ship.translation().truncate();
            field.sight_from_ship = 1;
        }
        let drawn = light_sources
            .iter()
            .filter(|(_, layers, _)| camera_layers.intersects(layers));
        for (index, (light, _, tag)) in drawn.take(MAX_LIGHT_SOURCES).enumerate() {
            let clarity = tag_clarity(*tag, view_index);
            field.light_source_poses[index] = light.pose;
            field.light_source_pools[index] = light.pool * Vec4::new(1.0, clarity, 1.0, 1.0);
            field.light_source_cones[index] = light.cone * Vec4::new(1.0, clarity, 1.0, 1.0);
            field.light_source_colors[index] = light.color;
            field.light_source_count += 1;
        }
        frame.fields.push(field);
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    fn view_camera(app: &mut App, index: usize) {
        view_camera_of(app, index, Entity::PLACEHOLDER);
    }

    fn view_camera_of(app: &mut App, index: usize, ship: Entity) {
        let view = PlayerView { index, ship };
        app.world_mut().spawn((
            Camera {
                order: index as isize,
                ..default()
            },
            GlobalTransform::default(),
            FollowCamera {
                height: 0.0,
                smoothing: 0.0,
            },
            view.render_layers(),
            view,
        ));
    }

    fn pool(app: &mut App, radius: f32, layers: Option<RenderLayers>) {
        let light = LightPool {
            radius,
            brightness: 1.0,
            color: LinearRgba::WHITE,
        };
        // Without the visibility systems, nothing computes it.
        let mut pool = app.world_mut().spawn((light, InheritedVisibility::VISIBLE));
        if let Some(layers) = layers {
            pool.insert(layers);
        }
    }

    /// The pool radii each field traced, in layer order, smallest first.
    fn traced_radii(app: &mut App) -> Vec<Vec<f32>> {
        app.world_mut()
            .run_system_once(update_light_field_frame)
            .unwrap();
        let frame = app.world().resource::<LightFieldFrame>();
        frame
            .fields
            .iter()
            .map(|field| {
                // A pool's range is 1.6 times its radius.
                let mut radii: Vec<f32> = field.light_source_pools
                    [..field.light_source_count as usize]
                    .iter()
                    .map(|pool| (pool.z / 1.6 * 1e3).round() / 1e3)
                    .collect();
                radii.sort_by(f32::total_cmp);
                radii
            })
            .collect()
    }

    #[test]
    fn each_field_traces_only_the_lights_its_view_draws() {
        let mut app = App::new();
        app.init_resource::<SimTick>()
            .init_resource::<LightConfig>()
            .init_resource::<RevealAll>()
            .init_resource::<LightFieldFrame>();
        view_camera(&mut app, 0);
        view_camera(&mut app, 1);
        pool(&mut app, 1.0, None);
        pool(
            &mut app,
            2.0,
            Some(RenderLayers::layer(PlayerView::own_layer(0))),
        );
        pool(
            &mut app,
            3.0,
            Some(RenderLayers::layer(PlayerView::own_layer(1))),
        );
        pool(&mut app, 4.0, Some(RenderLayers::none()));
        assert_eq!(traced_radii(&mut app), vec![vec![1.0, 2.0], vec![1.0, 3.0]]);
    }

    /// Where each field traces sight shadows from, in layer order.
    fn sight_origins(app: &mut App) -> Vec<Option<Vec2>> {
        app.world_mut()
            .run_system_once(update_light_field_frame)
            .unwrap();
        let frame = app.world().resource::<LightFieldFrame>();
        frame
            .fields
            .iter()
            .map(|field| (field.sight_from_ship == 1).then_some(field.sight_origin))
            .collect()
    }

    #[test]
    fn each_field_traces_sight_from_its_own_active_ship_unless_revealed() {
        let mut app = App::new();
        app.init_resource::<SimTick>()
            .init_resource::<LightConfig>()
            .init_resource::<RevealAll>()
            .init_resource::<LightFieldFrame>();
        let ship = |app: &mut App, x: f32| {
            app.world_mut()
                .spawn((
                    Ship,
                    GlobalTransform::from_translation(Vec3::new(x, 0.0, 0.0)),
                ))
                .id()
        };
        let (first, second) = (ship(&mut app, 1.0), ship(&mut app, 2.0));
        view_camera_of(&mut app, 0, first);
        view_camera_of(&mut app, 1, second);
        assert_eq!(
            sight_origins(&mut app),
            vec![Some(Vec2::X), Some(Vec2::new(2.0, 0.0))]
        );

        app.world_mut()
            .entity_mut(second)
            .insert(ShipInactive::Aboard);
        assert_eq!(sight_origins(&mut app), vec![Some(Vec2::X), None]);

        app.world_mut().resource_mut::<RevealAll>().0 = true;
        assert_eq!(sight_origins(&mut app), vec![None, None]);
    }

    #[test]
    fn fields_get_the_clouds_that_can_shade_them() {
        let mut app = App::new();
        app.init_resource::<SimTick>()
            .init_resource::<LightConfig>()
            .init_resource::<RevealAll>()
            .init_resource::<LightFieldFrame>();
        view_camera(&mut app, 0);
        let cloud = |app: &mut App, x: f32| {
            let blob = FogBlob {
                center: Vec2::new(x, 0.0),
                radius: 10.0,
                density: 1.0,
            };
            app.world_mut()
                .spawn(FogCloud::new(FogKind::Patch, vec![blob]));
        };
        let field_edge = FIELD_SIZE / 2.0;
        // In the field, just past its edge (the star's ray from the field can still cross
        // it), and far away.
        cloud(&mut app, 20.0);
        cloud(&mut app, field_edge + 20.0);
        cloud(&mut app, field_edge + 2000.0);
        app.world_mut()
            .run_system_once(update_light_field_frame)
            .unwrap();
        let mut centers: Vec<f32> = app
            .world()
            .resource::<LightFieldFrame>()
            .fog_blobs
            .iter()
            .map(|blob| blob.x)
            .collect();
        centers.sort_by(f32::total_cmp);
        assert_eq!(centers, vec![20.0, field_edge + 20.0]);
    }
}
