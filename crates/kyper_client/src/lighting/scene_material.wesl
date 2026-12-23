// `SceneMaterial`: Bevy's `StandardMaterial`, lit by Bevy's lights (the star and its
// shadow map, the lamps blocked by the cross-sections), plus the game's rules (see
// `scene_material.rs`).
import bevy_pbr::render::{
    mesh_functions,
    mesh_view_bindings as view_bindings,
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, main_pass_post_lighting_processing},
    pbr_types::STANDARD_MATERIAL_FLAGS_UNLIT_BIT,
};
import super::visibility::{view_index, drawn_clarity, glimpsed, dithered_out};
import super::slice_visibility::{in_sight, out_of_sight};
import super::scene_lighting::apply_scene_lighting;
import super::plane_depth::{cut_away, depth_hazed, waterline};

/// `SceneParams` in `scene_material.rs`. `scene_prepass.wesl` reads the start of it too.
struct SceneParams {
    glimpse: vec4<f32>,
    sight_fog: u32,
    surface: u32,
    cutaway: u32,
    crystals: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: SceneParams;
// `RockTextures::detail`: rgb = the gradient of the rock's detail height, a = the height.
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var rock_texture: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var rock_sampler: sampler;
// `RockTextures::crystals`: r = distance to the edge of a cell, g = how thickly crystals grow,
// b = a random value per cell.
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var crystal_texture: texture_3d<f32>;

/// `SightFog` in `scene_material.rs`.
const SIGHT_FOG_FOGGED: u32 = 0u;

/// `SceneSurface` in `scene_material.rs`.
const SURFACE_ROCK: u32 = 1u;
const SURFACE_PLATING: u32 = 2u;
/// The rock texture repeats every this many metres of source space.
const ROCK_PERIOD: f32 = 8.0;
/// How far the rock texture's grain tilts the normal, at its period and at the finer
/// scale it is read at again (`ROCK_FINE_SCALE` times smaller).
const ROCK_GRAIN: f32 = 0.35;
const ROCK_FINE_GRAIN: f32 = 0.2;
const ROCK_FINE_SCALE: f32 = 2.7;
/// Faint light from straight above on rocks only, so tops turned away from the low star
/// still show their shape (ships in star shadow stay dark).
const ROCK_SKY_LIGHT: vec3<f32> = vec3(0.055, 0.062, 0.08);
/// Faint light on rocks from the side away from the star, low over the plane, so the side
/// the star doesn't reach shows its swells and facets instead of one flat grey. How much a
/// face gets depends on where it faces, unlike the sky light, which is nearly the same all
/// over a rock's top.
const ROCK_FILL_LIGHT: vec3<f32> = vec3(0.07, 0.075, 0.095);
/// How high (z of the unit direction) the fill light comes from.
const ROCK_FILL_HEIGHT: f32 = 0.35;

/// The rocks' sky and fill light on a face with `normal`.
fn rock_sky_light(normal: vec3<f32>) -> vec3<f32> {
    var light = ROCK_SKY_LIGHT * (0.5 + 0.5 * normal.z);
    if view_bindings::lights.n_directional_lights > 0u {
        let to_star = view_bindings::lights.directional_lights[0].direction_to_light.xy;
        let away = vec3(
            -normalize(to_star) * sqrt(1.0 - ROCK_FILL_HEIGHT * ROCK_FILL_HEIGHT),
            ROCK_FILL_HEIGHT,
        );
        // Wrapped a little, so the fill fades out softly past the faces turned from it.
        light += ROCK_FILL_LIGHT * max((dot(normal, away) + 0.2) / 1.2, 0.0);
    }
    return light;
}

/// A rock's surface at `source` (source-space position, m): its shading normal tilted by
/// the grain, and how its colour varies (pits and cracks darker, broad patches a little
/// warmer or cooler).
struct RockSurface {
    normal: vec3<f32>,
    tint: vec3<f32>,
}

fn rock_surface(source: vec3<f32>, normal: vec3<f32>, instance_index: u32) -> RockSurface {
    let coarse = textureSample(rock_texture, rock_sampler, source / ROCK_PERIOD);
    let fine = textureSample(rock_texture, rock_sampler, source * ROCK_FINE_SCALE / ROCK_PERIOD + 0.37);
    let broad = textureSample(rock_texture, rock_sampler, source / (ROCK_PERIOD * 5.0) + 0.61).a;
    let gradient = (coarse.rgb * 2.0 - 1.0) * ROCK_GRAIN + (fine.rgb * 2.0 - 1.0) * ROCK_FINE_GRAIN;
    // Source space turns with the rock (its squash is left out: the grain is a look).
    let world_gradient = (mesh_functions::get_world_from_local(instance_index) * vec4(gradient, 0.0)).xyz;
    let along_surface = world_gradient - dot(world_gradient, normal) * normal;
    var surface: RockSurface;
    surface.normal = normalize(normal - along_surface);
    let height = coarse.a * 0.65 + fine.a * 0.35;
    let pits = mix(0.35, 1.0, smoothstep(0.12, 0.5, height));
    let warmth = smoothstep(0.3, 0.7, broad);
    surface.tint = pits * mix(vec3(0.9, 0.92, 0.96), vec3(1.07, 1.02, 0.96), warmth);
    return surface;
}

/// Crystals fill the cracks between the rock's cells, the wider (share of a cell) the thicker
/// they grow there, none where they hardly grow...
const CRYSTAL_CRACK_WIDTH: f32 = 0.11;
/// ...and sit in the rock as flecks: this share of the cells of a finer pattern
/// (`CRYSTAL_FLECK_SCALE` times smaller), filled up to this far (share of a cell) from their
/// edges.
const CRYSTAL_FLECK_SHARE: f32 = 0.16;
const CRYSTAL_FLECK_SCALE: f32 = 3.0;
const CRYSTAL_FLECK_INSET: f32 = 0.22;
/// How far (m) the cracks wander off the cells' straight edges.
const CRYSTAL_WARP: f32 = 1.6;
/// The rock around them glows faintly: this bright against the crystals, fading out this far
/// (share of a cell) from them.
const CRYSTAL_HALO: f32 = 0.16;
const CRYSTAL_HALO_REACH: f32 = 0.16;
/// How dark the crystals' own surface is, which shows once they glow no more.
const CRYSTAL_GLASS: f32 = 0.05;

/// The crystals on a rock's surface: how much of it is crystal (0..1), and how brightly it
/// glows.
struct CrystalSurface {
    cover: f32,
    glow: f32,
}

fn crystal_surface(source: vec3<f32>) -> CrystalSurface {
    let bend = textureSample(rock_texture, rock_sampler, source / ROCK_PERIOD * 0.7 + 0.21).rgb - 0.5;
    let at = (source + bend * CRYSTAL_WARP) / ROCK_PERIOD;
    let cells = textureSample(crystal_texture, rock_sampler, at);
    let flecks = textureSample(crystal_texture, rock_sampler, at * CRYSTAL_FLECK_SCALE + 0.43);
    let growth = smoothstep(0.38, 0.72, cells.g);
    let width = CRYSTAL_CRACK_WIDTH * growth;
    // Soft over a pixel, so they don't flicker from afar.
    let crack_blur = max(fwidth(cells.r), 0.02);
    let crack = (1.0 - smoothstep(width - crack_blur, width + crack_blur, cells.r))
        * smoothstep(0.0, 0.25, growth);
    let fleck_blur = max(fwidth(flecks.r), 0.05);
    let fleck = step(1.0 - CRYSTAL_FLECK_SHARE, flecks.b)
        * smoothstep(CRYSTAL_FLECK_INSET - fleck_blur, CRYSTAL_FLECK_INSET + fleck_blur, flecks.r);
    let halo = CRYSTAL_HALO * exp(-max(cells.r - width, 0.0) / CRYSTAL_HALO_REACH) * growth;
    var crystals: CrystalSurface;
    crystals.cover = max(crack, fleck);
    crystals.glow = max(crystals.cover, halo);
    return crystals;
}

/// The occluder id of the body a mesh belongs to (`occluder_id` in `slice_rows.rs`), in
/// the upper half of its tag; 0 for everything else.
fn own_occluder(instance_index: u32) -> u32 {
    return mesh_functions::get_tag(instance_index) >> 16u;
}

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    let view = view_index();
    // Glimpsed: transparent by dropping pixels, like the prepass does (`scene_prepass.wesl`).
    let clarity = drawn_clarity(in.instance_index, i32(view));
    if dithered_out(params.glimpse, clarity, in.position.xy) {
        discard;
    }
    // Overhangs: cut away above what the view draws, like the prepass does.
    if cut_away(params.cutaway, view, in.world_position.xyz, in.position.xy) {
        discard;
    }

    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color,
    );
    var sky = vec3(0.0);
    var crystal_glow = vec3(0.0);
    @if(VERTEX_UVS_A && VERTEX_UVS_B)
    {
        if params.surface == SURFACE_ROCK {
            let rock = rock_surface(vec3(in.uv, in.uv_b.x), pbr_input.N, in.instance_index);
            pbr_input.N = rock.normal;
            pbr_input.material.base_color = vec4(pbr_input.material.base_color.rgb * rock.tint, pbr_input.material.base_color.a);
            sky = rock_sky_light(rock.normal);
            if params.crystals.a > 0.0 {
                let crystals = crystal_surface(vec3(in.uv, in.uv_b.x));
                pbr_input.material.base_color = vec4(
                    mix(pbr_input.material.base_color.rgb, vec3(CRYSTAL_GLASS), crystals.cover),
                    pbr_input.material.base_color.a,
                );
                crystal_glow = params.crystals.rgb * crystals.glow;
            }
        }
    }
    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_scene_lighting(pbr_input, view, own_occluder(in.instance_index));
        // Rocks add their sky light and the glow of their crystals.
        let diffuse = pbr_input.material.base_color.rgb * (1.0 - pbr_input.material.metallic);
        out.color += vec4(diffuse * sky + crystal_glow, 0.0);
    } else {
        out.color = pbr_input.material.base_color;
    }
    if params.surface == SURFACE_PLATING {
        out.color += vec4(waterline(in.world_position.z), 0.0);
    }
    // Below the plane: hazed with depth, out of play.
    out.color = vec4(depth_hazed(out.color.rgb, in.world_position.z), out.color.a);
    // Things in the plane fog like the ground they are on; solid bodies are always visible.
    if params.sight_fog == SIGHT_FOG_FOGGED {
        let seen = in_sight(view, in.world_position.xy);
        out.color = vec4(mix(out_of_sight(out.color.rgb), out.color.rgb, seen), out.color.a);
    }
    out.color = vec4(glimpsed(params.glimpse, out.color.rgb, clarity), out.color.a);
    out.color = main_pass_post_lighting_processing(pbr_input, out.color);
    return out;
}
