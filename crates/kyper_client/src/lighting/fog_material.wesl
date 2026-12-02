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
    // Unit vector towards the star.
    star_direction: vec3<f32>,
    ambient_color: vec3<f32>,
    star_color: vec3<f32>,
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
// Smooth value noise in 0..1 that tiles (`FogNoise`): r = billows, g = clumps (twice as
// large), b and a = a sideways push.
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var noise_texture: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var noise_sampler: sampler;
// r = the share of the star's light the fog clouds let through (see `light_field.wesl`).
@group(constants::MATERIAL_BIND_GROUP) @binding(7) var cloud_shade: texture_2d_array<f32>;

/// Samples along each view ray through the layer.
const STEPS: i32 = 14;
/// Extinction (per m) where the cloud is at its thickest.
const EXTINCTION: f32 = 0.55;
/// A light, slightly blue grey (against the star's warm white): the share of the light the
/// fog scatters, before its tint (`fog_tint`).
const ALBEDO: vec3<f32> = vec3(0.25, 0.265, 0.29);
/// The fog takes this much of the ambient light, less than smoke (`SMOKE_AMBIENT_GAIN`):
/// fog that neither the star nor a light source reaches is a faint dark shape against
/// space, so the light is what makes it bright.
const AMBIENT_GAIN: f32 = 0.6;
/// The fog scatters light sources' light this much more strongly than the materials' base
/// response, more than smoke (`SMOKE_SOURCE_GAIN`): a headlight beam fills it.
const SOURCE_GAIN: f32 = 4.0;
/// The light sources' light in the fog eases into this brightness (its brightest
/// channel), keeping its hue: near a light, it stays its own colour instead of washing
/// out into white.
const SOURCE_KNEE: f32 = 8.0;
/// The light sources' light in the fog is this much more saturated, so a coloured light
/// still tints the fog clearly through the grey it scatters and the tonemapping.
const SOURCE_SATURATION: f32 = 1.4;
/// The star ceiling's edge across the cloud is at least this soft (m); the star's penumbra
/// widens it further from the caster. (Like `STAR_CEILING_SOFTNESS` on rock surfaces.)
const STAR_CEILING_SOFTNESS: f32 = 0.15;
/// How fast (m/s) the noise drifts. The billows are stretched along it into streaks.
const DRIFT: vec3<f32> = vec3(0.35, 0.12, 0.0);
/// How much shorter the billows are across the wind than along it.
const STREAK: f32 = 0.6;
/// How fast (1/s) the noise changes shape while it drifts.
const CHURN: f32 = 0.05;
/// How far (share of a billow) the sideways push moves the billows, folding them.
const WARP: f32 = 0.9;
/// Half the band of noise values (0..1) over which the erosion fades in: the wider, the
/// softer a wisp's edge.
const EROSION_SOFTNESS: f32 = 0.2;
/// Size (m) of the fog's colour patches: a cloud can shift from one hue to another across
/// its extent, and clouds in different places get different hues.
const TINT_SCALE: f32 = 50.0;
/// How far the fog's colour strays from grey along each of its two axes (a share of the
/// brightness, at the noise's extremes): kept faint, so the HUD, ships and the light
/// sources' colours stay what stands out.
const TINT_STRENGTH: f32 = 0.09;
/// Lattice cells of the noise texture's billows along each side (the first octave of
/// `NOISE_CHANNELS[0]` in `fog_material.rs`).
const NOISE_CELLS: f32 = 8.0;
/// How far (m) towards the star a sample looks for billows that shade it, and how dark
/// a billow in the way makes it: the side of a billow away from the star is darker.
const SELF_SHADOW_REACH: f32 = 1.6;
const SELF_SHADOW: f32 = 5.0;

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

