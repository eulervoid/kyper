// Solid meshes lit by the light texture (see `lighting/mod.rs`).
import bevy_pbr::render::forward_io::VertexOutput;
import bevy_pbr::render::mesh_view_bindings::view;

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


struct LitParams {
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    towards_star: vec3<f32>,
    field_size: f32,
    star_shadow: u32,
    light_source_count: u32,
    // xy = position, z = reach, w = brightness.
    light_source_spots: array<vec4<f32>, 24>,
    light_source_colors: array<vec4<f32>, 24>,
    light_layers: LightLayers,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: LitParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var light_texture: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var light_sampler: sampler;

const AMBIENT: vec3<f32> = vec3(0.02, 0.022, 0.03);
const STAR_COLOR: vec3<f32> = vec3(1.9, 1.8, 1.65);
const LIGHT_SOURCE_COLOR: vec3<f32> = vec3(1.1, 1.15, 1.25);
/// `StarShadow` in `materials.rs`.
const STAR_SHADOW_PLANE: u32 = 0u;
const STAR_SHADOW_SURFACE_HEIGHT: u32 = 1u;
/// With `STAR_SHADOW_PLANE`, side walls read the star just outside them.
const WALL_OFFSET: f32 = 0.2;
/// With `STAR_SHADOW_SURFACE_HEIGHT`, the shadow edge across a surface is this soft (m).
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

/// How much a surface faces the light sources (0..1): Lambert towards each light, weighted
/// by closeness, so the nearest light dominates.
fn light_source_facing(position: vec2<f32>, normal: vec3<f32>) -> f32 {
    let full = inverseSqrt(1.0 + LIGHT_SOURCE_LIFT * LIGHT_SOURCE_LIFT);
    var facing = 0.0;
    var total_weight = 0.0;
    for (var i = 0u; i < params.light_source_count; i++) {
        let offset = params.light_source_spots[i].xy - position;
        let distance = length(offset);
        let towards = normalize(vec3(offset / max(distance, 1e-4), LIGHT_SOURCE_LIFT));
        let lambert = saturate(max(dot(normal, towards), 0.0) / full);
        let weight = 1.0 / (1.0 + distance * distance);
        facing += weight * mix(1.0, lambert, smoothstep(0.0, LIGHT_SOURCE_CORE, distance));
        total_weight += weight;
    }
    return select(1.0, facing / total_weight, total_weight > 0.0);
}

/// The colour of the light-source light at `position`: the lights' tints, weighted by
/// brightness and closeness. The light texture only says how much light arrives, not from
/// which light. Same in `lit_material.wesl` and `glow_material.wesl`.
fn light_source_tint(position: vec2<f32>) -> vec3<f32> {
    var tint = vec3(0.0);
    var total_weight = 0.0;
    for (var i = 0u; i < params.light_source_count; i++) {
        let spot = params.light_source_spots[i];
        let closeness = length(position - spot.xy) / max(spot.z, 1e-3);
        let weight = spot.w / (1.0 + closeness * closeness);
        tint += weight * params.light_source_colors[i].rgb;
        total_weight += weight;
    }
    return select(vec3(1.0), tint / total_weight, total_weight > 1e-6);
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let normal = normalize(mesh.world_normal);
    let position = mesh.world_position.xy;
    let layer = light_layer(params.light_layers);
    let outside = textureSample(light_texture, light_sampler, (position + normal.xy * WALL_OFFSET) / params.field_size, layer);
    let inside = textureSample(light_texture, light_sampler, (position - normal.xy * LIGHT_SOURCE_INSET) / params.field_size, layer);
    var star_reaches = outside.r;
    if params.star_shadow == STAR_SHADOW_SURFACE_HEIGHT {
        let ceiling = inside.a;
        star_reaches = smoothstep(
            ceiling - STAR_CEILING_SOFTNESS,
            ceiling + STAR_CEILING_SOFTNESS,
            mesh.world_position.z,
        );
    }
    let star = star_reaches * max(dot(normal, params.towards_star), 0.0);
    let sources = inside.b * light_source_facing(position, normal) * light_source_tint(position);
    let irradiance = AMBIENT + STAR_COLOR * star + LIGHT_SOURCE_COLOR * sources;
    var base_color = params.base_color.rgb;
    // Meshes with vertex colours (asteroids) tint the material colour.
    @if(VERTEX_COLORS)
    base_color *= mesh.color.rgb;
    return vec4(base_color * irradiance + params.emissive.rgb, 1.0);
}
