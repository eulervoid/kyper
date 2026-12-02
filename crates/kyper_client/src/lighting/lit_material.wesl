// Solid meshes lit by the light textures (see `lighting/mod.rs`).
import bevy_pbr::render::forward_io::VertexOutput;
import bevy_pbr::render::mesh_view_bindings::view;
import bevy_pbr::render::mesh_functions;

/// `LightLayers` in `materials.rs`: where each layer of the light texture is centred.
struct LightLayers {
    centers: array<vec4<f32>, 2>,
    count: u32,
}

/// The layer of the light texture traced around the view drawing this: the one whose
/// field centre is nearest the view's camera. (The same in `glow_material.wesl`.)
fn light_layer(layers: LightLayers) -> i32 {
    let eye = view.world_position.xy;
    var nearest = 0;
    var nearest_distance = 1e30;
    for (var i = 0u; i < layers.count; i++) {
        let offset = layers.centers[i].xy - eye;
        let distance = dot(offset, offset);
        if distance < nearest_distance {
            nearest_distance = distance;
            nearest = i32(i);
        }
    }
    return nearest;
}


/// `LightSourceSpots` in `materials.rs`: where one layer's light sources are.
struct LightSourceSpots {
    count: u32,
    // xy = position.
    spots: array<vec4<f32>, 48>,
}

