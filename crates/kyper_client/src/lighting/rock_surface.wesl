// A rock's surface, finer than its mesh: the kind of stone it is of (`Stone` in
// `asteroid_mesh.rs`), put together from the grain, cells and nodules of `RockTextures`. Every
// kind has a structure of its own at three sizes: one that shapes the whole rock, one of about
// a metre, and grain up close; its colour, relief and finish all follow that structure.
// Only a look: the kind says nothing about what is in the rock, crystals do
// (`crystal_surface` in `scene_material.wesl`). So nothing here glows or draws thin lines.
import bevy_pbr::render::{mesh_functions, pbr_types::PbrInput};

/// The rock textures repeat every this many metres of source space, at scale 1.
const ROCK_PERIOD: f32 = 8.0;
/// Texels along each side of them (`ROCK_TEXELS` in `rock_texture.rs`).
const ROCK_TEXELS: f32 = 64.0;
/// The structures are read turned against the axes along which the textures repeat, and against
/// each other, so that no face of a rock shows the same twice.
const TURN: mat3x3<f32> = mat3x3(
    vec3(0.7384, 0.6428, -0.2041),
    vec3(-0.4663, 0.6943, 0.5482),
    vec3(0.4941, -0.3096, 0.8124),
);

/// `Stone::shader_value` in `asteroid_mesh.rs`.
const STONE_CHONDRITE: u32 = 0u;
const STONE_CARBON: u32 = 1u;
const STONE_CRUST: u32 = 2u;
const STONE_LAYERED: u32 = 3u;
const STONE_BRECCIA: u32 = 4u;
const STONE_IRON: u32 = 5u;
const STONE_FROSTED: u32 = 6u;

/// Fresh, broken faces are smoother than the weathered surface by this much.
const CUT_SMOOTHER: f32 = 0.15;
/// How dark the deepest pits and cracks of the grain are.
const PIT_SHADE: f32 = 0.3;

/// What the surface is like at a point.
struct StoneLook {
    /// Against the rocks' base colour.
    color: vec3<f32>,
    /// How its height rises, in source space: tilts the normal.
    slope: vec3<f32>,
    roughness: f32,
    reflectance: f32,
    metallic: f32,
    /// How much of the grain's own relief shows (0..1).
    grain: f32,
}

/// What the reads at a point of the surface have in common.
struct StonePoint {
    /// The mip level that fits the pixel at scale 1.
    level: f32,
    /// The direction the stone lies in: across its beds.
    lie: vec3<f32>,
}

/// A texture's gradient, unpacked.
fn slope_of(texel: vec4<f32>) -> vec3<f32> {
    return texel.rgb * 2.0 - 1.0;
}

/// A gradient read at a turned position, turned back.
fn turned_slope_of(texel: vec4<f32>) -> vec3<f32> {
    return slope_of(texel) * TURN;
}

/// Across the beds of a rock: any way round it, but never so flat that the beds show as one
/// from above. `lie` is one of `STONE_LIES` (`asteroid_mesh.rs`).
fn stone_lie(lie: u32) -> vec3<f32> {
    let around = f32(lie % 16u) * 0.3927;
    let height = f32(lie / 16u) / 15.0 * 1.1 - 0.55;
    return vec3(vec2(cos(around), sin(around)) * sqrt(1.0 - height * height), height);
}

/// `texture` at `scale` times its frequency. By level, so it may be read in branches.
fn read(texture: texture_3d<f32>, smp: sampler, point: StonePoint, at: vec3<f32>, scale: f32) -> vec4<f32> {
    return textureSampleLevel(texture, smp, at * scale / ROCK_PERIOD, point.level + log2(scale));
}

