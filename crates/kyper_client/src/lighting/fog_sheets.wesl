// The fog sheets (see `fog_sheets.rs`): per view, two passes write the clouds' density at a
// few heights around its camera. `fill_sheets` writes the density, `light_sheets` how much of
// the star's light reaches it. Texels are addressed toroidally by world texel, like the
// media grid's; the four sheets are a texel's four channels.
import super::fog_shade::{fog_clouds, sheet_weights, SHEET_HEIGHTS, SHEETS_BOTTOM, SHEETS_TOP};
import super::media::media_self_shadow;

/// `GpuFogSheetsView` in `fog_sheets.rs`.
struct FogSheetsView {
    /// World texel coordinate of the maps' lower-left texel.
    origin_texel: vec2<i32>,
    texel_size: f32,
    /// The view's layer of the maps.
    layer: u32,
    towards_star: vec3<f32>,
    time: f32,
}

@group(0) @binding(0) var<uniform> sheets_view: FogSheetsView;
@group(0) @binding(1) var noise_texture: texture_3d<f32>;
@group(0) @binding(2) var noise_sampler: sampler;
@group(0) @binding(3) var density_out: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(4) var density_map: texture_2d_array<f32>;
@group(0) @binding(5) var density_sampler: sampler;
@group(0) @binding(6) var starlight_out: texture_storage_2d_array<rgba16float, write>;

// The noise's space, as the volume's (`fog_material.wesl`).
const DRIFT: vec2<f32> = vec2(0.35, 0.12);
const STREAK: f32 = 0.6;
const CHURN: f32 = 0.05;
const WARP: f32 = 0.9;
const EROSION_SOFTNESS: f32 = 0.2;
const NOISE_CELLS: f32 = 8.0;
const DENSITY_KNEE: f32 = 0.5;

/// Samples of the march towards the star, the first step (m) and how much longer each is
/// than the last: about 35 m in all, until its low ray has left the fog.
const STAR_STEPS: i32 = 16;
const STAR_FIRST_STEP: f32 = 0.4;
const STAR_STEP_GROWTH: f32 = 1.2;
/// Extinction (per m) of the star's light in the fog.
const STAR_EXTINCTION: f32 = 0.9;
/// How much of its density the fog keeps below the plane, where it hides the stars but no
/// ship.
const DENSITY_BELOW_PLANE: f32 = 0.5;

/// The sim's cloud shape at `point` (`FogCloud::density_at`), of the cloud `index`.
fn cloud_shape(point: vec2<f32>, index: u32) -> f32 {
    let cloud = fog_clouds.clouds[index];
    var density = 0.0;
    for (var i = cloud.first_blob; i < cloud.first_blob + cloud.blob_count; i++) {
        let blob = fog_clouds.blobs[i];
        let offset = point - blob.xy;
        let rest = 1.0 - min(dot(offset, offset) / (blob.z * blob.z), 1.0);
        density += blob.w * rest * rest * rest;
    }
    let over = clamp(density - (1.0 - DENSITY_KNEE), 0.0, 2.0 * DENSITY_KNEE);
    return min(density, 1.0 + DENSITY_KNEE) - over * over / (4.0 * DENSITY_KNEE);
}

fn noise_at(coordinates: vec3<f32>) -> vec4<f32> {
    return textureSampleLevel(noise_texture, noise_sampler, coordinates, 0.0);
}

