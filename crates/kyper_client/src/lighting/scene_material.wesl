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
import super::rock_surface::{rock_surface, ROCK_PERIOD};
import super::model_surface::model_surface;

/// `CrystalParams` in `scene_material.rs`.
struct CrystalParams {
    color: vec3<f32>,
    present: u32,
    crack_width: f32,
    coverage: f32,
    fleck_share: f32,
    glow: f32,
    halo: f32,
}

/// `SceneParams` in `scene_material.rs`. `scene_prepass.wesl` reads the start of it too.
struct SceneParams {
    glimpse: vec4<f32>,
    sight_fog: u32,
    surface: u32,
    cutaway: u32,
    crystals: CrystalParams,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: SceneParams;
// `RockTextures`, which says what each channel holds.
@group(constants::MATERIAL_BIND_GROUP) @binding(104) var rock_grain: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(105) var rock_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(106) var rock_cells: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(109) var rock_cell_slopes: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(110) var rock_nodules: texture_3d<f32>;
// `ModelTexture`.
@group(constants::MATERIAL_BIND_GROUP) @binding(107) var model_texture: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(108) var model_sampler: sampler;

/// `SightFog` in `scene_material.rs`.
const SIGHT_FOG_FOGGED: u32 = 0u;

/// `SceneSurface` in `scene_material.rs`.
const SURFACE_ROCK: u32 = 1u;
const SURFACE_PLATING: u32 = 2u;
/// The CAD models (`model_surface.wesl`).
const SURFACE_MODEL: u32 = 3u;
/// Faint light from straight above on rocks only, so tops turned away from the low star
/// still show their shape (ships in star shadow stay dark).
const ROCK_SKY_LIGHT: vec3<f32> = vec3(0.055, 0.062, 0.08);
/// Faint light on rocks from the side away from the star, low over the plane, so the side
/// the star doesn't reach shows its swells and facets instead of one flat grey. How much a
/// face gets depends on where it faces, unlike the sky light, which is nearly the same all
/// over a rock's top.
const ROCK_FILL_LIGHT: vec3<f32> = vec3(0.07, 0.075, 0.095);
/// The share of the sky and fill light that wholly metallic stone takes, against dull stone.
const METAL_SKY_LIGHT: f32 = 0.8;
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

/// Crystals fill the cracks between the rock's cells and sit in it as flecks, some of the cells
/// of a finer pattern (`CRYSTAL_FLECK_SCALE` times smaller), filled up to this far (share of a
/// cell) from their edges. How much of each and how bright: `CrystalLooks` in `crystals.rs`.
const CRYSTAL_FLECK_SCALE: f32 = 3.6;
const CRYSTAL_FLECK_INSET: f32 = 0.28;
/// Cells of the crystal texture along `ROCK_PERIOD` (`CRACK_CELLS` in `rock_texture.rs`).
const CRYSTAL_CELLS: f32 = 5.0;
/// The distance to a cell's edge grows up to this fast, in cells per cell crossed.
const CRYSTAL_EDGE_SLOPE: f32 = 2.0;
/// The narrowest crack (half its width, share of a cell) the crystal texture's texels hold
/// without gaps. Finer ones are drawn this wide and fainter instead.
const CRYSTAL_FINEST_CRACK: f32 = 0.05;
/// How far (m) the cracks wander off the cells' straight edges.
const CRYSTAL_WARP: f32 = 1.6;
/// The glow in the rock around the cracks fades out this far (share of a cell) from them.
const CRYSTAL_HALO_REACH: f32 = 0.12;
/// Mined dry, the cracks are this much wider than they glowed: dark lines show less than bright
/// ones, and must still tell a dry rock from bare stone.
const CRYSTAL_DRY_WIDER: f32 = 2.5;
/// How dark the crystals' own surface is, which shows once they glow no more.
const CRYSTAL_GLASS: f32 = 0.05;
/// Dark glass would not show on dark stone, so stone darker than this is bleached to it along
/// cracks mined dry, this far (share of a cell) from them.
const CRYSTAL_DRY_RIM: vec3<f32> = vec3(0.26, 0.25, 0.235);
const CRYSTAL_DRY_RIM_REACH: f32 = 0.11;

/// The crystals on a rock's surface: how much of it is crystal (0..1), how brightly it
/// glows against their colour, and how much of it is the bleached rim of dry ones (0..1).
struct CrystalSurface {
    cover: f32,
    glow: f32,
    dry_rim: f32,
}

fn crystal_surface(source: vec3<f32>, looks: CrystalParams) -> CrystalSurface {
    let wander = textureSample(rock_grain, rock_sampler, source / ROCK_PERIOD * 0.7 + 0.21);
    let at = (source + (wander.rgb - 0.5) * CRYSTAL_WARP) / ROCK_PERIOD;
    let cells = textureSample(rock_cells, rock_sampler, at);
    let flecks = textureSample(rock_cells, rock_sampler, at * CRYSTAL_FLECK_SCALE + 0.43);
    // Half a pixel, as a distance to a cell's edge. From the position, not from the distance
    // itself, whose slope turns around in the middle of a crack.
    let half_pixel = 0.5 * length(fwidth(source)) * CRYSTAL_CELLS / ROCK_PERIOD * CRYSTAL_EDGE_SLOPE;

    // How thickly crystals grow here: nothing on the bare stretches, thinning out towards them.
    let bare = 1.0 - looks.coverage;
    let growth = smoothstep(bare, bare + 0.25, cells.g);
    let is_dry = all(looks.color == vec3(0.0));
    let wider = select(1.0, CRYSTAL_DRY_WIDER, is_dry);
    let width = looks.crack_width * wider * growth * mix(0.15, 1.85, smoothstep(0.3, 0.7, wander.a));
    // Never drawn finer than the pixels and the texels can hold, but fainter by as much, so a
    // fine crack neither flickers nor breaks up into dashes.
    let drawn_width = max(width, max(half_pixel, CRYSTAL_FINEST_CRACK));
    let blur = max(half_pixel, 0.02);
    let crack = (1.0 - smoothstep(drawn_width - blur, drawn_width + blur, cells.r))
        * width / drawn_width;
    let fleck_blur = max(half_pixel * CRYSTAL_FLECK_SCALE, 0.05);
    let fleck = step(1.0 - looks.fleck_share, flecks.b) * smoothstep(0.2, 0.6, growth)
        * smoothstep(CRYSTAL_FLECK_INSET - fleck_blur, CRYSTAL_FLECK_INSET + fleck_blur, flecks.r);
    let halo = looks.halo * exp(-max(cells.r - width, 0.0) / CRYSTAL_HALO_REACH) * growth;
    var crystals: CrystalSurface;
    crystals.cover = max(crack, fleck);
    crystals.glow = looks.glow * max(crystals.cover, halo);
    crystals.dry_rim = select(
        0.0,
        smoothstep(0.1, 0.4, growth) * (1.0 - smoothstep(width, width + CRYSTAL_DRY_RIM_REACH, cells.r)),
        is_dry,
    );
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
            pbr_input = rock_surface(
                pbr_input,
                vec3(in.uv, in.uv_b.x),
                u32(round(in.uv_b.y)),
                in.instance_index,
                rock_grain,
                rock_cells,
                rock_cell_slopes,
                rock_nodules,
                rock_sampler,
            );
            sky = rock_sky_light(pbr_input.N);
            if params.crystals.present != 0u {
                let crystals = crystal_surface(vec3(in.uv, in.uv_b.x), params.crystals);
                let stone = pbr_input.material.base_color.rgb;
                let rimmed = mix(stone, max(stone, CRYSTAL_DRY_RIM), crystals.dry_rim);
                pbr_input.material.base_color = vec4(
                    mix(rimmed, vec3(CRYSTAL_GLASS), crystals.cover),
                    pbr_input.material.base_color.a,
                );
                crystal_glow = params.crystals.color * crystals.glow;
            }
        }
    }
    if params.surface == SURFACE_MODEL || params.surface == SURFACE_PLATING {
        @if(VERTEX_UVS_A)
        {
            // A model's vertices carry the finish of their material (`models.rs`).
            pbr_input.material.metallic = in.uv.x;
            pbr_input.material.perceptual_roughness = in.uv.y;
        }
        let in_model = mesh_functions::get_local_from_world(in.instance_index) * in.world_position;
        pbr_input = model_surface(pbr_input, in_model.xyz, in.instance_index, model_texture, model_sampler);
    }
    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_scene_lighting(pbr_input, view, own_occluder(in.instance_index));
        // Rocks add their sky light and the glow of their crystals.
        // Metal takes most of the sky light too, as if it mirrored it: there is no environment
        // map, so away from the lights it would turn black.
        let sky_albedo = pbr_input.material.base_color.rgb
            * (1.0 - (1.0 - METAL_SKY_LIGHT) * pbr_input.material.metallic);
        out.color += vec4(sky_albedo * sky + crystal_glow, 0.0);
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