struct LitParams {
    // x = faint brightness, y = faint saturation, z = opaque clarity (`GlimpseLooks`).
    glimpse: vec4<f32>,
    light_layers: LightLayers,
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    ambient_color: vec3<f32>,
    star_color: vec3<f32>,
    towards_star: vec3<f32>,
    field_size: f32,
    star_shadow: u32,
    surface: u32,
    light_source_spots: array<LightSourceSpots, 2>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: LitParams;
// r = hard star, g = soft star, b = star ceiling times a, a = 1 where an occluder blocks the
// star at some height (see `star_light` in `light_field.wesl`).
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var star_light: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var light_sampler: sampler;
// rgb = the light sources' light, in their colours; a = the star ceiling's penumbra (half its
// width) times `star_light.a`.
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var source_light: texture_2d_array<f32>;
// r = 1 where the view's ship sees, 0 in sight shadow.
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var sight: texture_2d_array<f32>;
// r = the share of the star's light the fog clouds let through (see `light_field.wesl`).
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var cloud_shade: texture_2d_array<f32>;
// `RockTexture`: rgb = the gradient of the rock's detail height, a = the height.
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var rock_texture: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(7) var rock_sampler: sampler;

/// `StarShadow` in `materials.rs`.
const STAR_SHADOW_PLANE: u32 = 0u;
const STAR_SHADOW_SURFACE_HEIGHT: u32 = 1u;
/// With `STAR_SHADOW_PLANE`, side walls read the star just outside them.
const WALL_OFFSET: f32 = 0.2;
/// With `STAR_SHADOW_SURFACE_HEIGHT`, the shadow edge across a surface is at least this
/// soft (m); the star's penumbra widens it further from the caster.
const STAR_CEILING_SOFTNESS: f32 = 0.15;
/// Light sources and the star ceiling are read just inside the surface: the light pass treats points inside
/// a rock as its top, which its own rock never blocks. Reading it outside made walls
/// beside and behind the light flicker between lit and blocked by their own rock (black
/// streaks along the bumps). Facing is handled by `light_source_facing` instead.
const LIGHT_SOURCE_INSET: f32 = 0.2;
/// Light sources shade as if a little above the plane (tan of the angle), so rock tops catch
/// some of the light, walls facing it most, and walls facing away none.
const LIGHT_SOURCE_LIFT: f32 = 0.6;
/// Within this distance (m) of a light, surfaces are lit regardless of facing: a ship's
/// own hull sits around its light.
const LIGHT_SOURCE_CORE: f32 = 2.0;

/// `LitSurface` in `materials.rs`.
const SURFACE_PLAIN: u32 = 0u;
const SURFACE_ROCK: u32 = 1u;
/// The rock texture repeats every this many metres of source space.
const ROCK_PERIOD: f32 = 8.0;
/// How far the rock texture's grain tilts the normal, at its period and at the finer
/// scale it is read at again (`ROCK_FINE_SCALE` times smaller).
const ROCK_GRAIN: f32 = 0.35;
const ROCK_FINE_GRAIN: f32 = 0.2;
const ROCK_FINE_SCALE: f32 = 2.7;
/// Faint light from straight above on rocks only, so tops turned away from the low star
/// still show their shape (ships in star shadow stay dark).
const ROCK_SKY_LIGHT: vec3<f32> = vec3(0.055, 0.062, 0.08);

/// A rock's surface at `source` (source-space position, m): its shading normal tilted by
/// the grain, and how its colour varies (pits and cracks darker, broad patches a little
/// warmer or cooler).
struct RockSurface {
    normal: vec3<f32>,
    tint: vec3<f32>,
}

fn rock_surface(source: vec3<f32>, normal: vec3<f32>, instance_index: u32) -> RockSurface {
    let coarse = textureSample(rock_texture, rock_sampler, source / ROCK_PERIOD);
    let fine = textureSample(rock_texture, rock_sampler, source * ROCK_FINE_SCALE / ROCK_PERIOD + 0.37);
    let broad = textureSample(rock_texture, rock_sampler, source / (ROCK_PERIOD * 5.0) + 0.61).a;
    let gradient = (coarse.rgb * 2.0 - 1.0) * ROCK_GRAIN + (fine.rgb * 2.0 - 1.0) * ROCK_FINE_GRAIN;
    // Source space turns with the rock (its squash is left out: the grain is a look).
    let world_gradient = (mesh_functions::get_world_from_local(instance_index) * vec4(gradient, 0.0)).xyz;
    let along_surface = world_gradient - dot(world_gradient, normal) * normal;
    var surface: RockSurface;
    surface.normal = normalize(normal - along_surface);
    let height = coarse.a * 0.65 + fine.a * 0.35;
    let pits = mix(0.35, 1.0, smoothstep(0.12, 0.5, height));
    let warmth = smoothstep(0.3, 0.7, broad);
    surface.tint = pits * mix(vec3(0.9, 0.92, 0.96), vec3(1.07, 1.02, 0.96), warmth);
    return surface;
}

/// Sight shadows (fog) keep this share of a colour's brightness and of its saturation.
/// (The same in `glow_material.wesl`.)
const FOG_BRIGHTNESS: f32 = 0.35;
const FOG_SATURATION: f32 = 0.2;

/// How `color` looks in sight shadow: darker and nearly grey.
fn fogged(color: vec3<f32>) -> vec3<f32> {
    let grey = vec3(dot(color, vec3(0.2126, 0.7152, 0.0722)));
    return mix(grey, color, FOG_SATURATION) * FOG_BRIGHTNESS;
}

/// How clearly the view drawing this draws the thing it belongs to (0..1): its byte of the
/// mesh's tag (`DrawnClarity::mesh_tag` in `glimpse.rs`) says how faint it is. The view is
/// the light layer's: one field per view, in view order. Untagged meshes are clear.
/// (The same in `lit_material.wesl`, `lit_prepass.wesl` and `glow_material.wesl`.)
fn drawn_clarity(instance_index: u32, layer: i32) -> f32 {
    let faint = (mesh_functions::get_tag(instance_index) >> (8u * u32(layer))) & 0xffu;
    return 1.0 - f32(faint) / 255.0;
}

/// How opaque a thing drawn at `clarity` is (`GlimpseLooks::opacity`).
fn glimpse_opacity(glimpse: vec4<f32>, clarity: f32) -> f32 {
    return saturate(clarity / glimpse.z);
}

/// How `color` looks on a thing drawn at `clarity`: darker and greyer the fainter it is.
fn glimpsed(glimpse: vec4<f32>, color: vec3<f32>, clarity: f32) -> vec3<f32> {
    let grey = vec3(dot(color, vec3(0.2126, 0.7152, 0.0722)));
    let saturation = mix(glimpse.y, 1.0, clarity);
    return mix(grey, color, saturation) * mix(glimpse.x, 1.0, clarity);
}

/// A threshold in 0..1 per pixel (interleaved gradient noise): a thing at opacity `o` keeps
/// the pixels whose threshold is below `o`, an even scatter of that share.
fn dither_threshold(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715))));
}