/// Where `point` lies in the noise texture's billows (1 = the texture's size): turned so x
/// runs along the wind, stretched along it, squashed vertically so it reads as layers, and
/// drifting with the wind.
fn noise_coordinates(point: vec3<f32>, time: f32) -> vec3<f32> {
    let wind = normalize(DRIFT.xy);
    let along = dot(point.xy, wind) - length(DRIFT) * time;
    let across = dot(point.xy, vec2(-wind.y, wind.x));
    return vec3(along * STREAK, across, point.z * 2.2) / (params.noise_scale * NOISE_CELLS);
}

struct FogNoise {
    /// Billows and wisps (0..1), from the noise at three scales, folded by the push.
    billows: f32,
    /// Its coarsest scale alone, to compare with `coarse_at` towards the star.
    coarse: f32,
    /// Large clumps and thin stretches of the cloud (0..1).
    clumps: f32,
    /// The push, to fold the billows near this point the same way.
    warp: vec3<f32>,
}

/// The fog's noise around a point, drifting with the wind. Each scale changes shape a
/// little differently while it goes, so the fog slowly churns.
fn fog_noise(point: vec3<f32>, time: f32) -> FogNoise {
    let base = noise_coordinates(point, time);
    let churn = vec3(0.0, 0.0, time * CHURN / NOISE_CELLS);
    let large = textureSampleLevel(noise_texture, noise_sampler, base * 0.6 + vec3(0.71, 0.23, 0.47) + churn * 0.5, 0.0);
    // The push folds the billows mostly across the wind, so they curl along it.
    let warp = vec3(0.4 * (large.b - 0.5), large.a - 0.5, 0.0) * (WARP / NOISE_CELLS);
    let coarse = textureSampleLevel(noise_texture, noise_sampler, base + warp + churn, 0.0).r;
    let fine = textureSampleLevel(noise_texture, noise_sampler, base * 2.37 + warp * 1.6 + vec3(0.31, 0.57, 0.13) - churn * 2.0, 0.0).r;
    let detail = textureSampleLevel(noise_texture, noise_sampler, base * 5.3 + warp * 2.0 + vec3(0.83, 0.11, 0.62) + churn * 3.0, 0.0).r;
    return FogNoise(coarse * 0.58 + fine * 0.28 + detail * 0.14, coarse, large.g, warp);
}

/// The coarsest billows at `point`, folded by `warp` (from `fog_noise` nearby).
fn coarse_at(point: vec3<f32>, time: f32, warp: vec3<f32>) -> f32 {
    let churn = vec3(0.0, 0.0, time * CHURN / NOISE_CELLS);
    return textureSampleLevel(noise_texture, noise_sampler, noise_coordinates(point, time) + warp + churn, 0.0).r;
}

/// How thick the cloud is at large scale: its shape, thicker in clumps and thinner
/// between them, so the thin stretches break up into holes and gaps.
fn clumped_shape(shape: f32, noise: FogNoise) -> f32 {
    return shape * (0.5 + 1.0 * smoothstep(0.25, 0.75, noise.clumps));
}

/// The fog's density (0..1) at a world point: the cloud's clumped shape, eroded by the
/// noise (thin parts break up into wisps, the core stays thick but billows), with a
/// billowing top that is highest over the cloud's core. Every edge is a gentle ramp: the
/// erosion fades in over a wide band of the noise, and the top always thins out to nothing
/// below the slab's top.
fn fog_density(point: vec3<f32>, shape: f32, noise: FogNoise) -> f32 {
    let clumped = clumped_shape(shape, noise);
    // Thin stretches erode more, but not as much as their thinness alone would make them:
    // a thin cloud would be all holes.
    let threshold = (1.0 - min(mix(shape, clumped, 0.5), 1.0)) * params.wispiness;
    let eroded = smoothstep(threshold - EROSION_SOFTNESS, threshold + EROSION_SOFTNESS, noise.billows) * clumped;
    // Inside, the billows are denser than the gaps between them.
    let billowed = eroded * (0.35 + 1.3 * smoothstep(0.3, 0.75, noise.billows));
    let top = params.bottom + (params.top - params.bottom) * (0.4 + 0.6 * min(clumped, 1.0)) * (0.75 + 0.25 * noise.billows);
    let height = (point.z - params.bottom) / max(top - params.bottom, 1e-3);
    return min(billowed, 1.5) * (1.0 - smoothstep(0.2, 1.0, height)) * smoothstep(-0.05, 0.15, height);
}