/// The density (0..1.5) of the cloud `index` on each sheet at `point`: the volume's
/// (`fog_density` in `fog_material.wesl`), read at the sheets' heights, and thinning out
/// below the plane.
fn cloud_density(point: vec2<f32>, index: u32) -> vec4<f32> {
    let cloud = fog_clouds.clouds[index];
    let shape = cloud_shape(point, index);
    if shape <= 0.0 {
        return vec4(0.0);
    }
    let time = sheets_view.time;
    let wind = normalize(DRIFT);
    let along = dot(point, wind) - length(DRIFT) * time;
    let across = dot(point, vec2(-wind.y, wind.x));
    let scale = cloud.noise_scale * NOISE_CELLS;
    let base = vec3(vec2(along * STREAK, across) / scale, 0.0);
    let churn = vec3(0.0, 0.0, time * CHURN / NOISE_CELLS);
    let large = noise_at(base * 0.6 + vec3(0.71, 0.23, 0.47) + churn * 0.5);
    let warp = vec3(0.4 * (large.b - 0.5), large.a - 0.5, 0.0) * (WARP / NOISE_CELLS);

    let clumped = shape * (0.5 + smoothstep(0.25, 0.75, large.g));
    let threshold = (1.0 - min(mix(shape, clumped, 0.5), 1.0)) * cloud.wispiness;
    var density = vec4(0.0);
    for (var i = 0; i < 4; i++) {
        let height = SHEET_HEIGHTS[i];
        let at = base + vec3(0.0, 0.0, height * 2.2 / scale);
        let coarse = noise_at(at + warp + churn).r;
        let fine = noise_at(at * 2.37 + warp * 1.6 + vec3(0.31, 0.57, 0.13) - churn * 2.0).r;
        let detail = noise_at(at * 5.3 + warp * 2.0 + vec3(0.83, 0.11, 0.62) + churn * 3.0).r;
        let billows = coarse * 0.5 + fine * 0.3 + detail * 0.2;
        let eroded = smoothstep(threshold - EROSION_SOFTNESS, threshold + EROSION_SOFTNESS, billows) * clumped;
        // Thinner between the billows than the volume, so a sheet shows the ones below it.
        let billowed = eroded * (0.12 + 1.5 * smoothstep(0.36, 0.68, billows))
            * select(DENSITY_BELOW_PLANE, 1.0, height > 0.0);
        // The cloud swells up and down with its thickness, billowing.
        let swell = (0.4 + 0.6 * min(clumped, 1.0)) * (0.55 + 0.45 * billows);
        let reach = select(-SHEETS_BOTTOM, SHEETS_TOP, height > 0.0) * swell;
        density[i] = min(billowed, 1.5) * (1.0 - smoothstep(0.55, 1.2, abs(height) / reach));
    }
    return density;
}

fn stored(world_texel: vec2<i32>, size: vec2<i32>) -> vec2<i32> {
    return (world_texel % size + size) % size;
}

@compute @workgroup_size(8, 8, 1)
fn fill_sheets(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(density_out));
    let world_texel = sheets_view.origin_texel + vec2<i32>(id.xy);
    let point = (vec2<f32>(world_texel) + 0.5) * sheets_view.texel_size;
    var density = vec4(0.0);
    for (var i = 0u; i < fog_clouds.cloud_count; i++) {
        if distance(point, fog_clouds.clouds[i].center) < fog_clouds.clouds[i].radius {
            density += cloud_density(point, i);
        }
    }
    textureStore(density_out, stored(world_texel, size), sheets_view.layer, min(density, vec4(2.0)));
}

/// The star's share on each sheet at `point`: how much fog its low ray crosses on its way
/// out. The rays from the four sheets run above each other, so one read a step serves all.
fn star_reach(point: vec2<f32>) -> vec4<f32> {
    let horizontal = length(sheets_view.towards_star.xy);
    if horizontal < 1e-4 {
        return vec4(1.0);
    }
    let direction = sheets_view.towards_star.xy / horizontal;
    let climb = sheets_view.towards_star.z / horizontal;
    let map_size = vec2<f32>(textureDimensions(density_map)) * sheets_view.texel_size;
    let low = vec2<f32>(sheets_view.origin_texel) * sheets_view.texel_size;
    var depth = vec4(0.0);
    var along = 0.0;
    var step = STAR_FIRST_STEP;
    for (var i = 0; i < STAR_STEPS; i++) {
        let middle = along + 0.5 * step;
        let at = point + direction * middle;
        // Off the map, whose far side wraps round.
        if any(at < low) || any(at > low + map_size) {
            break;
        }
        let density = textureSampleLevel(density_map, density_sampler, at / map_size, sheets_view.layer, 0.0);
        let heights = SHEET_HEIGHTS + climb * middle;
        depth += step * vec4(
            dot(density, sheet_weights(heights.x)),
            dot(density, sheet_weights(heights.y)),
            dot(density, sheet_weights(heights.z)),
            dot(density, sheet_weights(heights.w)),
        );
        along += step;
        step *= STAR_STEP_GROWTH;
    }
    depth *= STAR_EXTINCTION;
    return vec4(
        media_self_shadow(depth.x),
        media_self_shadow(depth.y),
        media_self_shadow(depth.z),
        media_self_shadow(depth.w),
    );
}

@compute @workgroup_size(8, 8, 1)
fn light_sheets(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(starlight_out));
    let world_texel = sheets_view.origin_texel + vec2<i32>(id.xy);
    let place = stored(world_texel, size);
    var starlight = vec4(1.0);
    if any(textureLoad(density_map, place, sheets_view.layer, 0) > vec4(0.0)) {
        starlight = star_reach((vec2<f32>(world_texel) + 0.5) * sheets_view.texel_size);
    }
    textureStore(starlight_out, place, sheets_view.layer, starlight);
}
