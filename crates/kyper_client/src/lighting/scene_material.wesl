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
import super::visibility::{view_index, drawn_clarity, glimpsed, dithered_out, covered, SIGHT_FOG_FOGGED};
import super::slice_visibility::{in_sight, out_of_sight};
import super::scene_lighting::apply_scene_lighting;
import super::plane_depth::{cut_away, depth_hazed, waterline};
import super::rock_surface::rock_surface;
import super::vein_surface::{vein_surface, VeinParams, NO_VEINS};
import super::model_surface::model_surface;

/// `SceneParams` in `scene_material.rs`. `scene_prepass.wesl` reads the start of it too.
struct SceneParams {
    glimpse: vec4<f32>,
    sight_fog: u32,
    surface: u32,
    cutaway: u32,
    @align(16) veins: VeinParams,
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
/// The share of the sky and fill light that wholly metallic stone takes, against dull stone:
/// with no environment map to mirror, metal would turn black away from the lights.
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
    // Effects out of sight, like the prepass.
    if covered(params.sight_fog, view, in.world_position.xy, in.position.xy) {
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
    @if(VERTEX_UVS_A && VERTEX_UVS_B)
    {
        if params.surface == SURFACE_ROCK {
            let smooth_normal = pbr_input.N;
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
            if params.veins.kind != NO_VEINS {
                pbr_input = vein_surface(
                    pbr_input,
                    smooth_normal,
                    vec3(in.uv, in.uv_b.x),
                    in.instance_index,
                    params.veins,
                    rock_grain,
                    rock_cells,
                    rock_cell_slopes,
                    rock_sampler,
                );
            }
            sky = rock_sky_light(pbr_input.N);
        }
    }
    if params.surface == SURFACE_MODEL || params.surface == SURFACE_PLATING {
        @if(VERTEX_UVS_A)
        {
            // Their vertices carry the finish of their material (`models.rs`, `megastructure.rs`).
            pbr_input.material.metallic = in.uv.x;
            pbr_input.material.perceptual_roughness = in.uv.y;
        }
    }
    if params.surface == SURFACE_MODEL {
        let in_model = mesh_functions::get_local_from_world(in.instance_index) * in.world_position;
        pbr_input = model_surface(pbr_input, in_model.xyz, in.instance_index, model_texture, model_sampler);
    }
    var out: FragmentOutput;
    if (pbr_input.material.flags & STANDARD_MATERIAL_FLAGS_UNLIT_BIT) == 0u {
        out.color = apply_scene_lighting(pbr_input, view, own_occluder(in.instance_index));
        // Rocks add their sky light.
        let sky_albedo = pbr_input.material.base_color.rgb
            * (1.0 - (1.0 - METAL_SKY_LIGHT) * pbr_input.material.metallic);
        out.color += vec4(sky_albedo * sky, 0.0);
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
