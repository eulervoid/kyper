// Prepass of `SceneMaterial` (depth, normals and motion vectors for SSAO and TAA): Bevy's
// standard prepass for our materials (no normal maps), dropping the pixels
// `scene_material.wesl` drops on glimpsed things, effects out of sight and cut-away overhangs, so what lies
// behind them is not hidden by depth they don't draw.
import bevy_pbr::{
    prepass::io as prepass_io,
    render::{
        mesh_bindings::mesh,
        pbr_bindings,
        pbr_functions,
        pbr_prepass_functions,
        pbr_types,
    },
};
import super::visibility::{view_index, drawn_clarity, dithered_out, covered};
import super::plane_depth::cut_away;

/// The start of `SceneParams` in `scene_material.wesl`.
struct ScenePrepassParams {
    glimpse: vec4<f32>,
    sight_fog: u32,
    surface: u32,
    cutaway: u32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var<uniform> params: ScenePrepassParams;

fn drop_glimpsed(in: prepass_io::VertexOutput) {
    let view = view_index();
    let clarity = drawn_clarity(in.instance_index, i32(view));
    if dithered_out(params.glimpse, clarity, in.position.xy) {
        discard;
    }
    if covered(params.sight_fog, view, in.world_position.xy, in.position.xy) {
        discard;
    }
    if cut_away(params.cutaway, view, in.world_position.xyz, in.position.xy) {
        discard;
    }
}

@if(PREPASS_FRAGMENT)
@fragment
fn fragment(
    in: prepass_io::VertexOutput,
    @builtin(front_facing) is_front: bool,
) -> prepass_io::FragmentOutput {
    drop_glimpsed(in);
    pbr_prepass_functions::prepass_sample_color_and_alpha_discard(in);

    var out: prepass_io::FragmentOutput;
@if(UNCLIPPED_DEPTH_ORTHO_EMULATION)
    out.frag_depth = in.unclipped_depth;
@if(NORMAL_PREPASS) {
    let flags = pbr_bindings::material.flags;
    let double_sided = (flags & pbr_types::STANDARD_MATERIAL_FLAGS_DOUBLE_SIDED_BIT) != 0u;
    let is_logically_front =
        pbr_functions::winding_corrected_front_facing(mesh[in.instance_index].flags, is_front);
    let normal = pbr_functions::prepare_world_normal(in.world_normal, double_sided, is_logically_front);
    out.normal = vec4(normal * 0.5 + vec3(0.5), 1.0);
}
@if(MOTION_VECTOR_PREPASS)
    out.motion_vector = pbr_prepass_functions::calculate_motion_vector(in.world_position, in.previous_world_position);
    return out;
}
@else
@fragment
fn fragment(in: prepass_io::VertexOutput) {
    drop_glimpsed(in);
    pbr_prepass_functions::prepass_sample_color_and_alpha_discard(in);
}
