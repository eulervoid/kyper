// Reading the plane (PLAN §7.4): what lies below it fades with depth into a dark, cold haze,
// so it reads as far away and out of play; the megastructure's plating has a thin line
// where it crosses it; and overhangs are cut away where they would hide what the view
// draws in the plane under them (`cutaway.rs`). Scene materials import it (their colour
// and their prepass); keep it apart from the fog and media modules.
import bevy_pbr::render::mesh_view_bindings::view;
import super::visibility::dither_threshold;

/// `GpuCutawayPoints` in `cutaway.rs`.
struct CutawayPoints {
    /// Per view, x = how many points it has.
    counts: array<vec4<u32>, 2>,
    /// Per view, from `view × MAX_CUTAWAY_POINTS` on, xy = a point it draws in the plane.
    points: array<vec4<f32>, 128>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(123) var<storage, read> cutaway_points: CutawayPoints;

/// `MAX_CUTAWAY_POINTS` in `cutaway.rs`.
const MAX_CUTAWAY_POINTS: u32 = 64u;
/// `Cutaway` in `scene_material.rs`.
const CUTAWAY_AROUND_DRAWN: u32 = 1u;
/// Radius (m) of the hole cut around each point, and the width of its dithered edge.
const CUTAWAY_RADIUS: f32 = 6.0;
const CUTAWAY_EDGE: f32 = 2.0;

/// Below the plane, the haze takes `1 − exp(−depth / HAZE_DEPTH)` of a surface's colour
/// (63 % at this depth, m), and greys what is left by `HAZE_GREY` of that.
const HAZE_DEPTH: f32 = 6.0;
const HAZE_GREY: f32 = 0.8;
/// The haze: dark and cold, a little above the black of space, so the shapes below still
/// show against it.
const HAZE_COLOR: vec3<f32> = vec3(0.0035, 0.0045, 0.008);

/// The waterline: half its width (m), and the light it adds.
const WATERLINE_HALF_WIDTH: f32 = 0.18;
const WATERLINE_COLOR: vec3<f32> = vec3(0.05, 0.045, 0.035);

/// `color` on a surface at height `z` (m): unchanged above the plane, hazed below it.
fn depth_hazed(color: vec3<f32>, z: f32) -> vec3<f32> {
    let haze = 1.0 - exp(min(z, 0.0) / HAZE_DEPTH);
    let grey = vec3(dot(color, vec3(0.2126, 0.7152, 0.0722)));
    let greyed = mix(color, grey, haze * HAZE_GREY);
    return mix(greyed, HAZE_COLOR, haze);
}

/// The light a plating surface at height `z` adds on its waterline: a thin line where it
/// crosses the plane, outlining what blocks ships. Soft over a pixel's footprint, so it
/// doesn't flicker.
fn waterline(z: f32) -> vec3<f32> {
    let pixel = max(fwidth(z), 1e-4);
    let line = 1.0 - smoothstep(WATERLINE_HALF_WIDTH, WATERLINE_HALF_WIDTH + pixel, abs(z));
    return WATERLINE_COLOR * line;
}

/// Whether an overhang (`cutaway`, `Cutaway` as the shader reads it) drops its pixel at
/// `world` (`pixel` on screen) in view `view_index`: where the ray from the camera through
/// it meets the plane within `CUTAWAY_RADIUS` of something the view draws there, it is
/// dithered away, softly over `CUTAWAY_EDGE`. Never in a shadow pass (the star's view is
/// orthographic, a lamp's lies below every overhang), so it still casts its whole shadow.
/// Every pass that draws it must drop the same pixels.
fn cut_away(cutaway: u32, view_index: u32, world: vec3<f32>, pixel: vec2<f32>) -> bool {
    if cutaway != CUTAWAY_AROUND_DRAWN || world.z <= 0.0 {
        return false;
    }
    let orthographic = view.clip_from_view[3][3] == 1.0;
    let eye = view.world_position;
    if orthographic || eye.z <= world.z {
        return false;
    }
    let ground = eye.xy + (world.xy - eye.xy) * (eye.z / (eye.z - world.z));
    let first = view_index * MAX_CUTAWAY_POINTS;
    let count = min(cutaway_points.counts[view_index].x, MAX_CUTAWAY_POINTS);
    var nearest = 1e30;
    for (var i = 0u; i < count; i++) {
        let offset = cutaway_points.points[first + i].xy - ground;
        nearest = min(nearest, dot(offset, offset));
    }
    let opacity = smoothstep(CUTAWAY_RADIUS - CUTAWAY_EDGE, CUTAWAY_RADIUS, sqrt(nearest));
    return opacity <= dither_threshold(pixel);
}
