// Prepass of `MoteMotionMaterial` (`mote_motion.rs`): the motes' motion vectors.
import bevy_pbr::{
    prepass::io as prepass_io,
    render::{mesh_functions, mesh_view_bindings::view, pbr_prepass_functions},
};
import super::media::{drawn_over, media_grid_haze_starlight, media_grid_light};
import super::visibility::view_index;

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> star_color: vec4<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(123) var media_grid: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(124) var media_grid_sampler: sampler;

/// Height (m) the motes are depth-tested at, just below the ships: they leave the motion of
/// ships and rocks alone, also where they float above them.
const TESTED_HEIGHT: f32 = -2.0;
/// How far (in pixels) round a mote's centre its motion holds: its soft dot
/// (`speck_brightness` in `glow_material.wesl`).
const MOTION_RADIUS: f32 = 1.5;
/// Motes in less light than this don't show, and leave the motion of the stars alone.
const LEAST_LIGHT: f32 = 0.01;

@vertex
fn vertex(in: prepass_io::Vertex) -> prepass_io::VertexOutput {
    var out: prepass_io::VertexOutput;
    let world_from_local = mesh_functions::get_world_from_local(in.instance_index);
    out.world_position = mesh_functions::mesh_position_local_to_world(world_from_local, vec4(in.position, 1.0));
    let tested = drawn_over(view.world_position, out.world_position.xyz, TESTED_HEIGHT);
    out.position = view.clip_from_world * vec4(tested, 1.0);
@if(VERTEX_UVS_A)
    out.uv = in.uv;
@if(VERTEX_OUTPUT_INSTANCE_INDEX)
    out.instance_index = in.instance_index;
    return out;
}

@if(PREPASS_FRAGMENT)
@fragment
fn fragment(in: prepass_io::VertexOutput) -> prepass_io::FragmentOutput {
@if(VERTEX_UVS_A) {
    if length(in.uv) > MOTION_RADIUS * length(dpdx(in.uv)) {
        discard;
    }
}
    // The grid still holds the last frame's light here.
    let lit_point = drawn_over(view.world_position, in.world_position.xyz, 0.0);
    let view_index = view_index();
    let light = media_grid_light(media_grid, media_grid_sampler, view_index, lit_point).rgb
        + star_color.rgb * media_grid_haze_starlight(media_grid, media_grid_sampler, view_index, lit_point.xy);
    if max(light.r, max(light.g, light.b)) < LEAST_LIGHT {
        discard;
    }
    var out: prepass_io::FragmentOutput;
@if(UNCLIPPED_DEPTH_ORTHO_EMULATION)
    out.frag_depth = in.unclipped_depth;
@if(NORMAL_PREPASS)
    out.normal = vec4(0.0);
@if(MOTION_VECTOR_PREPASS)
    out.motion_vector = pbr_prepass_functions::calculate_motion_vector(in.world_position, in.world_position);
    return out;
}
@else
@fragment
fn fragment(in: prepass_io::VertexOutput) {
    discard;
}
