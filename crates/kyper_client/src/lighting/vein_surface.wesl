// The substance that runs through a rock, where it shows on its surface (`crate::substances`):
// seams of metal, shards of crystal or liquid standing in the cracks. The stone comes first, so
// nothing here glows: what is there shows by how it takes the light, and each kind by its shape as
// much as by its colour.
import bevy_pbr::render::{mesh_functions, pbr_types::PbrInput};
import super::rock_surface::{slope_of, ROCK_PERIOD, TURN};

/// `VeinParams` in `scene_material.rs`.
struct VeinParams {
    kind: u32,
    richness: f32,
    width: f32,
    coverage: f32,
    shard_share: f32,
    sheen: f32,
}

/// `VeinParams::kind`; 0 for a bare rock.
const NO_VEINS: u32 = 0u;
const BRACK: u32 = 1u;
const HALCENE: u32 = 2u;

/// Cells of the cell texture along `ROCK_PERIOD` (`CRACK_CELLS` in `rock_texture.rs`).
const CELLS: f32 = 5.0;
/// The distance to a cell's edge grows up to this fast, in cells per cell crossed.
const EDGE_SLOPE: f32 = 2.0;
/// The narrowest vein (half its width, share of a cell) the texture's texels hold without gaps.
/// Finer ones are drawn this wide and fainter instead.
const FINEST_VEIN: f32 = 0.05;
/// How far (m) the veins wander off the cells' straight edges.
const WARP: f32 = 1.6;
/// How much farther over the rock they grow for each step in richness.
const COVERAGE_PER_RICHNESS: f32 = 0.2;
/// The shards are cells of a finer pattern, this much smaller than the veins', and this much
/// longer than wide.
const SHARD_SCALE: f32 = 4.2;
const SHARD_STRETCH: f32 = 0.38;

/// What a substance is like at a point of the surface.
struct Vein {
    /// How much of the surface is it (0..1).
    cover: f32,
    color: vec3<f32>,
    /// How its height rises, in source space.
    slope: vec3<f32>,
    metallic: f32,
    roughness: f32,
    reflectance: f32,
}

