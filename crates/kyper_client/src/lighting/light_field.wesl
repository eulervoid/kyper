// 2D ray-traced lighting, see `lighting/mod.rs`. Four compute passes over the field:
// draw_occluder_map -> seed_edges -> jump_flood (repeated, halving the step) -> trace_light.
//
// Texel coordinates are field-local (0..size) except in the light and sight textures, which are
// addressed toroidally by world texel so materials can sample it by world XY.

struct LightFieldUniform {
    origin_texel: vec2<i32>,
    texel_size: f32,
    occluder_count: u32,
    star_direction: vec2<f32>,
    tan_elevation: f32,
    max_half_height: f32,
    light_source_count: u32,
    sight_origin: vec2<f32>,
    // 1: trace sight shadows from `sight_origin`; 0: everything is in sight.
    sight_from_ship: u32,
    // Height (m) of the layer the fog clouds fill, from the plane up.
    fog_top: f32,
    // xy = position, zw = cone direction.
    light_source_poses: array<vec4<f32>, 48>,
    // x = pool radius, y = cone range, z = cone half angle, w = brightness.
    light_source_shapes: array<vec4<f32>, 48>,
    // rgb = colour.
    light_source_colors: array<vec4<f32>, 48>,
}

struct Occluder {
    bounds_min: vec2<f32>,
    bounds_max: vec2<f32>,
    half_height: f32,
    first_vertex: u32,
    vertex_count: u32,
}

@group(0) @binding(0) var<uniform> field: LightFieldUniform;
@group(0) @binding(1) var<storage, read> occluders: array<Occluder>;
@group(0) @binding(2) var<storage, read> vertices: array<vec2<f32>>;
@group(0) @binding(3) var occluder_map_out: texture_storage_2d<rg32float, write>;
@group(0) @binding(4) var occluder_map: texture_2d<f32>;
@group(0) @binding(5) var edge_seeds_in: texture_2d<f32>;
@group(0) @binding(6) var edge_seeds_out: texture_storage_2d<rg32float, write>;
@group(0) @binding(7) var<uniform> jump_step: u32;
@group(0) @binding(8) var star_light_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(9) var source_light_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(10) var sight_out: texture_storage_2d<rgba8unorm, write>;
// The fog clouds' blobs (`FogBlob`): xy = centre, z = radius, w = density.
@group(0) @binding(11) var<storage, read> fog_blobs: array<vec4<f32>>;
@group(0) @binding(12) var cloud_shade_out: texture_storage_2d<rgba16float, write>;

/// Marks texels with no hull edge found (yet).
const NO_SEED: vec2<f32> = vec2(-1.0);
/// Start heights of the soft star samples: the plane, then a few depths below it, like
/// the dust sheets they replace. Deeper samples catch longer shadows.
const SOFT_DEPTHS: array<f32, 4> = array(0.0, 0.6, 1.4, 2.4);
const DEEPEST: f32 = 2.4;
/// The tan of the star's angular radius. A ray `d` from where it enters an occluder is
/// partly blocked within `d * STAR_PENUMBRA` of the occluder's top, so a shadow's tip fades
/// out over a length that grows with the shadow's: from about 0.8 to 1.3 times the sim's
/// shadow length at `star_elevation` 0.12, centred on the sim's tip (PLAN §7.4).
const STAR_PENUMBRA: f32 = 0.03;
/// Occluder tops are lit from just above, so an occluder never shadows its own top.
const TOP_OFFSET: f32 = 0.01;
/// Star and light-source rays. Few marches come near it (a default field at 1280² and
/// `star_elevation` 0.12: star rays take 14–20 steps on average, 0.5–3 % more than 96, under
/// 0.02 % reach 192), so it doesn't bound the cost: 96 timed the same. The long ones graze
/// along a rock edge at half-texel steps, and cutting them flips hard shadow texels (dozens
/// to over a hundred a frame at 96, still some at 128), so the shadow would leave the sim's.
const MAX_MARCH_STEPS: i32 = 192;

fn in_field(texel: vec2<i32>, size: vec2<u32>) -> bool {
    return all(texel >= vec2(0)) && all(texel < vec2<i32>(size));
}

fn texel_center(texel: vec2<i32>) -> vec2<f32> {
    return (vec2<f32>(field.origin_texel + texel) + 0.5) * field.texel_size;
}

