// What a point in the world sees of the plane's cross-sections, from the slice visibility
// rows (`slice_rows.rs`): whether the view's ship sees it (fog of war) and how much of each
// lamp reaches it. Every material that draws things in the world binds the rows at 120 and
// 121 (`SceneBuffers`), and so does the media grid's pass, which has no Bevy view: keep
// this free of Bevy's bindings (`view_index` in `visibility.wesl` reads the view). Import
// from here, don't copy.

/// `GpuSliceView` in `slice_rows.rs`.
struct SliceView {
    camera: vec2<f32>,
    sight_origin: vec2<f32>,
    /// First direction of its sight row in `slice_rows`, `NO_ROW` without one.
    sight_row: u32,
}

/// `GpuLampSlice` in `slice_rows.rs`: per Bevy light (its clustered index).
struct LampSlice {
    position: vec2<f32>,
    /// First direction of its row in `slice_rows`, `NO_ROW` if not a lamp of ours.
    row: u32,
    /// The occluder id of the body it is fixed to (0 for none).
    occluder: u32,
    /// `PlaneLamp::softening` (m).
    softening: f32,
}

/// `GpuOcclusionLooks` in `slice_rows.rs`: how things out of sight look (`OcclusionLooks`).
struct OcclusionLooks {
    /// rgb the veil's colour, a the cover.
    veil: vec4<f32>,
    /// rgb the edge's colour, a its width (px).
    edge: vec4<f32>,
    /// rgb the hatching's and dots' colour, a their spacing (m).
    pattern: vec4<f32>,
    /// rgb the tint of things out of sight, a the dots' radius (px).
    tint: vec4<f32>,
    style: u32,
    saturation: f32,
    brightness: f32,
}

