// A rock's surface, finer than its mesh: the kind of stone it is of (`Stone` in
// `asteroid_mesh.rs`), its grain, pits and cracks, and how its roughness follows them.
// Only a look: the kind says nothing about what is in the rock, crystals do
// (`crystal_surface` in `scene_material.wesl`).
import bevy_pbr::render::{mesh_functions, pbr_types::PbrInput};

/// The rock texture repeats every this many metres of source space.
const ROCK_PERIOD: f32 = 8.0;
/// How far the rock texture's grain tilts the normal, at its period and at the finer
/// scale it is read at again (`ROCK_FINE_SCALE` times smaller).
const ROCK_GRAIN: f32 = 0.35;
const ROCK_FINE_GRAIN: f32 = 0.2;
const ROCK_FINE_SCALE: f32 = 2.7;

/// A kind of stone: two colours (against the rocks' base colour), and how much smoother than
/// `Finish::STONE` it is where it is worn.
struct Stone {
    color: vec3<f32>,
    second_color: vec3<f32>,
    worn_smoother: f32,
}

/// `Stone::shader_value` in `asteroid_mesh.rs`.
const STONE_CHONDRITE: u32 = 0u;
const STONE_CARBON: u32 = 1u;
const STONE_RUST: u32 = 2u;
const STONE_LAYERED: u32 = 3u;
const STONE_BRECCIA: u32 = 4u;

const STONES: array<Stone, 5> = array(
    // Grey, with pale grains.
    Stone(vec3(0.92, 0.92, 0.92), vec3(1.5, 1.45, 1.36), 0.3),
    // Dark, grey dust in its hollows.
    Stone(vec3(0.5, 0.53, 0.6), vec3(0.86, 0.87, 0.9), 0.42),
    // Brown, with patches of rust.
    Stone(vec3(0.9, 0.81, 0.73), vec3(1.25, 0.86, 0.62), 0.26),
    // Bands of tan and brown.
    Stone(vec3(1.35, 1.2, 0.99), vec3(0.8, 0.68, 0.57), 0.24),
    // Blue-grey, with pale shards set in it.
    Stone(vec3(0.74, 0.8, 0.88), vec3(1.3, 1.3, 1.27), 0.36),
);

/// How wide (m) a layered stone's bands are, which way they are stacked, and how far (m) they
/// bend.
const LAYER_WIDTH: f32 = 1.7;
const LAYER_DIRECTION: vec3<f32> = vec3(0.77, 0.5, 0.4);
const LAYER_BEND: f32 = 2.6;

/// Grains that glint: this share of the cells of a finer pattern (`GRAIN_SCALE` times
/// smaller), this rough, and this much paler than the stone around them.
const GRAIN_SCALE: f32 = 5.3;
const GRAIN_SHARE: f32 = 0.09;
const GRAIN_ROUGHNESS: f32 = 0.3;
const GRAIN_SHADE: f32 = 1.4;
/// Fresh, broken faces are smoother than the weathered surface by this much.
const CUT_SMOOTHER: f32 = 0.2;
/// The hollows' dust.
const DUST_ROUGHNESS: f32 = 0.98;
/// How strongly worn, bare stone and grains reflect; dust keeps the material's reflectance.
const WORN_REFLECTANCE: f32 = 0.7;

/// `surface` as rock at `source` (source-space position, m), where `packed` is twice its kind
/// of stone, plus one on a cut face (`render_mesh` in `asteroid_mesh.rs`).
fn rock_surface(
    surface: PbrInput,
    source: vec3<f32>,
    packed: u32,
    instance_index: u32,
    rock_texture: texture_3d<f32>,
    cell_texture: texture_3d<f32>,
    rock_sampler: sampler,
) -> PbrInput {
    // Read before anything branches, as the reads need derivatives.
    let coarse = textureSample(rock_texture, rock_sampler, source / ROCK_PERIOD);
    let fine = textureSample(rock_texture, rock_sampler, source * ROCK_FINE_SCALE / ROCK_PERIOD + 0.37);
    let broad = textureSample(rock_texture, rock_sampler, source / (ROCK_PERIOD * 5.0) + 0.61).a;
    let shards = textureSample(cell_texture, rock_sampler, source / ROCK_PERIOD * 1.4 + 0.17);
    let grains = textureSample(cell_texture, rock_sampler, source * GRAIN_SCALE / ROCK_PERIOD + 0.71);

    let height = coarse.a * 0.65 + fine.a * 0.35;
    let warmth = smoothstep(0.3, 0.7, broad);
    let hollow = 1.0 - smoothstep(0.3, 0.5, height);
    let worn = smoothstep(0.5, 0.72, height);

    let kind = min(packed / 2u, STONE_BRECCIA);
    let is_cut = f32(packed % 2u);
    let stone = STONES[kind];
    // How much of the second stone shows.
    var second = 0.0;
    switch kind {
        case STONE_CARBON: {
            second = hollow * 0.8;
        }
        case STONE_RUST: {
            second = smoothstep(0.4, 0.62, broad * 0.6 + coarse.a * 0.4);
        }
        case STONE_LAYERED: {
            let across = dot(source, LAYER_DIRECTION) + (broad - 0.5) * LAYER_BEND * 2.0 + (coarse.a - 0.5) * 0.7;
            second = smoothstep(0.35, 0.65, 0.5 + 0.5 * sin(across * 3.14159 / LAYER_WIDTH));
        }
        case STONE_BRECCIA: {
            // Shards with stone between them, never thin lines, which would look like dry crystals.
            second = smoothstep(0.5, 0.8, shards.b) * smoothstep(0.12, 0.3, shards.r);
        }
        default: {
            second = smoothstep(0.6, 0.72, grains.b) * smoothstep(0.1, 0.3, grains.r);
        }
    }
    let grain = smoothstep(1.0 - GRAIN_SHARE, 1.0 - GRAIN_SHARE * 0.5, grains.b)
        * smoothstep(0.08, 0.2, grains.r) * (1.0 - hollow);

    let normal = surface.N;
    let gradient = (coarse.rgb * 2.0 - 1.0) * ROCK_GRAIN + (fine.rgb * 2.0 - 1.0) * ROCK_FINE_GRAIN;
    // Source space turns with the rock (its squash is left out: the grain is a look).
    let world_gradient = (mesh_functions::get_world_from_local(instance_index) * vec4(gradient, 0.0)).xyz;
    let along_surface = world_gradient - dot(world_gradient, normal) * normal;

    let pits = mix(0.35, 1.0, smoothstep(0.12, 0.5, height));
    let tint = pits
        * mix(vec3(0.9, 0.92, 0.96), vec3(1.07, 1.02, 0.96), warmth)
        * mix(stone.color, stone.second_color, second)
        * mix(1.0, GRAIN_SHADE, grain);

    var rock = surface;
    rock.N = normalize(normal - along_surface);
    rock.material.base_color = vec4(surface.material.base_color.rgb * tint, surface.material.base_color.a);
    var roughness = surface.material.perceptual_roughness
        - stone.worn_smoother * worn
        - CUT_SMOOTHER * is_cut * (1.0 - hollow);
    roughness = mix(roughness, DUST_ROUGHNESS, hollow);
    roughness = mix(roughness, GRAIN_ROUGHNESS, grain);
    rock.material.perceptual_roughness = roughness;
    let bare = max(max(worn, grain), is_cut * (1.0 - hollow));
    rock.material.reflectance = mix(surface.material.reflectance, vec3(WORN_REFLECTANCE), bare);
    return rock;
}
