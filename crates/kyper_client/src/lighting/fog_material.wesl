// Fog clouds: a volume marched through the layer of space above the plane (see
// `fog_material.rs`).
import bevy_pbr::{
    render::{
        forward_io::VertexOutput,
        mesh_view_bindings::{globals, view},
        view_transformations::{frag_coord_to_ndc, position_ndc_to_world},
    },
    prepass::utils::prepass_depth,
};

/// `LightLayers` in `materials.rs`: where each layer of the light texture is centred.
struct LightLayers {
    centers: array<vec4<f32>, 2>,
    count: u32,
}

/// The layer of the light texture traced around the view drawing this: the one whose
/// field centre is nearest the view's camera. (The same in `lit_material.wesl`.)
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

struct FogParams {
    // xy = centre, z = radius, w = density.
    blobs: array<vec4<f32>, 10>,
    blob_count: u32,
    // See `FogLooks` in `fog_material.rs`.
    wispiness: f32,
    noise_scale: f32,
    ambient_color: vec3<f32>,
    star_color: vec3<f32>,
    towards_star: vec3<f32>,
    field_size: f32,
    bottom: f32,
    top: f32,
    light_layers: LightLayers,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: FogParams;
// r = hard star, g = soft star, b = star ceiling times a, a = 1 where an occluder blocks the
// star at some height (see `star_light` in `light_field.wesl`).
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var star_light: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var light_sampler: sampler;
// rgb = the light sources' light, in their colours; a = the star ceiling's penumbra (half its
// width) times `star_light.a`.
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var source_light: texture_2d_array<f32>;
// r = 1 where the view's ship sees, 0 in sight shadow.
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var sight: texture_2d_array<f32>;
// Smooth value noise in 0..1 that tiles, two octaves (`FogNoise`).
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var noise_texture: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var noise_sampler: sampler;

/// Samples along each view ray through the layer.
const STEPS: i32 = 14;
/// Extinction (per m) where the cloud is at its thickest.
const EXTINCTION: f32 = 0.5;
/// A light, slightly blue grey: fog scatters most of the light it gets.
const ALBEDO: vec3<f32> = vec3(0.24, 0.255, 0.28);
/// The fog takes this much more of the ambient light than the lit materials, like smoke
/// (`SMOKE_AMBIENT_GAIN`): fully dark fog should still faintly read as fog.
const AMBIENT_GAIN: f32 = 3.0;
/// The fog scatters light sources' light this much more strongly than the materials' base
/// response, like smoke (`SMOKE_SOURCE_GAIN`): a headlight beam fills it.
const SOURCE_GAIN: f32 = 1.3;
/// The star ceiling's edge across the cloud is at least this soft (m); the star's penumbra
/// widens it further from the caster. (Like `STAR_CEILING_SOFTNESS` on rock surfaces.)
const STAR_CEILING_SOFTNESS: f32 = 0.15;
/// How far (m) towards the star the cloud's own shadow is read, and how dark it gets: the
/// side facing the star and the cloud's top are lit, its far side and bottom less.
const SELF_SHADOW_REACH: array<f32, 2> = array(1.5, 5.0);
const SELF_SHADOW: f32 = 0.9;
/// How fast (m/s) the noise drifts.
const DRIFT: vec3<f32> = vec3(0.35, 0.12, 0.0);
/// How fast (1/s) the noise changes shape while it drifts.
const CHURN: f32 = 0.05;
/// Half the band of noise values (0..1) over which the erosion fades in: the wider, the
/// softer a wisp's edge.
const EROSION_SOFTNESS: f32 = 0.22;
/// Lattice cells of the noise texture's coarse octave along each side
/// (`NOISE_OCTAVE_CELLS[0]` in `fog_material.rs`).
const NOISE_CELLS: f32 = 8.0;

/// Sight shadows (fog of war) keep this share of a colour's brightness and of its
/// saturation. (The same in `lit_material.wesl`.)
const FOG_BRIGHTNESS: f32 = 0.35;
const FOG_SATURATION: f32 = 0.2;

/// How `color` looks in sight shadow: darker and nearly grey.
fn fogged(color: vec3<f32>) -> vec3<f32> {
    let grey = vec3(dot(color, vec3(0.2126, 0.7152, 0.0722)));
    return mix(grey, color, FOG_SATURATION) * FOG_BRIGHTNESS;
}

/// `KNEE` in `saturate_density` (`kyper_sim::fog`).
const DENSITY_KNEE: f32 = 0.5;

/// The sim's cloud shape: how thick the fog is at `point` (0..1), its blobs added up.
/// (`FogCloud::density_at`.)
fn cloud_shape(point: vec2<f32>) -> f32 {
    var density = 0.0;
    for (var i = 0u; i < params.blob_count; i++) {
        let blob = params.blobs[i];
        let offset = point - blob.xy;
        let rest = 1.0 - min(dot(offset, offset) / (blob.z * blob.z), 1.0);
        density += blob.w * rest * rest * rest;
    }
    // Eased into 1, without a crease where the sum crosses it (`saturate_density`).
    let over = clamp(density - (1.0 - DENSITY_KNEE), 0.0, 2.0 * DENSITY_KNEE);
    return min(density, 1.0 + DENSITY_KNEE) - over * over / (4.0 * DENSITY_KNEE);
}

/// Billowing detail: the noise texture at two scales, drifting with the wind, each a
/// little differently, so the fog slowly changes shape as it goes. Squashed vertically, so
/// it reads as layers.
fn fog_noise(point: vec3<f32>, time: f32) -> f32 {
    let base = (point * vec3(1.0, 1.0, 2.2) - DRIFT * time) / (params.noise_scale * NOISE_CELLS);
    let churn = vec3(0.0, 0.0, time * CHURN / NOISE_CELLS);
    let coarse = textureSampleLevel(noise_texture, noise_sampler, base + churn, 0.0).r;
    let fine = textureSampleLevel(noise_texture, noise_sampler, base * 2.37 + vec3(0.31, 0.57, 0.13) - churn * 2.0, 0.0).r;
    return coarse * 0.7 + fine * 0.3;
}

/// The fog's density (0..1) at a world point: the cloud's shape, eroded by the noise
/// (thin parts break up into wisps, the core stays thick), with a billowing top that is
/// highest over the cloud's core. Every edge is a gentle ramp: the erosion fades in over a
/// wide band of the noise, and the top always thins out to nothing below the slab's top.
fn fog_density(point: vec3<f32>, shape: f32, noise: f32) -> f32 {
    let threshold = (1.0 - shape) * params.wispiness;
    let eroded = smoothstep(threshold - EROSION_SOFTNESS, threshold + EROSION_SOFTNESS, noise) * shape;
    let top = params.bottom + (params.top - params.bottom) * (0.4 + 0.6 * shape) * (0.8 + 0.2 * noise);
    let height = (point.z - params.bottom) / max(top - params.bottom, 1e-3);
    return eroded * (1.0 - smoothstep(0.2, 1.0, height)) * smoothstep(-0.05, 0.15, height);
}

/// Interleaved gradient noise: a per-pixel offset for the march, so its steps don't show
/// as bands.
fn pixel_jitter(frag_coord: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(frag_coord, vec2(0.06711056, 0.00583715))));
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let eye = view.world_position;
    let entry = mesh.world_position.xyz;
    let direction = normalize(entry - eye);
    // Where the ray leaves the layer below, or hits something opaque before that.
    var march_length = select(1e3, (params.bottom - entry.z) / direction.z, direction.z < -1e-4);
    @if(DEPTH_PREPASS) {
        let depth = prepass_depth(mesh.position, 0u);
        if depth > 0.0 {
            let ndc = frag_coord_to_ndc(vec4(mesh.position.xy, depth, 1.0));
            let opaque = position_ndc_to_world(ndc);
            march_length = min(march_length, max(dot(opaque - entry, direction), 0.0));
        }
    }
    march_length = min(march_length, 3.0 * (params.top - params.bottom));
    if march_length <= 0.0 {
        discard;
    }

    let layer = light_layer(params.light_layers);
    let time = globals.time;
    let step_length = march_length / f32(STEPS);
    let to_star = normalize(params.towards_star.xy + vec2(1e-5, 0.0));
    let luminance = vec3(0.2126, 0.7152, 0.0722);
    var transmittance = 1.0;
    var light = vec3(0.0);
    var t = step_length * pixel_jitter(mesh.position.xy);
    for (var i = 0; i < STEPS; i++) {
        let point = entry + direction * t;
        t += step_length;
        let shape = cloud_shape(point.xy);
        if shape <= 0.0 {
            continue;
        }
        let density = fog_density(point, shape, fog_noise(point, time));
        if density <= 0.0 {
            continue;
        }
        let uv = point.xy / params.field_size;
        let star_here = textureSampleLevel(star_light, light_sampler, uv, layer, 0.0);
        let sources_here = textureSampleLevel(source_light, light_sampler, uv, layer, 0.0);
        // The star reaches above the ceiling, softened by its penumbra (as rock surfaces
        // read it), so a rock's shadow cuts through the cloud at the right height.
        let blocked = star_here.a;
        let ceiling = star_here.b / max(blocked, 1e-4);
        let softness = STAR_CEILING_SOFTNESS + sources_here.a / max(blocked, 1e-4);
        let below_ceiling = 1.0 - smoothstep(ceiling - softness, ceiling + softness, point.z);
        let star_reaches = 1.0 - blocked * below_ceiling;
        // The cloud's own shadow: how much fog lies between here and the star, thinning
        // towards the top, so the top and the star's side catch the light.
        let above = 1.0 - saturate((point.z - params.bottom) / (params.top - params.bottom));
        let between = cloud_shape(point.xy + to_star * SELF_SHADOW_REACH[0])
            + cloud_shape(point.xy + to_star * SELF_SHADOW_REACH[1]);
        let self_shadow = exp(-SELF_SHADOW * between * above);
        // Light sources sit in the plane, so the fog's underside gets more of their light.
        let source_reach = 1.0 - 0.4 * (point.z - params.bottom) / (params.top - params.bottom);
        let lit = params.star_color * star_reaches * self_shadow
            + SOURCE_GAIN * sources_here.rgb * source_reach
            + AMBIENT_GAIN * params.ambient_color;
        let coverage = 1.0 - exp(-density * EXTINCTION * step_length);
        light += transmittance * coverage * ALBEDO * lit;
        transmittance *= 1.0 - coverage;
        if transmittance < 0.01 {
            break;
        }
    }
    if transmittance >= 0.999 {
        discard;
    }
    // Fog of war: like everything in the plane, the fog looks darker and greyer where the
    // view's ship can't see.
    let middle = entry + direction * (0.5 * march_length);
    let in_sight = textureSampleLevel(sight, light_sampler, middle.xy / params.field_size, layer, 0.0).r;
    light = mix(fogged(light), light, in_sight);
    return vec4(light, 1.0 - transmittance);
}