/// `rock` with its veins, at `source` (source-space position, m) of a face with `smooth_normal`.
fn vein_surface(
    rock: PbrInput,
    smooth_normal: vec3<f32>,
    source: vec3<f32>,
    instance_index: u32,
    veins: VeinParams,
    grain_texture: texture_3d<f32>,
    cell_texture: texture_3d<f32>,
    cell_slope_texture: texture_3d<f32>,
    smp: sampler,
) -> PbrInput {
    let wander = textureSample(grain_texture, smp, source / ROCK_PERIOD * 0.7 + 0.21);
    let at = (source + (wander.rgb - 0.5) * WARP) / ROCK_PERIOD;
    let cells = textureSample(cell_texture, smp, at);
    let slopes = textureSample(cell_slope_texture, smp, at);
    let streaks = textureSample(grain_texture, smp, at * vec3(2.3, 2.3, 9.0));
    let shard_at = TURN * at * vec3(1.0, SHARD_STRETCH, 1.0) * SHARD_SCALE + 0.43;
    let shards = textureSample(cell_texture, smp, shard_at);
    // Half a pixel, as a distance to a cell's edge. From the position, not from the distance
    // itself, whose slope turns around in the middle of a vein.
    let half_pixel = 0.5 * length(fwidth(source)) * CELLS / ROCK_PERIOD * EDGE_SLOPE;

    // How thickly it grows here: nothing on the bare stretches, thinning out towards them.
    // Richer rocks have more of it, in wider veins.
    let bare = 1.0 - veins.coverage - COVERAGE_PER_RICHNESS * (veins.richness - 1.0);
    let growth = smoothstep(bare, bare + 0.25, cells.g);
    let width = veins.width * veins.richness * growth * mix(0.15, 1.85, smoothstep(0.3, 0.7, wander.a));

    var vein: Vein;
    if veins.kind == BRACK {
        // Seams of metal, streaked along their length.
        vein.cover = line_cover(cells.r, width, half_pixel);
        vein.color = mix(vec3(0.13, 0.185, 0.17), vec3(0.46, 0.57, 0.53), smoothstep(0.38, 0.62, streaks.a));
        vein.slope = slope_of(streaks) * 0.8;
        vein.metallic = 0.75;
        vein.roughness = 0.36;
        vein.reflectance = 0.5;
    } else if veins.kind == HALCENE {
        // Shards in clusters along a pale hairline, each lying its own way, so some catch the light.
        let blur = max(half_pixel * SHARD_SCALE, 0.05);
        let near_vein = 1.0 - smoothstep(0.12, 0.3, cells.r);
        let grows = step(1.0 - veins.shard_share * veins.richness, shards.b) * near_vein * smoothstep(0.1, 0.5, growth);
        let shard = grows * smoothstep(0.08 - blur, 0.08 + blur, shards.r);
        // A dark seat round each, so it stands out from pale lumps of stone.
        let face = smoothstep(0.12, 0.12 + 2.0 * blur, shards.r);
        let hairline = 0.45 * line_cover(cells.r, width * 0.3, half_pixel);
        vein.cover = max(shard, hairline);
        vein.color = mix(vec3(0.68, 0.57, 0.42), vec3(0.98, 0.9, 0.76), shards.a) * mix(0.4, 1.1, max(face, 1.0 - shard));
        let lie = vec3(shards.a, fract(shards.a * 7.0), fract(shards.b * 13.0)) - 0.5;
        vein.slope = lie * 1.5 * shard;
        vein.metallic = 0.0;
        vein.roughness = 0.2;
        vein.reflectance = 0.7;
    } else {
        // Liquid standing in the cracks, wider than a seam, bulging up between their edges.
        // How wide depends less on how rich the rock is: dark on dark stone, a fine line would be lost.
        let pool = width * 1.7 / sqrt(veins.richness);
        vein.cover = line_cover(cells.r, pool, half_pixel);
        let edge = smoothstep(0.3, 1.0, cells.r / max(pool, 0.001));
        vein.color = mix(vec3(0.055, 0.05, 0.06), vec3(0.23, 0.2, 0.27), edge);
        vein.slope = -slope_of(slopes) * edge * 1.3;
        vein.metallic = 0.7;
        vein.roughness = 0.14;
        vein.reflectance = 0.8;
    }

    // Source space turns with the rock.
    let world_slope = (mesh_functions::get_world_from_local(instance_index) * vec4(vein.slope, 0.0)).xyz;
    let along_surface = world_slope - dot(world_slope, smooth_normal) * smooth_normal;
    let vein_normal = normalize(smooth_normal - along_surface);

    var surface = rock;
    let material = rock.material;
    surface.N = normalize(mix(rock.N, vein_normal, vein.cover));
    surface.material.base_color = vec4(mix(material.base_color.rgb, vein.color, vein.cover), material.base_color.a);
    surface.material.metallic = mix(material.metallic, vein.metallic, vein.cover);
    surface.material.perceptual_roughness = mix(material.perceptual_roughness, vein.roughness, vein.cover);
    surface.material.reflectance = mix(material.reflectance, vec3(vein.reflectance), vein.cover);
    // A little of its own, so it isn't lost in a star shadow.
    surface.material.emissive = vec4(vein.color * vein.cover * veins.sheen, material.emissive.a);
    return surface;
}

/// How much of the pixel a line `width` to either side of the cells' edges covers, at
/// `edge_distance` from one. Never drawn finer than the pixels and the texels can hold, but
/// fainter by as much, so a fine one neither flickers nor breaks up into dashes.
fn line_cover(edge_distance: f32, width: f32, half_pixel: f32) -> f32 {
    let drawn_width = max(width, max(half_pixel, FINEST_VEIN));
    let blur = max(half_pixel, 0.02);
    return (1.0 - smoothstep(drawn_width - blur, drawn_width + blur, edge_distance)) * width / drawn_width;
}