fn texel_at(point: vec2<f32>) -> vec2<i32> {
    return vec2<i32>(floor(point / field.texel_size)) - field.origin_texel;
}

/// Marks texels no occluder covers in the occluder map.
const NO_OCCLUDER: i32 = -1;

/// The topmost occluder covering a texel. Rays tell occluders apart by `index`, not by
/// height: touching or overlapping occluders can be as tall as each other, or a ray can pass
/// from one straight into the next.
struct TexelOccluder {
    half_height: f32,
    /// Into `occluders`; `NO_OCCLUDER` (with `half_height` 0) in open space.
    index: i32,
}

fn occluder_at(texel: vec2<i32>) -> TexelOccluder {
    let texel_occluder = textureLoad(occluder_map, texel, 0);
    return TexelOccluder(texel_occluder.r, i32(texel_occluder.g));
}

fn inside_convex(point: vec2<f32>, occluder: Occluder) -> bool {
    for (var i = 0u; i < occluder.vertex_count; i++) {
        let a = vertices[occluder.first_vertex + i];
        let b = vertices[occluder.first_vertex + (i + 1u) % occluder.vertex_count];
        let edge = b - a;
        let to_point = point - a;
        if edge.x * to_point.y - edge.y * to_point.x < 0.0 {
            return false;
        }
    }
    return occluder.vertex_count > 0u;
}

@compute @workgroup_size(8, 8, 1)
fn draw_occluder_map(@builtin(global_invocation_id) id: vec3<u32>) {
    let texel = vec2<i32>(id.xy);
    let point = texel_center(texel);
    var top = TexelOccluder(0.0, NO_OCCLUDER);
    for (var i = 0u; i < field.occluder_count; i++) {
        let occluder = occluders[i];
        if any(point < occluder.bounds_min) || any(point > occluder.bounds_max) {
            continue;
        }
        if occluder.half_height > top.half_height && inside_convex(point, occluder) {
            top = TexelOccluder(occluder.half_height, i32(i));
        }
    }
    textureStore(occluder_map_out, texel, vec4(top.half_height, f32(top.index), 0.0, 0.0));
}

/// Texels on either side of a hull edge seed the distance field, also between touching
/// occluders.
@compute @workgroup_size(8, 8, 1)
fn seed_edges(@builtin(global_invocation_id) id: vec3<u32>) {
    let texel = vec2<i32>(id.xy);
    let index = occluder_at(texel).index;
    var on_edge = false;
    let neighbours = array(vec2(1, 0), vec2(-1, 0), vec2(0, 1), vec2(0, -1));
    for (var i = 0; i < 4; i++) {
        let neighbour = texel + neighbours[i];
        if in_field(neighbour, textureDimensions(occluder_map)) && occluder_at(neighbour).index != index {
            on_edge = true;
        }
    }
    let seed = select(NO_SEED, vec2<f32>(texel), on_edge);
    textureStore(edge_seeds_out, texel, vec4(seed, 0.0, 0.0));
}

@compute @workgroup_size(8, 8, 1)
fn jump_flood(@builtin(global_invocation_id) id: vec3<u32>) {
    let texel = vec2<i32>(id.xy);
    let here = vec2<f32>(texel);
    var best = NO_SEED;
    var best_distance = 1e20;
    for (var y = -1; y <= 1; y++) {
        for (var x = -1; x <= 1; x++) {
            let neighbour = texel + vec2(x, y) * i32(jump_step);
            if !in_field(neighbour, textureDimensions(edge_seeds_in)) {
                continue;
            }
            let seed = textureLoad(edge_seeds_in, neighbour, 0).xy;
            if seed.x < 0.0 {
                continue;
            }
            let offset = seed - here;
            let distance = dot(offset, offset);
            if distance < best_distance {
                best_distance = distance;
                best = seed;
            }
        }
    }
    textureStore(edge_seeds_out, texel, vec4(best, 0.0, 0.0));
}

/// A safe march step (m) from this texel: the distance to the nearest hull edge, less a
/// texel for the edge's own width, but at least half a texel.
fn safe_step(texel: vec2<i32>) -> f32 {
    let seed = textureLoad(edge_seeds_in, texel, 0).xy;
    var distance = 1e6;
    if seed.x >= 0.0 {
        distance = (length(seed - vec2<f32>(texel)) - 1.0) * field.texel_size;
    }
    return max(distance, 0.5 * field.texel_size);
}

