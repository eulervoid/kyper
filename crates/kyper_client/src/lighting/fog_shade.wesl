// How much light the fog clouds (`kyper_sim::fog`) let through (PLAN §7.4): along a lamp's
// ray in the plane, and along the star's ray until it rises above the fog's layer. Looks
// only: the sim's light and sight tests ignore it, and concealment reads the fog's density
// itself. Every material that draws things in the world binds the clouds at 122
// (`SceneBuffers::fog_clouds`); import from here, don't copy.

/// `GpuFogCloud` in `media_grid.rs`: a cloud's bounding circle and its blobs.
struct FogCloudShade {
    center: vec2<f32>,
    radius: f32,
    first_blob: u32,
    blob_count: u32,
    /// `FogLooks` in `fog_material.rs`, for the sheets (`fog_sheets.wesl`).
    wispiness: f32,
    noise_scale: f32,
}

/// `GpuFogClouds` in `media_grid.rs`.
struct FogClouds {
    /// Height (m) of the layer the fog fills, from the plane up.
    top: f32,
    cloud_count: u32,
    clouds: array<FogCloudShade, 16>,
    /// xy = centre, z = radius, w = density (`FogBlob`).
    blobs: array<vec4<f32>, 160>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(122) var<storage, read> fog_clouds: FogClouds;

/// Light the fog clouds take away, per metre of fog at density 1 (optical depth). A blob
/// holds 32/35 of its radius times its density along a line through its centre, so a
/// headlight across a dense patch keeps about a quarter of its light, and the plane under
/// a heap's core gets a quarter to a half of the starlight.
const FOG_ABSORPTION: f32 = 0.12;

fn fog_antiderivative(x: f32, w2: f32) -> f32 {
    let x2 = x * x;
    return x * (w2 * w2 * w2 - x2 * (w2 * w2 - x2 * (0.6 * w2 - x2 / 7.0)));
}

/// The fog clouds' density integrated along the segment from `start` to `end` in the plane,
/// in closed form per blob (`FogBlob::density_along` in `kyper_sim::fog`): exact at any
/// length, with no steps to miss a thin cloud. Clouds the segment misses cost one test.
fn fog_depth(start: vec2<f32>, end: vec2<f32>) -> f32 {
    let length = distance(start, end);
    if length < 1e-6 {
        return 0.0;
    }
    let direction = (end - start) / length;
    var depth = 0.0;
    for (var c = 0u; c < fog_clouds.cloud_count; c++) {
        let cloud = fog_clouds.clouds[c];
        let along = clamp(dot(cloud.center - start, direction), 0.0, length);
        if distance(start + direction * along, cloud.center) >= cloud.radius {
            continue;
        }
        for (var i = cloud.first_blob; i < cloud.first_blob + cloud.blob_count; i++) {
            let blob = fog_clouds.blobs[i];
            // Along the line, measured from the point nearest the centre.
            let nearest = dot(blob.xy - start, direction);
            let miss = start + direction * nearest - blob.xy;
            let w2 = blob.z * blob.z - dot(miss, miss);
            if w2 <= 0.0 {
                continue;
            }
            let half_chord = sqrt(w2);
            let enter = clamp(-nearest, -half_chord, half_chord);
            let leave = clamp(length - nearest, -half_chord, half_chord);
            if leave <= enter {
                continue;
            }
            // The antiderivative of (w² − x²)³; 1 − r²/R² = (w² − x²)/R² along the line.
            let r2 = blob.z * blob.z;
            depth += blob.w * (fog_antiderivative(leave, w2) - fog_antiderivative(enter, w2)) / (r2 * r2 * r2);
        }
    }
    return depth;
}

/// The share of a lamp's light the fog lets through from the lamp at `lamp` to `point`.
fn fog_transmittance(lamp: vec2<f32>, point: vec2<f32>) -> f32 {
    return fog_transmittance_of(fog_depth(lamp, point));
}

/// The fog the star's ray crosses on its way to `point` (optical depth, before
/// `FOG_ABSORPTION`): its ray, along `towards_star` (a unit vector), crosses fog until it
/// rises above the fog's layer, so a point higher up has less of it left to cross.
fn star_fog_depth(point: vec3<f32>, towards_star: vec3<f32>) -> f32 {
    let horizontal = length(towards_star.xy);
    if fog_clouds.cloud_count == 0u || horizontal < 1e-4 {
        return 0.0;
    }
    let reach = max(fog_clouds.top - max(point.z, 0.0), 0.0) * horizontal / max(towards_star.z, 1e-3);
    let end = point.xy + towards_star.xy / horizontal * reach;
    return fog_depth(point.xy, end);
}

/// The share of light the fog lets through past an optical depth `depth` (`fog_depth`).
fn fog_transmittance_of(depth: f32) -> f32 {
    return exp(-FOG_ABSORPTION * depth);
}

/// The share of the star's light the fog lets through to `point` (`star_fog_depth`).
fn star_through_fog(point: vec3<f32>, towards_star: vec3<f32>) -> f32 {
    return fog_transmittance_of(star_fog_depth(point, towards_star));
}

/// Heights (m) of the fog sheets (`fog_sheets.wesl`), one per channel of their maps.
const SHEET_HEIGHTS: vec4<f32> = vec4(-2.2, 0.2, 1.7, 3.0);
/// Heights (m) the fog has thinned out to nothing at, below the lowest and above the top.
const SHEETS_BOTTOM: f32 = -4.0;
const SHEETS_TOP: f32 = 4.0;

/// How much each fog sheet counts at `height`: between two sheets, the fog changes evenly
/// from one to the other.
fn sheet_weights(height: f32) -> vec4<f32> {
    let below = vec4(SHEETS_BOTTOM, SHEET_HEIGHTS.xyz);
    let above = vec4(SHEET_HEIGHTS.yzw, SHEETS_TOP);
    return saturate(min(
        (height - below) / (SHEET_HEIGHTS - below),
        (above - height) / (above - SHEET_HEIGHTS),
    ));
}