/// The fog's faint colour at a world point, relative to grey (about 1 in luminance): a
/// low-frequency colour noise drifting with the wind, from cold blue to dusty brown on one
/// axis and from moss green to violet on the other, so all of them and grey in between
/// occur. Read from the push channels, which are independent of the billows.
fn fog_tint(point: vec2<f32>, time: f32) -> vec3<f32> {
    let at = (point - DRIFT.xy * time) / (TINT_SCALE * NOISE_CELLS);
    let noise = textureSampleLevel(noise_texture, noise_sampler, vec3(at, 0.37), 0.0).ba;
    // Value noise stays near its middle; stretched, its extremes reach the full strength.
    let axes = clamp((noise - 0.5) * 2.0, vec2(-1.0), vec2(1.0)) * TINT_STRENGTH;
    let cold_to_warm = vec3(1.0, -0.05, -1.0);
    let green_to_violet = vec3(0.6, -1.0, 1.0);
    return vec3(1.0) + axes.x * cold_to_warm + axes.y * green_to_violet;
}

/// `color` eased into a brightness of `knee` (its brightest channel), keeping its hue, and
/// made more saturated.
fn source_light_in_fog(color: vec3<f32>) -> vec3<f32> {
    let eased = color / (1.0 + max(color.r, max(color.g, color.b)) / SOURCE_KNEE);
    let grey = vec3(dot(eased, vec3(0.2126, 0.7152, 0.0722)));
    return max(mix(grey, eased, SOURCE_SATURATION), vec3(0.0));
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
        let noise = fog_noise(point, time);
        let density = fog_density(point, shape, noise);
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
        // The fog between here and the star, its own and other clouds': the light pass
        // says how much of the star's light gets through to the plane here, and a sample
        // higher up has less of the layer left to cross, so the top and the star's side
        // catch the light.
        let below_top = 1.0 - saturate((point.z - params.bottom) / (params.top - params.bottom));
        let through_fog = pow(textureSampleLevel(cloud_shade, light_sampler, uv, layer, 0.0).r, below_top);
        // Billows between here and the star shade it: their far side is darker.
        let towards_star = coarse_at(point + params.star_direction * SELF_SHADOW_REACH, time, noise.warp);
        let self_shade = exp(-SELF_SHADOW * max(towards_star - noise.coarse, 0.0) * min(clumped_shape(shape, noise), 1.0));
        // Light sources sit in the plane, so the fog's underside gets more of their light.
        let source_reach = 1.0 - 0.4 * (point.z - params.bottom) / (params.top - params.bottom);
        let lit = params.star_color * star_reaches * through_fog * self_shade
            + source_light_in_fog(SOURCE_GAIN * sources_here.rgb * source_reach)
            + AMBIENT_GAIN * params.ambient_color;
        let coverage = 1.0 - exp(-density * EXTINCTION * step_length);
        light += transmittance * coverage * lit;
        transmittance *= 1.0 - coverage;
        if transmittance < 0.01 {
            break;
        }
    }
    if transmittance >= 0.999 {
        discard;
    }
    // The fog scatters a share of the light in its colour, which drifts too slowly to
    // change along one ray.
    let middle = entry + direction * (0.5 * march_length);
    light *= ALBEDO * fog_tint(middle.xy, time);
    // Fog of war: like everything in the plane, the fog looks darker and greyer where the
    // view's ship can't see.
    let in_sight = textureSampleLevel(sight, light_sampler, middle.xy / params.field_size, layer, 0.0).r;
    light = mix(fogged(light), light, in_sight);
    return vec4(light, 1.0 - transmittance);
}
