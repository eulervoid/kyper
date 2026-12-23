// `PreviewMaterial`: a CAD model's surface (`model_surface.wesl`), lit by Bevy's lights.
import bevy_pbr::render::{
    mesh_functions,
    forward_io::{VertexOutput, FragmentOutput},
    pbr_fragment::pbr_input_from_standard_material,
    pbr_functions::{alpha_discard, apply_pbr_lighting, main_pass_post_lighting_processing},
};
import super::model_surface::model_surface;

@group(constants::MATERIAL_BIND_GROUP) @binding(100) var model_texture: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(101) var model_sampler: sampler;

@fragment
fn fragment(in: VertexOutput, @builtin(front_facing) is_front: bool) -> FragmentOutput {
    var pbr_input = pbr_input_from_standard_material(in, is_front);
    pbr_input.material.base_color = alpha_discard(
        pbr_input.material.flags,
        pbr_input.material.alpha_cutoff,
        pbr_input.material.base_color,
    );
    @if(VERTEX_UVS_A)
    {
        pbr_input.material.metallic = in.uv.x;
        pbr_input.material.perceptual_roughness = in.uv.y;
    }
    let in_model = mesh_functions::get_local_from_world(in.instance_index) * in.world_position;
    pbr_input = model_surface(pbr_input, in_model.xyz, in.instance_index, model_texture, model_sampler);
    var out: FragmentOutput;
    out.color = main_pass_post_lighting_processing(pbr_input, apply_pbr_lighting(pbr_input));
    return out;
}
