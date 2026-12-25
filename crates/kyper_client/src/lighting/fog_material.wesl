// Fog clouds: a volume marched through the layer of space above the plane (see
// `fog_material.rs`).
import bevy_pbr::{
    render::{
        forward_io::VertexOutput,
        mesh_view_bindings::{globals, lights, view},
        mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
        shadow_sampling::sample_shadow_map_hardware,
        shadows::{get_cascade_index, world_to_directional_light_local},
        view_transformations::{frag_coord_to_ndc, position_ndc_to_world},
    },
    prepass::utils::prepass_depth,
};
import super::media::{media_light, media_grid_light, media_self_shadow};
import super::visibility::view_index;
import super::slice_visibility::{in_sight, out_of_sight};
import super::fog_shade::{star_fog_depth, FOG_ABSORPTION};

struct FogParams {
    // xy = centre, z = radius, w = density.
    blobs: array<vec4<f32>, 10>,
    blob_count: u32,
    // See `FogLooks` in `fog_material.rs`.
    wispiness: f32,
    noise_scale: f32,
    ambient_color: vec3<f32>,
    star_color: vec3<f32>,
    bottom: f32,
    top: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: FogParams;
// Smooth value noise in 0..1 that tiles (`FogNoise`): r = billows, g = clumps (twice as
// large), b and a = a sideways push.
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var noise_texture: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var noise_sampler: sampler;
// The media grid (`media_grid.rs`).
@group(constants::MATERIAL_BIND_GROUP) @binding(123) var media_grid: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(124) var media_grid_sampler: sampler;

/// Samples along each view ray through the layer, in the middle of its steps: the fog changes
/// so smoothly with height that a few of them do. Jittered, they took 8 steps with TAA and 14
/// without it (Eco) to hide the grain. Only the star's shadow has hard edges, so it alone is
/// jittered (`star_unshadowed_along`).
const STEPS: i32 = 6;
/// Extinction (per m) where the cloud is at its thickest.
const EXTINCTION: f32 = 0.55;
/// A light, slightly blue grey (against the star's warm white): the share of the light the
/// fog scatters, before its tint (`fog_tint`).
const ALBEDO: vec3<f32> = vec3(0.25, 0.265, 0.29);
/// The fog takes this much of the ambient light, less than smoke (`SMOKE_AMBIENT_GAIN`):
/// fog that neither the star nor a light source reaches is a faint dark shape against
/// space, so the light is what makes it bright.
const AMBIENT_GAIN: f32 = 0.6;
/// The fog scatters the lamps' light this much more strongly than a surface takes it, more
/// than smoke (`SMOKE_SOURCE_GAIN`): a headlight beam fills it.
const LAMP_GAIN: f32 = 4.0;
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
/// The light march towards the star: this many samples, this far (m) apart, read the fog
/// between each view sample and the star, so a billow's side towards the star is lit and
/// the fog behind it lies in its shadow.
const LIGHT_STEPS: i32 = 2;
const LIGHT_STEP_LENGTH: f32 = 1.5;
/// How much darker the fog shades itself than its extinction alone would: the march is
/// short and the cloud thin, so its billows would barely shade each other.
const SELF_SHADOW: f32 = 6.0;
/// The share of the ambient light that reaches the bottom of the fog: the deeper below its
/// billowing top, the less of it, so folds and the cloud's underside are darker.
const AMBIENT_DEPTH_FLOOR: f32 = 0.35;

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

/// The cloud shape at the share `along` (0..1) of a view ray, from its values `shapes` at the
/// ray's start, middle and end: a parabola through them. A ray crosses the layer within a few
/// metres, over which the blobs' smooth bumps hardly stray from it.
fn shape_along(shapes: vec3<f32>, along: f32) -> f32 {
    return dot(shapes, vec3(
        (1.0 - along) * (1.0 - 2.0 * along),
        4.0 * along * (1.0 - along),
        along * (2.0 * along - 1.0),
    ));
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
    return FogNoise(coarse * 0.5 + fine * 0.3 + detail * 0.2, large.g, warp);
}

/// The fog's density at `point` near a sample with the cloud shape `shape` and the noise
/// `near`, cheaper: its billows at the coarsest scale only, and folded, clumped and shaped
/// as at the sample (the shape changes little over a few metres).
fn coarse_density_at(point: vec3<f32>, time: f32, shape: f32, near: FogNoise) -> f32 {
    let churn = vec3(0.0, 0.0, time * CHURN / NOISE_CELLS);
    let billows = textureSampleLevel(noise_texture, noise_sampler, noise_coordinates(point, time) + near.warp + churn, 0.0).r;
    return fog_density(point, shape, FogNoise(billows, near.clumps, near.warp)).density;
}

/// The light march: the fog's optical depth from `point` towards the star, over a few
/// metres, so billows shade each other (the cloud as a whole shades it in `star_fog_depth`).
fn self_shadow_depth(point: vec3<f32>, towards_star: vec3<f32>, time: f32, shape: f32, noise: FogNoise) -> f32 {
    var depth = 0.0;
    for (var i = 0; i < LIGHT_STEPS; i++) {
        let along = (f32(i) + 0.5) * LIGHT_STEP_LENGTH;
        depth += coarse_density_at(point + towards_star * along, time, shape, noise);
    }
    return depth * LIGHT_STEP_LENGTH * EXTINCTION * SELF_SHADOW;
}

/// How much thicker than its shape the cloud is in its clumps.
const CLUMPS_GAIN: f32 = 1.5;

/// How thick the cloud is at large scale: its shape, thicker in clumps and thinner
/// between them, so the thin stretches break up into holes and gaps.
fn clumped_shape(shape: f32, noise: FogNoise) -> f32 {
    return shape * mix(0.5, CLUMPS_GAIN, smoothstep(0.25, 0.75, noise.clumps));
}

/// The height of the cloud's billowing top where it is `clumped` thick (`clumped_shape`) and
/// its billows are `billows`.
fn cloud_top(clumped: f32, billows: f32) -> f32 {
    return params.bottom + (params.top - params.bottom) * (0.4 + 0.6 * min(clumped, 1.0)) * (0.55 + 0.45 * billows);
}

/// The highest the cloud's top gets where its shape is `shape`, whatever the noise: above it
/// there is no fog, so no noise to read.
fn highest_top(shape: f32) -> f32 {
    return cloud_top(CLUMPS_GAIN * shape, 1.0);
}

struct FogDensity {
    /// The fog's density (0..1.5).
    density: f32,
    /// How high the point lies under the cloud's billowing top (0 at the bottom, 1 at the
    /// top): the light from all around reaches the top.
    height: f32,
}

/// The fog's density at a world point: the cloud's clumped shape, eroded by the
/// noise (thin parts break up into wisps, the core stays thick but billows), with a
/// billowing top that is highest over the cloud's core. Every edge is a gentle ramp: the
/// erosion fades in over a wide band of the noise, and the top always thins out to nothing
/// below the slab's top.
fn fog_density(point: vec3<f32>, shape: f32, noise: FogNoise) -> FogDensity {
    let clumped = clumped_shape(shape, noise);
    // Thin stretches erode more, but not as much as their thinness alone would make them:
    // a thin cloud would be all holes.
    let threshold = (1.0 - min(mix(shape, clumped, 0.5), 1.0)) * params.wispiness;
    let eroded = smoothstep(threshold - EROSION_SOFTNESS, threshold + EROSION_SOFTNESS, noise.billows) * clumped;
    // Inside, the billows are denser than the gaps between them.
    let billowed = eroded * (0.35 + 1.3 * smoothstep(0.3, 0.75, noise.billows));
    let top = cloud_top(clumped, noise.billows);
    let height = (point.z - params.bottom) / max(top - params.bottom, 1e-3);
    let density = min(billowed, 1.5) * (1.0 - smoothstep(0.55, 1.0, height)) * smoothstep(-0.05, 0.15, height);
    return FogDensity(density, saturate(height));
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

/// The share of the star's light that reaches `point` past the solid bodies: Bevy's star
/// shadow map, so a rock's shadow cuts through the cloud at the right height. 1 without its
/// shadow map. One filtered read (as `fetch_directional_shadow` without PCSS): the star is so
/// low that the shadow shifts by metres from step to step, so the march softens its edge by
/// itself, and PCSS (16 reads) looks the same.
fn star_unshadowed(point: vec3<f32>, towards_star: vec3<f32>) -> f32 {
    let star = &lights.directional_lights[0];
    if ((*star).flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) == 0u {
        return 1.0;
    }
    let view_z = (view.view_from_world * vec4(point, 1.0)).z;
    let cascade = get_cascade_index(0u, view_z);
    if cascade >= (*star).num_cascades {
        return 1.0;
    }
    let bias = (*star).shadow_normal_bias * (*star).cascades[cascade].texel_size + (*star).shadow_depth_bias;
    let in_map = world_to_directional_light_local(0u, cascade, vec4(point + bias * towards_star, 1.0));
    // Outside the map.
    if in_map.w == 0.0 {
        return 1.0;
    }
    return sample_shadow_map_hardware(in_map.xy, in_map.z, i32((*star).depth_texture_base_index + cascade));
}

/// `star_unshadowed` over the march step of `step` around `point`: two reads, half a step
/// apart, so the shadow's edges don't show as a band per step. `jitter` (0..1) shifts them.
fn star_unshadowed_along(point: vec3<f32>, step: vec3<f32>, towards_star: vec3<f32>, jitter: f32) -> f32 {
    let first = star_unshadowed(point + step * 0.5 * (jitter - 1.0), towards_star);
    let second = star_unshadowed(point + step * 0.5 * jitter, towards_star);
    return 0.5 * (first + second);
}

/// Interleaved gradient noise: a per-pixel offset (0..1) for the star's shadow. It shifts every
/// frame (by the golden ratio, so frames in a row differ most), and TAA averages the offsets.
fn pixel_jitter(frag_coord: vec2<f32>) -> f32 {
    let pattern = fract(52.9829189 * fract(dot(frag_coord, vec2(0.06711056, 0.00583715))));
    return fract(pattern + 0.618034 * f32(globals.frame_count % 64u));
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
    let shapes = vec3(
        cloud_shape(entry.xy),
        cloud_shape(entry.xy + direction.xy * (0.5 * march_length)),
        cloud_shape(entry.xy + direction.xy * march_length),
    );
    if all(shapes <= vec3(0.0)) {
        discard;
    }

    // The view drawing this, and the star (none: the fog is lit by the lamps alone).
    let view = view_index();
    let has_star = lights.n_directional_lights > 0u;
    let towards_star = select(vec3(0.0, 0.0, 1.0), lights.directional_lights[0].direction_to_light, has_star);
    let time = globals.time;
    let step_length = march_length / f32(STEPS);
    // The fog between each sample and the star, its own and other clouds': worked out at
    // both ends of the march and interpolated between them (it changes smoothly along a
    // few metres of ray), as the closed form per sample made the fog cost several times as
    // much. The cloud's top and its side towards the star catch the light, and other clouds
    // shade it too.
    var star_depth_at = vec2(0.0);
    if has_star {
        star_depth_at = vec2(
            star_fog_depth(entry, towards_star),
            star_fog_depth(entry + direction * march_length, towards_star),
        );
    }
    var transmittance = 1.0;
    var light = vec3(0.0);
    let shadow_jitter = pixel_jitter(mesh.position.xy);
    var t = 0.5 * step_length;
    for (var i = 0; i < STEPS; i++) {
        let point = entry + direction * t;
        let shape = shape_along(shapes, t / march_length);
        t += step_length;
        if shape <= 0.0 || point.z >= highest_top(shape) {
            continue;
        }
        let noise = fog_noise(point, time);
        let sample = fog_density(point, shape, noise);
        let density = sample.density;
        if density <= 0.0 {
            continue;
        }
        let here = media_grid_light(media_grid, media_grid_sampler, view, point);
        // The star where the rocks and the fog between here and it let it through: the
        // clouds as a whole (their side towards the star is lit) and the billows close by
        // (their far side is darker). Like smoke, light that bounces around inside the fog
        // reaches deeper than the light that crosses it unscattered, so the far side of a
        // cloud is dark but not black.
        var star_reach = 0.0;
        if has_star {
            let star_depth = mix(star_depth_at.x, star_depth_at.y, saturate((t - step_length) / march_length));
            let depth = FOG_ABSORPTION * star_depth + self_shadow_depth(point, towards_star, time, shape, noise);
            star_reach = star_unshadowed_along(point, direction * step_length, towards_star, shadow_jitter) * media_self_shadow(depth);
        }
        let ambient = AMBIENT_GAIN * mix(AMBIENT_DEPTH_FLOOR, 1.0, sample.height) * params.ambient_color;
        let lit = media_light(params.star_color, star_reach, here.rgb, LAMP_GAIN, ambient);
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
    light = mix(out_of_sight(light), light, in_sight(view, middle.xy));
    return vec4(light, 1.0 - transmittance);
}