/// The share of the star's disc a ray sees past an occluder top it is `below_top` under
/// (negative: above it), `distance` from where it entered: 0 well below, 1 well above.
fn penumbra_lit(below_top: f32, distance: f32) -> f32 {
    let half_width = max(distance * STAR_PENUMBRA, 1e-4);
    return 1.0 - smoothstep(-half_width, half_width, below_top);
}

struct StarLight {
    /// Stored in `star_light`.
    light: vec4<f32>,
    /// The star ceiling's penumbra (m, half its width) times `light.w`. Stored in
    /// `source_light.a`, as `star_light` has no channel left.
    ceiling_penumbra: f32,
}

/// Star light at `point`: x = hard (a ray starting at `start_height`, the sim's test),
/// y = soft (the share of `SOFT_DEPTHS` rays that get through, each faded by its
/// penumbra, see `penumbra_lit`), w = 1 if any occluder but
/// the one `point` sits on (`own_index`) is in the star's way at some height, else 0,
/// and z = the star ceiling times w. The star ceiling is the lowest height at which the star
/// reaches `point`. Occluder surfaces compare their own height against it, so a shadow falls
/// across them continuously instead of switching between the answer for their top and the
/// one for the ground beside them.
///
/// Where nothing is in the way there is no ceiling, and z and w are 0: the texture is
/// filtered, so the material divides the filtered z by w to get the ceiling of the blocked
/// texels nearby, and takes w as the share of them. Any stand-in ceiling would blend in and
/// pin the shadow's side edges to the texel grid as stair-steps. The ceiling's penumbra is
/// that of the ray past the occluder that sets the ceiling, premultiplied the same way.
///
/// The sim shadows a point if the ray towards the star enters an occluder within its shadow
/// length `h/2 / tan(elevation)`, i.e. if the ray is still below the occluder's top where it
/// enters. Occluders are prisms from `-h/2` to `h/2`, so a deep ray can also pass beneath one.
fn star_light(point: vec2<f32>, start_height: f32, own_index: i32) -> StarLight {
    let rise = max(field.tan_elevation, 1e-3);
    // Far enough for the deepest ray to leave the penumbra of the tallest occluder.
    let max_distance = (field.max_half_height + DEEPEST) / max(rise - STAR_PENUMBRA, 0.5 * rise);
    var hard_lit = true;
    var soft_lit = array(1.0, 1.0, 1.0, 1.0);
    var previous_index = NO_OCCLUDER;
    var entry_distance = 0.0;
    var blocked = false;
    var ceiling = 0.0;
    var ceiling_penumbra = 0.0;
    // Distance travelled when the ray left its own occluder (none yet: still inside).
    var left_own_occluder_at = select(0.0, -1.0, own_index != NO_OCCLUDER);
    var distance = 0.0;
    for (var i = 0; i < MAX_MARCH_STEPS && distance <= max_distance; i++) {
        let texel = texel_at(point + field.star_direction * distance);
        if !in_field(texel, textureDimensions(occluder_map)) {
            break;
        }
        let occluder = occluder_at(texel);
        if left_own_occluder_at < 0.0 && occluder.index != own_index {
            left_own_occluder_at = distance;
        }
        if occluder.index != NO_OCCLUDER {
            let height = occluder.half_height;
            if occluder.index != previous_index {
                entry_distance = distance;
            }
            let entry_rise = entry_distance * rise;
            if start_height + entry_rise <= height {
                hard_lit = false;
            }
            let inside_own_occluder = left_own_occluder_at < 0.0;
            let near_own_edge = occluder.index == own_index
                && distance - left_own_occluder_at < OWN_OCCLUDER_EXIT_TEXELS * field.texel_size;
            if !inside_own_occluder && !near_own_edge && (!blocked || height - entry_rise > ceiling) {
                ceiling = height - entry_rise;
                ceiling_penumbra = entry_distance * STAR_PENUMBRA;
                blocked = true;
            }
            for (var k = 0; k < 4; k++) {
                let start = -SOFT_DEPTHS[k];
                if start + distance * rise >= -height {
                    let lit = penumbra_lit(height - (start + entry_rise), entry_distance);
                    soft_lit[k] = min(soft_lit[k], lit);
                }
            }
        }
        previous_index = occluder.index;
        distance += safe_step(texel);
    }
    var soft = 0.0;
    for (var k = 0; k < 4; k++) {
        soft += 0.25 * soft_lit[k];
    }
    let blocked_share = select(0.0, 1.0, blocked);
    return StarLight(
        vec4(select(0.0, 1.0, hard_lit), soft, ceiling * blocked_share, blocked_share),
        ceiling_penumbra * blocked_share,
    );
}

