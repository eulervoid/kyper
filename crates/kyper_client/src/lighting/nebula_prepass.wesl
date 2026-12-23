// Prepass of `NebulaMaterial` (`nebula.rs`): the nebula's depth, with the motion the plane
// has where the pixel's view ray crosses it.
import bevy_pbr::{
    prepass::io as prepass_io,
    render::{mesh_view_bindings::view, pbr_prepass_functions},
};

@if(PREPASS_FRAGMENT)
@fragment
fn fragment(in: prepass_io::VertexOutput) -> prepass_io::FragmentOutput {
    var out: prepass_io::FragmentOutput;
@if(UNCLIPPED_DEPTH_ORTHO_EMULATION)
    out.frag_depth = in.unclipped_depth;
@if(NORMAL_PREPASS)
    out.normal = vec4(in.world_normal * 0.5 + vec3(0.5), 1.0);
@if(MOTION_VECTOR_PREPASS) {
    let camera = view.world_position;
    let ray = in.world_position.xyz - camera;
    let in_plane = vec4(camera - ray * camera.z / ray.z, 1.0);
    out.motion_vector = pbr_prepass_functions::calculate_motion_vector(in_plane, in_plane);
}
    return out;
}
@else
@fragment
fn fragment(in: prepass_io::VertexOutput) {}
