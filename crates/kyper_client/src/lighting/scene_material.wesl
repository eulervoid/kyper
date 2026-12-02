// `SceneMaterial`: Bevy's `StandardMaterial`, lit by Bevy's lights (the star and its
// shadow map), plus the game's rules (see `scene_material.rs`).
import bevy_pbr::render::{
    mesh_functions,
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
};
import super::visibility::{
    LightLayers, light_layer, fogged, drawn_clarity, glimpsed, dithered_out,
};

/// `LightSourceSpots` in `scene_material.rs`: where one layer's light sources are.
struct LightSourceSpots {
    count: u32,
    // xy = position.
    spots: array<vec4<f32>, 48>,
}

/// `SceneParams` in `scene_material.rs`. `scene_prepass.wesl` reads only the first two.
struct SceneParams {
    glimpse: vec4<f32>,
    light_layers: LightLayers,
    sight_fog: u32,
    surface: u32,
    field_size: f32,
    light_source_spots: array<LightSourceSpots, 2>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: SceneParams;
// rgb = the light sources' light, in their colours (see `light_field.wesl`).
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var source_light: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(102) var light_sampler: sampler;
// r = 1 where the view's ship sees, 0 in sight shadow.
@group(constants::MATERIAL_BIND_GROUP) @binding(103) var sight: texture_2d_array<f32>;
// `RockTexture`: rgb = the gradient of the rock's detail height, a = the height.
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var rock_texture: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var rock_sampler: sampler;

/// `SightFog` in `scene_material.rs`.
const SIGHT_FOG_FOGGED: u32 = 0u;

/// `SceneSurface` in `scene_material.rs`.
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

/// Light sources are read just inside the surface: the light pass treats points inside a
/// rock as its top, which its own rock never blocks. Reading it outside made walls beside
/// and behind the light flicker between lit and blocked by their own rock. Facing is
/// handled by `light_source_facing` instead.
const LIGHT_SOURCE_INSET: f32 = 0.2;
/// Light sources shade as if a little above the plane (tan of the angle), so rock tops catch
/// some of the light, walls facing it most, and walls facing away none.
const LIGHT_SOURCE_LIFT: f32 = 0.6;
/// Within this distance (m) of a light, surfaces are lit regardless of facing: a ship's
/// own hull sits around its light.
const LIGHT_SOURCE_CORE: f32 = 2.0;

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
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let layer = light_layer(params.light_layers);
    // Glimpsed: transparent by dropping pixels, like the prepass does (`scene_prepass.wesl`).
    let clarity = drawn_clarity(in.instance_index, layer);
    if dithered_out(params.glimpse, clarity, in.position.xy) {
        discard;
    }

    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color,
    );
    var sky = vec3(0.0);
    @if(VERTEX_UVS_A && VERTEX_UVS_B)
    {
        if params.surface == SURFACE_ROCK {
            let rock = rock_surface(vec3(in.uv, in.uv_b.x), pbr_input.N, in.instance_index);
            pbr_input.N = rock.normal;
            pbr_input.material.base_color = vec4(pbr_input.material.base_color.rgb * rock.tint, pbr_input.material.base_color.a);
            sky = ROCK_SKY_LIGHT * (0.5 + 0.5 * rock.normal.z);
        }
    }
    let position = in.world_position.xy;
    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_pbr_lighting(pbr_input);
        // The lamps still come from the 2D light field (until they are Bevy lights): diffuse
        // light, shaded by which way the surface faces them. Rocks add their sky light.
        let normal = pbr_input.N;
        let sources = textureSample(
            source_light,
            light_sampler,
            (position - normal.xy * LIGHT_SOURCE_INSET) / params.field_size,
            layer,
        ).rgb;
        let diffuse = pbr_input.material.base_color.rgb * (1.0 - pbr_input.material.metallic);
        let facing = light_source_facing(position, normal, layer);
        out.color += vec4(diffuse * (sources * facing + sky), 0.0);
    } else {
        out.color = pbr_input.material.base_color;
    }
    // Things in the plane fog like the ground they are on; solid bodies are always visible.
    if params.sight_fog == SIGHT_FOG_FOGGED {
        let in_sight = textureSample(sight, light_sampler, position / params.field_size, layer).r;
        out.color = vec4(mix(fogged(out.color.rgb), out.color.rgb, in_sight), out.color.a);
    }
    out.color = vec4(glimpsed(params.glimpse, out.color.rgb, clarity), out.color.a);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