/// How far (in texels) past its own occluder's edge a ray from an occluder top still
/// ignores that occluder. A ray leaving at a shallow angle runs along the texel staircase
/// of the edge and can dip back into it, which showed up as dotted dark streaks on lit rocks.
const OWN_OCCLUDER_EXIT_TEXELS: f32 = 3.0;

/// Whether an occluder lies between `point` and a light (or ship) `distance` away in
/// `direction`, within `max_steps` march steps (past them, it isn't). An occluder `point`
/// sits on (an occluder top) doesn't count: its top faces the light.
fn occluder_between(point: vec2<f32>, direction: vec2<f32>, distance: f32, max_steps: i32) -> bool {
    let own_index = occluder_at(texel_at(point)).index;
    // Distance travelled when the ray left its own occluder (none yet: still inside).
    var left_own_occluder_at = select(0.0, -1.0, own_index != NO_OCCLUDER);
    var travelled = 0.0;
    for (var i = 0; i < max_steps && travelled < distance; i++) {
        let texel = texel_at(point + direction * travelled);
        if !in_field(texel, textureDimensions(occluder_map)) {
            return false;
        }
        let index = occluder_at(texel).index;
        if left_own_occluder_at < 0.0 && index != own_index {
            left_own_occluder_at = travelled;
        }
        if index != NO_OCCLUDER {
            let inside_own_occluder = left_own_occluder_at < 0.0;
            let near_own_edge = index == own_index
                && travelled - left_own_occluder_at < OWN_OCCLUDER_EXIT_TEXELS * field.texel_size;
            if !inside_own_occluder && !near_own_edge {
                return true;
            }
        }
        travelled += safe_step(texel);
    }
    return false;
}

// The pool and cone shape, `falloff` and `light_sources` mirror the sim's
// `LightSource::brightness_at` (`kyper_sim::light`), which conceals by the same brightness
// (PLAN §7.3): change both together.

/// How far past the sim's nominal range (as a multiple of it) light fades out.
const POOL_FADE_FACTOR: f32 = 1.6;
const POOL_BRIGHTNESS: f32 = 0.6;
/// Share of the pool radius within which the pool stays near full brightness.
const POOL_CORE: f32 = 0.5;
const CONE_FADE_FACTOR: f32 = 1.8;
/// The cone's sides soften from this share of the sim's half angle to past it.
const CONE_CORE: f32 = 0.5;
const CONE_EDGE: f32 = 1.3;
const CONE_BRIGHTNESS: f32 = 1.5;
/// Distance (m) over which a cone builds up, so it doesn't add to the pool at the source.
const CONE_EMERGE: f32 = 3.0;

/// Smooth falloff from 1 at the light to 0 at `fade_distance`, flat near the light and
/// with no visible step where it ends.
fn falloff(distance: f32, fade_distance: f32) -> f32 {
    let x = saturate(distance / fade_distance);
    let window = 1.0 - x * x;
    return window * window;
}

/// Light from the light sources' pools and cones, in their colours. Both fade smoothly to
/// zero a little past their nominal range; the sim counts a point as lit by how bright
/// they are there.
fn light_sources(point: vec2<f32>) -> vec3<f32> {
    var total = vec3(0.0);
    for (var i = 0u; i < field.light_source_count; i++) {
        let pose = field.light_source_poses[i];
        let shape = field.light_source_shapes[i];
        let pool_radius = shape.x;
        let cone_range = shape.y;
        let cone_half_angle = shape.z;
        let offset = point - pose.xy;
        let distance = length(offset);
        var brightness = 0.0;
        if pool_radius > 0.0 {
            // The pool peaks at the source and falls off like a point light (inverse
            // square, softened within the core), windowed to zero.
            let core = POOL_CORE * pool_radius;
            let pool_shape = 1.0 / (1.0 + (distance * distance) / (core * core));
            brightness += POOL_BRIGHTNESS * pool_shape * falloff(distance, pool_radius * POOL_FADE_FACTOR);
        }
        if cone_range > 0.0 {
            let direction = pose.zw;
            let angle = abs(atan2(direction.x * offset.y - direction.y * offset.x, dot(direction, offset)));
            let across = 1.0 - smoothstep(CONE_CORE * cone_half_angle, CONE_EDGE * cone_half_angle, angle);
            let emerging = smoothstep(0.0, CONE_EMERGE, distance);
            brightness += CONE_BRIGHTNESS * across * emerging * falloff(distance, cone_range * CONE_FADE_FACTOR);
        }
        brightness *= shape.w;
        if brightness > 1e-3 && !occluder_between(point, -offset / max(distance, 1e-6), distance, MAX_MARCH_STEPS) {
            total += brightness * fog_transmittance(point, pose.xy) * field.light_source_colors[i].rgb;
        }
    }
    return total;
}