/// `surface` as rock at `source` (source-space position, m), where `packed` holds its kind of
/// stone, how it lies and whether the face is cut (`pack_stone` in `asteroid_mesh.rs`).
fn rock_surface(
    surface: PbrInput,
    source: vec3<f32>,
    packed: u32,
    instance_index: u32,
    grain_texture: texture_3d<f32>,
    cell_texture: texture_3d<f32>,
    cell_slope_texture: texture_3d<f32>,
    nodule_texture: texture_3d<f32>,
    smp: sampler,
) -> PbrInput {
    let is_cut = f32(packed % 2u);
    let kind = (packed / 2u) % 8u;
    var point: StonePoint;
    let pixel = max(length(dpdx(source)), length(dpdy(source)));
    point.level = max(log2(max(pixel, 1e-5) * ROCK_TEXELS / ROCK_PERIOD), 0.0);
    point.lie = stone_lie(packed / 16u);
    let turned = TURN * source;

    // The grain, for every kind: lumps of a metre or so, finer ones, and dust-fine ones up close.
    let coarse = read(grain_texture, smp, point, turned, 1.0);
    let fine = read(grain_texture, smp, point, source + 3.1, 2.7);
    let dust = read(grain_texture, smp, point, turned + 5.7, 9.3);
    // Across the whole rock, stretched to 0..1.
    let broad = smoothstep(0.3, 0.7, read(grain_texture, smp, point, source + 1.9, 0.2).a);
    let height = coarse.a * 0.6 + fine.a * 0.3 + dust.a * 0.1;
    let hollow = 1.0 - smoothstep(0.32, 0.5, height);
    let worn = smoothstep(0.5, 0.7, height);
    // Bends what would be straight.
    let bend = slope_of(coarse) * 0.5 + slope_of(fine) * 0.2;

    var look: StoneLook;
    look.metallic = 0.0;
    look.reflectance = 0.2;
    look.grain = 1.0;
    switch kind {
        case STONE_CARBON: {
            // Round pits of all sizes, and grains that glint between them.
            let pits = read(nodule_texture, smp, point, turned + bend, 1.25);
            let small_pits = read(nodule_texture, smp, point, source, 3.4);
            let pit = max(smoothstep(0.0, 0.5, pits.a), 0.8 * smoothstep(0.0, 0.6, small_pits.a));
            let glints = read(cell_texture, smp, point, turned, 6.5);
            let glint = smoothstep(0.84, 0.9, glints.b) * smoothstep(0.1, 0.25, glints.r) * (1.0 - pit);
            look.color = mix(vec3(0.56, 0.59, 0.66), vec3(0.76, 0.78, 0.83), broad);
            look.color = mix(look.color, vec3(0.34, 0.34, 0.37), pit);
            look.color = mix(look.color, vec3(2.6, 2.7, 2.9), glint);
            look.slope = -turned_slope_of(pits) * 0.8 - slope_of(small_pits) * 0.45;
            look.roughness = mix(mix(0.62, 0.42, worn), 0.95, pit);
            look.roughness = mix(look.roughness, 0.22, glint);
            look.reflectance = mix(0.6, 0.2, pit);
            look.grain = 0.45;
        }
        case STONE_CRUST: {
            // Plates of dark crust, cells of the pattern, over rusty stone.
            let at = source + bend * 0.8;
            let plates = read(cell_texture, smp, point, at, 0.8);
            let slopes = read(cell_slope_texture, smp, point, at, 0.8);
            // Whole plates have fallen off, more of them on some sides of the rock.
            let kept = smoothstep(0.0, 0.12, plates.b - mix(-0.1, 0.4, broad));
            let plate = kept * smoothstep(0.1, 0.17, plates.r);
            let rim = kept * (1.0 - smoothstep(0.12, 0.34, plates.r));
            let rust = mix(vec3(1.25, 0.9, 0.68), vec3(0.85, 0.6, 0.47), smoothstep(0.35, 0.6, coarse.a));
            look.color = mix(rust, vec3(0.36, 0.31, 0.3) * mix(0.75, 1.35, plates.a), plate);
            look.slope = slope_of(slopes) * rim * 0.75;
            look.roughness = mix(0.97, mix(0.55, 0.38, worn), plate);
            look.reflectance = mix(0.1, 0.6, plate);
            look.grain = mix(1.0, 0.4, plate);
        }
        case STONE_LAYERED: {
            // Beds are cells crossed by a line, so no two are alike.
            let across = dot(source, point.lie) + (broad - 0.5) * 2.4 + (coarse.a - 0.5) * 0.9;
            let line = TURN[0];
            let beds = read(cell_texture, smp, point, line * across, 1.3);
            let slopes = read(cell_slope_texture, smp, point, line * across, 1.3);
            let thin = read(cell_texture, smp, point, TURN[1] * across, 5.0);
            let hard = smoothstep(0.4, 0.6, beds.b);
            look.color = mix(vec3(0.62, 0.48, 0.38), vec3(1.65, 1.42, 1.12), beds.b)
                * mix(0.78, 1.15, thin.b);
            // A step up into a hard bed, down into a soft one.
            let step = dot(slope_of(slopes), line) * (1.0 - smoothstep(0.05, 0.35, beds.r));
            look.slope = point.lie * step * (hard - 0.5) * 1.6;
            look.roughness = mix(0.97, mix(0.7, 0.5, worn), hard);
            look.reflectance = mix(0.1, 0.45, hard);
            look.grain = mix(1.0, 0.6, hard);
        }
        case STONE_BRECCIA: {
            // Shards from cells of two sizes, always with stone between them: joints would look
            // like cracks for crystals.
            let big_at = turned + bend * 0.5;
            let big = read(cell_texture, smp, point, big_at, 0.75);
            let big_slopes = read(cell_slope_texture, smp, point, big_at, 0.75);
            let small = read(cell_texture, smp, point, source, 2.3);
            let small_slopes = read(cell_slope_texture, smp, point, source, 2.3);
            let is_big = smoothstep(0.1, 0.2, big.r) * smoothstep(0.35, 0.42, big.a);
            let is_small = smoothstep(0.12, 0.24, small.r) * smoothstep(0.3, 0.4, small.a) * (1.0 - is_big);
            let shard = max(is_big, is_small);
            let shade = mix(small.b, big.b, is_big);
            let matrix = vec3(0.78, 0.75, 0.72) * mix(0.8, 1.1, fine.a);
            var shard_color = mix(vec3(0.34, 0.37, 0.44), vec3(0.95, 0.96, 1.0), smoothstep(0.2, 0.55, shade));
            shard_color = mix(shard_color, vec3(2.0, 1.92, 1.76), smoothstep(0.6, 0.75, shade));
            look.color = mix(matrix, shard_color, shard);
            look.slope = turned_slope_of(big_slopes) * is_big * (1.0 - smoothstep(0.15, 0.4, big.r)) * 0.7
                + slope_of(small_slopes) * is_small * (1.0 - smoothstep(0.2, 0.5, small.r)) * 0.4;
            look.roughness = mix(0.97, mix(0.75, 0.4, shade), shard);
            look.reflectance = mix(0.1, 0.55, shard);
            look.grain = mix(1.0, 0.45, shard);
        }
        case STONE_IRON: {
            // Dull lumps of stone in metal.
            let lumps = read(nodule_texture, smp, point, turned + bend * 2.0, 0.8);
            let small_lumps = read(nodule_texture, smp, point, source + bend * 0.9, 2.1);
            let dull = max(smoothstep(0.45, 0.6, lumps.a), smoothstep(0.4, 0.55, small_lumps.a) * broad);
            // Bands of brighter metal in three directions, crossing each other.
            let one = dot(source, point.lie);
            let two = dot(source, point.lie.yzx * vec3(1.0, -1.0, 1.0));
            let three = dot(source, point.lie.zxy * vec3(-1.0, 1.0, 1.0));
            let bands = vec3(
                read(cell_texture, smp, point, TURN[0] * one, 4.0).b,
                read(cell_texture, smp, point, TURN[1] * two, 4.0).b,
                read(cell_texture, smp, point, TURN[2] * three, 4.0).b,
            );
            let bright = smoothstep(0.6, 0.9, max(bands.x, max(bands.y, bands.z)));
            look.color = mix(vec3(0.75, 0.78, 0.84), vec3(2.3, 2.3, 2.3), bright);
            look.color = mix(look.color, vec3(0.34, 0.29, 0.25), dull);
            look.slope = (-turned_slope_of(lumps) * 0.45 - slope_of(small_lumps) * 0.3 * broad) * dull;
            look.metallic = mix(0.6, 0.0, dull);
            look.roughness = mix(mix(0.5, 0.28, bright), 0.95, dull);
            look.reflectance = mix(0.5, 0.15, dull);
            look.grain = mix(0.4, 0.9, dull);
        }
        case STONE_FROSTED: {
            // Frost fills the hollows to a level, higher on some sides of the rock; little of it
            // lies on fresh breaks.
            let low = coarse.a * 0.75 + fine.a * 0.25;
            let level = mix(0.44, 0.64, broad);
            let frost = (1.0 - smoothstep(level - 0.05, level + 0.03, low)) * (1.0 - 0.7 * is_cut);
            look.color = mix(vec3(0.38, 0.42, 0.48), vec3(0.62, 0.66, 0.72), smoothstep(0.5, 0.8, low));
            look.color = mix(look.color, vec3(2.1, 2.2, 2.35), frost);
            look.slope = vec3(0.0);
            look.roughness = mix(mix(0.8, 0.55, worn), 0.7, frost);
            look.reflectance = mix(0.4, 0.5, frost);
            look.grain = mix(1.0, 0.25, frost);
        }
        default: {
            // Chondrite: round nodules of all sizes, standing out.
            let big = read(nodule_texture, smp, point, turned + bend * 1.1, 1.15);
            let small = read(nodule_texture, smp, point, source + bend * 0.4, 2.9);
            let nodule = max(smoothstep(0.1, 0.3, big.a), smoothstep(0.15, 0.4, small.a));
            look.color = mix(vec3(0.72, 0.72, 0.73), vec3(1.7, 1.64, 1.52), nodule)
                * mix(0.85, 1.1, broad);
            look.slope = turned_slope_of(big) * 0.45 + slope_of(small) * 0.3;
            look.roughness = mix(0.95, 0.5, nodule);
            look.reflectance = mix(0.15, 0.5, nodule);
            look.grain = mix(1.0, 0.4, nodule);
        }
    }

    // Lumps of grain, darker in its hollows.
    let grain_slope = turned_slope_of(coarse) * 0.4 + slope_of(fine) * 1.0 + turned_slope_of(dust) * 1.3;
    let slope = look.slope + grain_slope * look.grain;
    let pits = mix(PIT_SHADE, 1.0, smoothstep(0.1, 0.48, height));
    let mottled = mix(0.72, 1.28, smoothstep(0.35, 0.7, fine.a * 0.4 + dust.a * 0.6));
    let color = look.color * mix(1.0, pits, look.grain) * mottled;

    let normal = surface.N;
    // Source space turns with the rock (its squash is left out: the relief is a look).
    let world_slope = (mesh_functions::get_world_from_local(instance_index) * vec4(slope, 0.0)).xyz;
    let along_surface = world_slope - dot(world_slope, normal) * normal;

    var rock = surface;
    rock.N = normalize(normal - along_surface);
    rock.material.base_color = vec4(surface.material.base_color.rgb * color, surface.material.base_color.a);
    rock.material.metallic = look.metallic;
    rock.material.perceptual_roughness = clamp(look.roughness - CUT_SMOOTHER * is_cut * (1.0 - hollow), 0.2, 1.0);
    rock.material.reflectance = vec3(look.reflectance);
    return rock;
}
