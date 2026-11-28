// Solid meshes lit by the light texture (see `lighting/mod.rs`).
import bevy_pbr::render::forward_io::VertexOutput;

struct LitParams {
    base_color: vec4<f32>,
    emissive: vec4<f32>,
    towards_star: vec3<f32>,
    field_size: f32,
    star_shadow: u32,
    ship_light_count: u32,
    ship_lights: array<vec4<f32>, 16>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: LitParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var light_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var light_sampler: sampler;

const AMBIENT: vec3<f32> = vec3(0.02, 0.022, 0.03);
const STAR_COLOR: vec3<f32> = vec3(1.9, 1.8, 1.65);
const SHIP_LIGHT_COLOR: vec3<f32> = vec3(1.1, 1.15, 1.25);
/// `StarShadow` in `materials.rs`.
const STAR_SHADOW_PLANE: u32 = 0u;
const STAR_SHADOW_SURFACE_HEIGHT: u32 = 1u;
/// With `STAR_SHADOW_PLANE`, side walls read the star just outside them.
const WALL_OFFSET: f32 = 0.2;
/// With `STAR_SHADOW_SURFACE_HEIGHT`, the shadow edge across a surface is this soft (m).
const STAR_CEILING_SOFTNESS: f32 = 0.15;
/// Ship light and the star ceiling are read just inside the surface: the light pass treats points inside
/// a rock as its top, which its own rock never blocks. Reading it outside made walls
/// beside and behind the light flicker between lit and blocked by their own rock (black
/// streaks along the bumps). Facing is handled by `ship_light_facing` instead.
const SHIP_LIGHT_INSET: f32 = 0.2;
/// Ship lights shade as if a little above the plane (tan of the angle), so rock tops catch
/// some of the light, walls facing it most, and walls facing away none.
const SHIP_LIGHT_LIFT: f32 = 0.6;
/// Within this distance (m) of a light, surfaces are lit regardless of facing: a ship's
/// own hull sits around its light.
const SHIP_LIGHT_CORE: f32 = 2.0;

/// How much a surface faces the ship lights (0..1): Lambert towards each light, weighted
/// by closeness, so the nearest light dominates.
fn ship_light_facing(position: vec2<f32>, normal: vec3<f32>) -> f32 {
    let full = inverseSqrt(1.0 + SHIP_LIGHT_LIFT * SHIP_LIGHT_LIFT);
    var facing = 0.0;
    var total_weight = 0.0;
    for (var i = 0u; i < params.ship_light_count; i++) {
        let offset = params.ship_lights[i].xy - position;
        let distance = length(offset);
        let towards = normalize(vec3(offset / max(distance, 1e-4), SHIP_LIGHT_LIFT));
        let lambert = saturate(max(dot(normal, towards), 0.0) / full);
        let weight = 1.0 / (1.0 + distance * distance);
        facing += weight * mix(1.0, lambert, smoothstep(0.0, SHIP_LIGHT_CORE, distance));
        total_weight += weight;
    }
    return select(1.0, facing / total_weight, total_weight > 0.0);
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let normal = normalize(mesh.world_normal);
    let position = mesh.world_position.xy;
    let outside = textureSample(light_texture, light_sampler, (position + normal.xy * WALL_OFFSET) / params.field_size);
    let inside = textureSample(light_texture, light_sampler, (position - normal.xy * SHIP_LIGHT_INSET) / params.field_size);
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
    let ship = inside.b * ship_light_facing(position, normal);
    let irradiance = AMBIENT + STAR_COLOR * star + SHIP_LIGHT_COLOR * ship;
    var base_color = params.base_color.rgb;
    // Meshes with vertex colours (asteroids) tint the material colour.
    @if(VERTEX_COLORS)
    base_color *= mesh.color.rgb;
    return vec4(base_color * irradiance + params.emissive.rgb, 1.0);
}