/// `GpuSliceLamps` in `slice_rows.rs`.
struct SliceLamps {
    view_count: u32,
    views: array<SliceView, 2>,
    lamps: array<LampSlice, 256>,
    occlusion: OcclusionLooks,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(120) var<storage, read> slice_lamps: SliceLamps;
// x = distance (m) to the first cross-section, y = its occluder id (0: none).
@group(constants::MATERIAL_BIND_GROUP) @binding(121) var<storage, read> slice_rows: array<vec2<f32>>;

/// `MAX_LAMPS`, `NO_ROW`, `LAMP_DIRECTIONS` and `SIGHT_DIRECTIONS` in `slice_rows.rs`.
const MAX_LAMPS: u32 = 256u;
const NO_ROW: u32 = 0xffffffffu;
const LAMP_DIRECTIONS: u32 = 1024u;
const SIGHT_DIRECTIONS: u32 = 4096u;

const TAU: f32 = 6.28318530718;

/// The view whose camera is nearest `eye` (a camera's position): the one that camera
/// draws for.
fn view_nearest(eye: vec2<f32>) -> u32 {
    var nearest = 0u;
    var nearest_distance = 1e30;
    for (var i = 0u; i < slice_lamps.view_count; i++) {
        let offset = slice_lamps.views[i].camera - eye;
        let distance = dot(offset, offset);
        if distance < nearest_distance {
            nearest_distance = distance;
            nearest = i;
        }
    }
    return nearest;
}

fn row_entry(first: u32, directions: u32, index: i32) -> vec2<f32> {
    let count = i32(directions);
    return slice_rows[first + u32(((index % count) + count) % count)];
}

/// Whether a row's entry blocks a point `distance` from its origin: a cross-section lies
/// nearer, and not the one of the body the point is on (`own`, 0 for none).
fn blocks(entry: vec2<f32>, distance: f32, own: u32) -> bool {
    let occluder = u32(entry.y + 0.5);
    return occluder != 0u && occluder != own && distance > entry.x;
}

/// How clear the line from a row's origin to a point `offset` from it is (0..1). Between
/// two directions that both hit, the cross-section's edge is taken as the chord between
/// their hits, which is exact for a straight edge, so the boundary stays sharp however
/// close it is looked at; where only one hits (a body's side), it blends over a direction.
fn clear_along(first: u32, directions: u32, offset: vec2<f32>, own: u32) -> f32 {
    let distance = length(offset);
    let angle = atan2(offset.y, offset.x);
    let position = angle / TAU * f32(directions) - 0.5;
    let below = floor(position);
    let blend = position - below;
    let a = row_entry(first, directions, i32(below));
    let b = row_entry(first, directions, i32(below) + 1);
    let blocks_a = blocks(a, distance, own);
    let blocks_b = blocks(b, distance, own);
    if u32(a.y + 0.5) != 0u && u32(a.y + 0.5) == u32(b.y + 0.5) && u32(a.y + 0.5) != own {
        let angle_a = (below + 0.5) / f32(directions) * TAU;
        let angle_b = (below + 1.5) / f32(directions) * TAU;
        let hit_a = vec2(cos(angle_a), sin(angle_a)) * a.x;
        let hit_b = vec2(cos(angle_b), sin(angle_b)) * b.x;
        let edge = hit_b - hit_a;
        let direction = offset / max(distance, 1e-6);
        let denominator = direction.x * edge.y - direction.y * edge.x;
        if abs(denominator) > 1e-6 {
            let chord = (hit_a.x * edge.y - hit_a.y * edge.x) / denominator;
            return select(1.0, 0.0, distance > chord);
        }
    }
    return 1.0 - mix(select(0.0, 1.0, blocks_a), select(0.0, 1.0, blocks_b), blend);
}

/// How things out of sight look (F2).
fn occlusion_looks() -> OcclusionLooks {
    return slice_lamps.occlusion;
}

/// How `color` looks on a thing out of sight: greyer, darker and tinted, by the looks.
fn out_of_sight(color: vec3<f32>) -> vec3<f32> {
    let looks = slice_lamps.occlusion;
    let grey = vec3(dot(color, vec3(0.2126, 0.7152, 0.0722)));
    return mix(grey, color, looks.saturation) * looks.brightness * looks.tint.rgb;
}

/// Whether the view's ship sees `point` (1) or not (0): no cross-section lies between them
/// (the sim's line of sight). Everything is in sight without a ship to see from.
fn in_sight(view_index: u32, point: vec2<f32>) -> f32 {
    return in_sight_past(view_index, point, 0u);
}

/// As `in_sight`, but the body with occluder id `own` hides nothing (0 for none).
fn in_sight_past(view_index: u32, point: vec2<f32>, own: u32) -> f32 {
    let sight = slice_lamps.views[view_index];
    if sight.sight_row == NO_ROW {
        return 1.0;
    }
    return clear_along(sight.sight_row, SIGHT_DIRECTIONS, point - sight.sight_origin, own);
}

/// Taps across a lamp's penumbra, from one side to the other.
const PENUMBRA_TAPS: i32 = 5;

/// The row of Bevy light `light_id` (its clustered index), `NO_ROW` if it isn't a lamp of
/// ours.
fn lamp_row(light_id: u32) -> u32 {
    if light_id >= MAX_LAMPS {
        return NO_ROW;
    }
    return slice_lamps.lamps[light_id].row;
}

/// How much of lamp `light_id`'s light the view draws at `point` (0..1): all of it where the
/// view's ship sees the point, whatever gives the light off and whether the view draws that or
/// not (PLAN §7.3). A point on a body (`own`, its occluder id, 0 for none) is in sight past the
/// body's own cross-section, which would hide all of it. The plane can't tell which of its
/// faces the ship sees: with the lamp in sight too, all of them; else those that, by their
/// `normal`, face the ship, so a light behind a rock doesn't show on top of it.
fn lamp_shown(light_id: u32, view_index: u32, point: vec2<f32>, normal: vec3<f32>, own: u32) -> f32 {
    let sight = slice_lamps.views[view_index];
    if lamp_row(light_id) == NO_ROW || sight.sight_row == NO_ROW {
        return 1.0;
    }
    let seen = in_sight_past(view_index, point, own);
    if own == 0u || seen <= 0.0 {
        return seen;
    }
    let towards = sight.sight_origin - point;
    let facing = smoothstep(0.0, FACING_SOFTNESS, dot(normal.xy, towards) / max(length(towards), 1e-3));
    if facing >= 1.0 {
        return seen;
    }
    return seen * max(facing, lamp_in_sight(light_id, view_index));
}

/// How far (as a cosine) a surface turns towards the view's ship until the ship sees it fully.
const FACING_SOFTNESS: f32 = 0.3;

/// Taps across a lamp to tell whether it is in sight, over this far (m) to either side of it, so
/// its light comes and goes softly as it passes behind an edge.
const LAMP_SIGHT_TAPS: i32 = 5;
const LAMP_SIGHT_REACH: f32 = 1.0;
/// A lamp up to this deep (m) in a cross-section is still in sight: what burns or drills at a
/// rock's face sits partly in it.
const LAMP_SIGHT_SLACK: f32 = 0.5;

/// How much of lamp `light_id` itself the view's ship, which has a sight row, sees (0..1).
fn lamp_in_sight(light_id: u32, view_index: u32) -> f32 {
    let lamp = slice_lamps.lamps[light_id];
    let sight = slice_lamps.views[view_index];
    let offset = lamp.position - sight.sight_origin;
    let distance = length(offset);
    if distance <= LAMP_SIGHT_REACH {
        return 1.0;
    }
    let angle = atan2(offset.y, offset.x);
    let half_angle = LAMP_SIGHT_REACH / distance;
    var seen = 0.0;
    for (var i = 0; i < LAMP_SIGHT_TAPS; i++) {
        let tap = angle + half_angle * (2.0 * f32(i) / f32(LAMP_SIGHT_TAPS - 1) - 1.0);
        let entry = row_entry(sight.sight_row, SIGHT_DIRECTIONS, i32(round(tap / TAU * f32(SIGHT_DIRECTIONS) - 0.5)));
        seen += select(1.0, 0.0, blocks(entry, distance - LAMP_SIGHT_SLACK, lamp.occluder));
    }
    return seen / f32(LAMP_SIGHT_TAPS);
}

/// What turns Bevy's inverse-square falloff of lamp `light_id` into the sim's softened one
/// (`kyper_sim::Lamp`), at `distance_squared` from it: `d² / (d² + softening²)`. 1 for
/// lights that aren't lamps of ours.
fn lamp_softening(light_id: u32, distance_squared: f32) -> f32 {
    if lamp_row(light_id) == NO_ROW {
        return 1.0;
    }
    let softening = slice_lamps.lamps[light_id].softening;
    // Bevy divides by `max(d², 1e-4)`.
    return max(distance_squared, 1e-4) / max(distance_squared + softening * softening, 1e-4);
}

/// How much of lamp `light_id` at `origin`, `size` across (its radius), reaches `point`
/// past the cross-sections (0..1), soft over its penumbra. `own` is the occluder id of the
/// body `point` lies on (0 for none), which never blocks it. Lights that aren't lamps of
/// ours are not blocked.
fn lamp_clear(light_id: u32, origin: vec2<f32>, size: f32, point: vec2<f32>, own: u32) -> f32 {
    let row = lamp_row(light_id);
    if row == NO_ROW {
        return 1.0;
    }
    let offset = point - origin;
    let distance = length(offset);
    // The penumbra: past an edge `edge_distance` from the lamp, it is partly hidden within
    // this angle of the edge, as seen from the lamp.
    let angle = atan2(offset.y, offset.x);
    let nearest = row_entry(row, LAMP_DIRECTIONS, i32(round(angle / TAU * f32(LAMP_DIRECTIONS) - 0.5)));
    let edge_distance = max(nearest.x, 0.1);
    let half_angle = size * max(distance - edge_distance, 0.0) / max(edge_distance * distance, 1e-3);
    if half_angle < 0.5 * TAU / f32(LAMP_DIRECTIONS) {
        return clear_along(row, LAMP_DIRECTIONS, offset, own);
    }
    var clear = 0.0;
    for (var i = 0; i < PENUMBRA_TAPS; i++) {
        let turn = half_angle * (2.0 * f32(i) / f32(PENUMBRA_TAPS - 1) - 1.0);
        let rotated = vec2(
            offset.x * cos(turn) - offset.y * sin(turn),
            offset.x * sin(turn) + offset.y * cos(turn),
        );
        clear += clear_along(row, LAMP_DIRECTIONS, rotated, own);
    }
    return clear / f32(PENUMBRA_TAPS);
}

/// How much of lamp `light_id` at `origin` still reaches `point` past the first
/// cross-section on the way (0..1), fading out over `reach` (m) behind its edge: the
/// cross-sections are cut in the plane, and light above it carries on over a body's slope.
fn lamp_spill(light_id: u32, origin: vec2<f32>, point: vec2<f32>, reach: f32) -> f32 {
    let row = lamp_row(light_id);
    if row == NO_ROW {
        return 1.0;
    }
    let offset = point - origin;
    let distance = length(offset);
    let position = atan2(offset.y, offset.x) / TAU * f32(LAMP_DIRECTIONS) - 0.5;
    let below = floor(position);
    let edges = vec2(
        row_entry(row, LAMP_DIRECTIONS, i32(below)).x,
        row_entry(row, LAMP_DIRECTIONS, i32(below) + 1).x,
    );
    let spill = 1.0 - smoothstep(vec2(0.0), vec2(max(reach, 1e-3)), distance - edges);
    return mix(spill.x, spill.y, position - below);
}
