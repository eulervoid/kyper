// The media grid (see `media_grid.rs`): per view, the light reaching each texel of a grid
// around its camera, at a few heights, for the media to read. One dispatch per view, after
// its shadow passes: z = a height layer, the last z the sight layer.
import super::slice_visibility::{lamp_shown, lamp_clear, lamp_spill, in_sight};
import super::media::drawn_over;
import super::fog_shade::{fog_transmittance, star_through_fog};

/// Heights the haze's starlight is averaged over (`haze.rs`).
const HAZE_HEIGHTS: u32 = 20u;

/// `GpuMediaGridView` in `media_grid.rs`.
struct MediaGridView {
    /// World texel coordinate of the grid's lower-left texel.
    origin_texel: vec2<i32>,
    texel_size: f32,
    /// Which view this is: its byte of a lamp's faintness, its sight row.
    view_index: u32,
    /// Its first layer of the grid texture.
    first_layer: u32,
    lamp_count: u32,
    /// Height (m) of the lowest layer, and between layers.
    bottom: f32,
    layer_step: f32,
    /// Height layers (the sight layer follows them).
    heights: u32,
    /// Side (texels) of the blocks lit as one: 1, or 2 in eco mode (`GraphicsMode`). The
    /// origin lies on a block corner. The sight layer stays per texel.
    block: u32,
    /// The grid's first workgroup (along x and y) that is lit: the dispatch covers only what
    /// the view shows.
    first_workgroup: vec2<u32>,
    /// The view's camera.
    camera: vec3<f32>,
    /// `HazeLooks`: the slab's thickness (m), and how much each height counts, from the lowest
    /// up, 1 all together.
    haze_thickness: f32,
    haze_weights: array<vec4<f32>, HAZE_HEIGHTS / 4>,
}

/// `GpuMediaLamp` in `media_grid.rs`: a Bevy point or spot light of ours.
struct MediaLamp {
    position: vec3<f32>,
    range: f32,
    /// Its colour times its brightness at 1 m (`kyper_sim::Lamp::intensity`).
    color: vec3<f32>,
    /// Its size (m), which softens the edges of what blocks it.
    radius: f32,
    /// The spot's axis (a unit vector), and Bevy's spot scale and offset: the cone's
    /// attenuation is `saturate(cos × scale + offset)²` (a point light: 0 and 1).
    direction: vec3<f32>,
    cone_scale: f32,
    cone_offset: f32,
    /// The index Bevy gave the light this frame: its slice row and faintness.
    light_id: u32,
    /// `PlaneLamp::softening` (m): no brighter than this far away.
    softening: f32,
}

/// The part of Bevy's `DirectionalLight` (`mesh_view_types.wesl`) the grid reads: the star,
/// the first directional light of the view's lights uniform.
struct DirectionalCascade {
    clip_from_world: mat4x4<f32>,
    texel_size: f32,
    far_bound: f32,
}

struct StarLight {
    cascades: array<DirectionalCascade, constants::MAX_CASCADES_PER_LIGHT>,
    color: vec4<f32>,
    direction_to_light: vec3<f32>,
    flags: u32,
    soft_shadow_size: f32,
    shadow_depth_bias: f32,
    shadow_normal_bias: f32,
    num_cascades: u32,
    cascades_overlap_proportion: f32,
    depth_texture_base_index: u32,
}

/// `DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT` in `mesh_view_types.wesl`.
const SHADOWS_ENABLED: u32 = 1u;

@group(0) @binding(0) var<uniform> grid: MediaGridView;
@group(0) @binding(1) var<storage, read> lamps: array<MediaLamp>;
@group(0) @binding(2) var<uniform> star: StarLight;
@group(0) @binding(3) var star_shadow_map: texture_depth_2d_array;
@group(0) @binding(4) var star_shadow_sampler: sampler_comparison;
@group(0) @binding(5) var media_out: texture_storage_2d_array<rgba16float, write>;

/// Bevy's `getDistanceAttenuation`: inverse square, windowed smoothly to 0 at `range`.
fn distance_attenuation(distance_squared: f32, range: f32) -> f32 {
    let factor = distance_squared / (range * range);
    let window = saturate(1.0 - factor * factor);
    return window * window / max(distance_squared, 1e-4);
}

/// Within this share of its range, a lamp lights the media as brightly as there.
const MEDIA_LAMP_NEAR: f32 = 0.1;

/// How far (m, per m above the plane) a lamp's light fades out behind the edge of what
/// blocks it. Cut off at the edge at every height, it ended in a hard, stepped line in the
/// fog over a rock's slope.
const SPILL_PER_HEIGHT: f32 = 2.0;

/// A workgroup's texels side by side: a tile of the grid at one height.
const TILE_TEXELS: u32 = 8u;
/// Most lamps a tile takes; past them, the rest leave it dark.
const MAX_TILE_LAMPS: u32 = 128u;
/// The lamps whose range reaches the workgroup's tile, gathered by the whole workgroup
/// first, so each texel loops over a few lamps instead of all of them.
var<workgroup> tile_lamps: array<u32, MAX_TILE_LAMPS>;
var<workgroup> tile_lamp_count: atomic<u32>;