/// How much a surface faces the light sources (0..1): Lambert towards each light, weighted
/// by closeness, so the nearest light dominates.
fn light_source_facing(position: vec2<f32>, normal: vec3<f32>, layer: i32) -> f32 {
    let full = inverseSqrt(1.0 + LIGHT_SOURCE_LIFT * LIGHT_SOURCE_LIFT);
    var facing = 0.0;
    var total_weight = 0.0;
    for (var i = 0u; i < params.light_source_spots[layer].count; i++) {
        let offset = params.light_source_spots[layer].spots[i].xy - position;
        let distance = length(offset);
        let towards = normalize(vec3(offset / max(distance, 1e-4), LIGHT_SOURCE_LIFT));
        let lambert = saturate(max(dot(normal, towards), 0.0) / full);
        let weight = 1.0 / (1.0 + distance * distance);
        facing += weight * mix(1.0, lambert, smoothstep(0.0, LIGHT_SOURCE_CORE, distance));
        total_weight += weight;
    }
    return select(1.0, facing / total_weight, total_weight > 0.0);
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let normal = normalize(mesh.world_normal);
    let position = mesh.world_position.xy;
    let layer = light_layer(params.light_layers);
    let in_sight = textureSample(sight, light_sampler, position / params.field_size, layer).r;
    let outside = textureSample(star_light, light_sampler, (position + normal.xy * WALL_OFFSET) / params.field_size, layer);
    let inside_uv = (position - normal.xy * LIGHT_SOURCE_INSET) / params.field_size;
    let inside_sources = textureSample(source_light, light_sampler, inside_uv, layer);
    var star_reaches = outside.r;
    if params.star_shadow == STAR_SHADOW_SURFACE_HEIGHT {
        // The share of nearby texels whose star ray an occluder blocks, and their ceiling.
        let inside = textureSample(star_light, light_sampler, inside_uv, layer);
        let blocked = inside.a;
        let ceiling = inside.b / max(blocked, 1e-4);
        let softness = STAR_CEILING_SOFTNESS + inside_sources.a / max(blocked, 1e-4);
        let below_ceiling = 1.0 - smoothstep(ceiling - softness, ceiling + softness, mesh.world_position.z);
        star_reaches = 1.0 - blocked * below_ceiling;
    }
    // Fog clouds between the surface and the star dim it.
    star_reaches *= textureSample(cloud_shade, light_sampler, inside_uv, layer).r;
    var shading_normal = normal;
    var base_color = params.base_color.rgb;
    var sky = vec3(0.0);
    @if(VERTEX_UVS_A && VERTEX_UVS_B)
    {
        if params.surface == SURFACE_ROCK {
            let rock = rock_surface(vec3(mesh.uv, mesh.uv_b.x), normal, mesh.instance_index);
            shading_normal = rock.normal;
            base_color *= rock.tint;
            sky = ROCK_SKY_LIGHT * (0.5 + 0.5 * shading_normal.z);
        }
    }
    let star = star_reaches * max(dot(shading_normal, params.towards_star), 0.0);
    let sources = inside_sources.rgb * light_source_facing(position, shading_normal, layer);
    let irradiance = params.ambient_color + sky + params.star_color * star + sources;
    // Meshes with vertex colours (asteroids) tint the material colour.
    @if(VERTEX_COLORS)
    base_color *= mesh.color.rgb;
    var color = base_color * irradiance + params.emissive.rgb;
    // Things in the plane fog like the ground they are on; occluder surfaces are always
    // visible.
    if params.star_shadow == STAR_SHADOW_PLANE {
        color = mix(fogged(color), color, in_sight);
        // Glimpsed: fainter, and transparent by dropping pixels (`AlphaMode::Mask`), like
        // the depth prepass does.
        let clarity = drawn_clarity(mesh.instance_index, layer);
        if glimpse_opacity(params.glimpse, clarity) <= dither_threshold(mesh.position.xy) {
            discard;
        }
        color = glimpsed(params.glimpse, color, clarity);
    }
    return vec4(color, 1.0);
}