/// Light the fog clouds take away, per metre of fog at density 1 (optical depth). A blob
/// holds 32/35 of its radius times its density along a line through its centre, so a
/// headlight across a dense patch keeps about a quarter of its light, and the plane under
/// a heap's core gets a quarter to a half of the starlight.
const FOG_ABSORPTION: f32 = 0.12;

/// The fog clouds' density integrated along the segment from `start` to `end`, in closed
/// form per blob (`FogBlob::density_along` in `kyper_sim::fog`): exact at any length, with
/// no steps to miss a thin cloud.
fn fog_depth(start: vec2<f32>, end: vec2<f32>) -> f32 {
    let length = distance(start, end);
    if length < 1e-6 {
        return 0.0;
    }
    let direction = (end - start) / length;
    var depth = 0.0;
    for (var i = 0u; i < arrayLength(&fog_blobs); i++) {
        let blob = fog_blobs[i];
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
    return depth;
}

fn fog_antiderivative(x: f32, w2: f32) -> f32 {
    let x2 = x * x;
    return x * (w2 * w2 * w2 - x2 * (w2 * w2 - x2 * (0.6 * w2 - x2 / 7.0)));
}

/// The share of the light the fog clouds let through along a segment.
fn fog_transmittance(start: vec2<f32>, end: vec2<f32>) -> f32 {
    return exp(-FOG_ABSORPTION * fog_depth(start, end));
}

/// Sight rays reach across the whole field, so they get more steps than light rays: a ray
/// grazing a rock steps by half a texel along it. One that runs out counts as in sight.
const MAX_SIGHT_STEPS: i32 = 384;

/// Whether the view's ship has a line of sight to `point` (PLAN §7.3): no occluder lies
/// between them (the sim's `blocked_by_occluder`, marched in the plane). The sim's sensor
/// radius, within which the ship sees through rocks too, is left out: its hard edge cut the
/// sight shadows off in a ring around the ship. Everything is in sight without a ship to see
/// from.
fn in_sight(point: vec2<f32>) -> bool {
    if field.sight_from_ship == 0u {
        return true;
    }
    let offset = field.sight_origin - point;
    let distance = length(offset);
    return !occluder_between(point, offset / max(distance, 1e-6), distance, MAX_SIGHT_STEPS);
}

@compute @workgroup_size(8, 8, 1)
fn trace_light(@builtin(global_invocation_id) id: vec3<u32>) {
    let texel = vec2<i32>(id.xy);
    let point = texel_center(texel);
    // Inside an occluder, light the occluder's top; elsewhere, the plane.
    let own = occluder_at(texel);
    let start_height = select(0.0, own.half_height + TOP_OFFSET, own.index != NO_OCCLUDER);
    let star = star_light(point, start_height, own.index);
    let sources = light_sources(point);
    let size = vec2<i32>(textureDimensions(star_light_out));
    let light_texel = ((field.origin_texel + texel) % size + size) % size;
    textureStore(star_light_out, light_texel, star.light);
    textureStore(source_light_out, light_texel, vec4(sources, star.ceiling_penumbra));
    textureStore(sight_out, light_texel, vec4(select(0.0, 1.0, in_sight(point)), 0.0, 0.0, 0.0));
    // The star's ray rises through the fog's layer: count the fog it crosses until it is
    // above the layer's top.
    let fog_reach = max(field.fog_top - start_height, 0.0) / max(field.tan_elevation, 1e-3);
    let star_through_fog = fog_transmittance(point, point + field.star_direction * fog_reach);
    textureStore(cloud_shade_out, light_texel, vec4(star_through_fog, 0.0, 0.0, 0.0));
}