/// The lamps' light at `point`, in their colours: each as bright as Bevy lights a surface
/// facing it, blocked by the cross-sections as the sim blocks it, as much of it as the view
/// draws (`lamp_shown`), and dimmed by the fog it crosses.
fn lamps_light(point: vec3<f32>, tile_lamp_total: u32) -> vec3<f32> {
    var total = vec3(0.0);
    for (var i = 0u; i < tile_lamp_total; i++) {
        let lamp = lamps[tile_lamps[i]];
        let offset = point - lamp.position;
        let distance_squared = dot(offset, offset);
        if distance_squared >= lamp.range * lamp.range {
            continue;
        }
        let cos_angle = dot(offset, lamp.direction) * inverseSqrt(max(distance_squared, 1e-8));
        let cone = saturate(cos_angle * lamp.cone_scale + lamp.cone_offset);
        // Softened like the sim's lamp, and near the lamp no brighter than a tenth of its
        // range away, nor than its height above the plane away: the sim's lamps are shaped to
        // light the plane (a headlight is hundreds of times as bright 1 m out), and the fog
        // around a lamp would glow over everything near it, its own ship too.
        let near = max(max(point.z, 0.0), MEDIA_LAMP_NEAR * lamp.range);
        let lit_distance_squared =
            max(distance_squared + lamp.softening * lamp.softening, near * near);
        let brightness = distance_attenuation(lit_distance_squared, lamp.range) * cone * cone
            * lamp_shown(lamp.light_id, grid.view_index, point.xy, vec3(0.0), 0u);
        if brightness < 1e-4 {
            continue;
        }
        var reach = lamp_clear(lamp.light_id, lamp.position.xy, lamp.radius, point.xy, 0u);
        if point.z > 0.0 && reach < 1.0 {
            reach = max(reach, lamp_spill(lamp.light_id, lamp.position.xy, point.xy, SPILL_PER_HEIGHT * point.z));
        }
        if reach <= 0.0 {
            continue;
        }
        total += lamp.color * brightness * reach * fog_transmittance(lamp.position.xy, point.xy);
    }
    return total;
}

/// Spacing (m) of the star shadow taps around a texel's point: about a texel, so the grid
/// blurs the shadow's edge rather than aliasing it.
const STAR_TAP_SPACING: f32 = 0.12;

/// The share of the star's light the rocks let through to `point`, from the view's star
/// shadow map (its first cascade, the only one), four taps around it. 1 outside the map.
fn star_unshadowed(point: vec3<f32>) -> f32 {
    if (star.flags & SHADOWS_ENABLED) == 0u || star.num_cascades == 0u {
        return 1.0;
    }
    let taps = array(vec2(-1.0, -1.0), vec2(1.0, -1.0), vec2(-1.0, 1.0), vec2(1.0, 1.0));
    var lit = 0.0;
    for (var i = 0; i < 4; i++) {
        lit += star_unshadowed_tap(point + vec3(taps[i] * 0.5 * STAR_TAP_SPACING, 0.0));
    }
    return lit * 0.25;
}

/// As `star_unshadowed`, from one tap at `point`, for a star that casts shadows.
fn star_unshadowed_tap(point: vec3<f32>) -> f32 {
    return star_unshadowed_at(star_shadow_position(point));
}

/// Where the star shadow map holds `point`: xy its place in the map (-1..1), z its depth. The
/// star's rays are parallel, so this is linear in `point`.
fn star_shadow_position(point: vec3<f32>) -> vec3<f32> {
    let biased = point + star.shadow_depth_bias * star.direction_to_light;
    return (star.cascades[0].clip_from_world * vec4(biased, 1.0)).xyz;
}

/// As `star_unshadowed_tap`, at a `star_shadow_position`.
fn star_unshadowed_at(position: vec3<f32>) -> f32 {
    if any(abs(position.xy) > vec2(1.0)) || position.z < 0.0 || position.z > 1.0 {
        return 1.0;
    }
    let uv = position.xy * vec2(0.5, -0.5) + vec2(0.5);
    let layer = i32(star.depth_texture_base_index);
    return textureSampleCompareLevel(star_shadow_map, star_shadow_sampler, uv, layer, position.z);
}

/// The star's light in the haze where the view draws it over `point` of the plane (0..1):
/// the average over the heights of its slab that the view ray crosses, by their weights
/// (`HazeLooks`), dimmed by the fog.
///
/// In a slab 3 m thick, each height shifts a shadow by about 1.2 m against the next, which the
/// shadow map's filtering (a texel of 5 cm, stretched 8 times by the low star) and the spread
/// of the taps blend into one fade.
fn haze_starlight(point: vec2<f32>) -> f32 {
    let on_plane = vec3(point, 0.0);
    var lit = 1.0;
    if (star.flags & SHADOWS_ENABLED) != 0u && star.num_cascades != 0u {
        // The slab's upper face and a texel's sides in the shadow map, from the point.
        let middle = star_shadow_position(on_plane);
        let to_top = star_shadow_position(drawn_over(grid.camera, on_plane, 0.5 * grid.haze_thickness)) - middle;
        let texel_x = star_shadow_position(on_plane + vec3(grid.texel_size, 0.0, 0.0)) - middle;
        let texel_y = star_shadow_position(on_plane + vec3(0.0, grid.texel_size, 0.0)) - middle;
        lit = 0.0;
        for (var i = 0u; i < HAZE_HEIGHTS; i++) {
            // From the slab's lower face (-1) to its upper one (1).
            let height = (2.0 * f32(i) + 1.0) / f32(HAZE_HEIGHTS) - 1.0;
            // Spread over the texel (the R2 sequence), so it holds its average.
            let spread = fract(f32(i) * vec2(0.7548777, 0.5698403)) - 0.5;
            let position = middle + height * to_top + spread.x * texel_x + spread.y * texel_y;
            lit += grid.haze_weights[i / 4u][i % 4u] * star_unshadowed_at(position);
        }
    }
    return lit * star_through_fog(on_plane, star.direction_to_light);
}

/// Gathers the lamps whose range reaches the workgroup's tile (`tile_lamps`), each thread
/// testing every 64th lamp; returns how many there are. `workgroup` counts from the grid's
/// origin. Every thread of the workgroup must call it.
fn gather_tile_lamps(workgroup: vec3<u32>, local_index: u32) -> u32 {
    if local_index == 0u {
        atomicStore(&tile_lamp_count, 0u);
    }
    workgroupBarrier();
    if workgroup.z < grid.heights {
        let corner = vec2<f32>(grid.origin_texel + vec2<i32>(workgroup.xy * TILE_TEXELS * grid.block));
        let tile_min = vec3(corner * grid.texel_size, grid.bottom + f32(workgroup.z) * grid.layer_step);
        let tile_max = tile_min + vec3(vec2(f32(TILE_TEXELS * grid.block) * grid.texel_size), 0.0);
        for (var i = local_index; i < grid.lamp_count; i += TILE_TEXELS * TILE_TEXELS) {
            let lamp = lamps[i];
            let offset = lamp.position - clamp(lamp.position, tile_min, tile_max);
            if dot(offset, offset) < lamp.range * lamp.range {
                let slot = atomicAdd(&tile_lamp_count, 1u);
                if slot < MAX_TILE_LAMPS {
                    tile_lamps[slot] = i;
                }
            }
        }
    }
    workgroupBarrier();
    return min(atomicLoad(&tile_lamp_count), MAX_TILE_LAMPS);
}

@compute @workgroup_size(TILE_TEXELS, TILE_TEXELS, 1)
fn fill_media_grid(
    @builtin(local_invocation_id) local_id: vec3<u32>,
    @builtin(workgroup_id) dispatched_workgroup: vec3<u32>,
    @builtin(local_invocation_index) local_index: u32,
) {
    let workgroup = dispatched_workgroup + vec3(grid.first_workgroup, 0u);
    let id = vec3(workgroup.xy * TILE_TEXELS + local_id.xy, workgroup.z);
    let tile_lamp_total = gather_tile_lamps(workgroup, local_index);
    let size = vec2<i32>(textureDimensions(media_out));
    if any(vec2<i32>(id.xy) >= size) || id.z > grid.heights {
        return;
    }
    let block = i32(grid.block);
    let first_texel = vec2<i32>(id.xy) * block;
    let first_world_texel = grid.origin_texel + first_texel;
    let layer = grid.first_layer + id.z;
    if id.z == grid.heights {
        for (var y = 0; y < block; y++) {
            for (var x = 0; x < block; x++) {
                let world_texel = first_world_texel + vec2(x, y);
                let point_xy = (vec2<f32>(world_texel) + 0.5) * grid.texel_size;
                let plane = vec4(in_sight(grid.view_index, point_xy), haze_starlight(point_xy), 0.0, 0.0);
                store_texel(first_texel + vec2(x, y), world_texel, size, layer, plane);
            }
        }
        return;
    }
    let point_xy = (vec2<f32>(first_world_texel) + 0.5 * f32(block)) * grid.texel_size;
    let point = vec3(point_xy, grid.bottom + f32(id.z) * grid.layer_step);
    let star_reach = star_unshadowed(point) * star_through_fog(point, star.direction_to_light);
    let light = vec4(lamps_light(point, tile_lamp_total), star_reach);
    for (var y = 0; y < block; y++) {
        for (var x = 0; x < block; x++) {
            store_texel(first_texel + vec2(x, y), first_world_texel + vec2(x, y), size, layer, light);
        }
    }
}

/// Stores `value` at the grid's `texel` (from its origin), if it lies in the grid.
/// Addressed toroidally by world texel, so readers sample by world XY alone.
fn store_texel(texel: vec2<i32>, world_texel: vec2<i32>, size: vec2<i32>, layer: u32, value: vec4<f32>) {
    if any(texel >= size) {
        return;
    }
    let stored = (world_texel % size + size) % size;
    textureStore(media_out, stored, layer, value);
}
