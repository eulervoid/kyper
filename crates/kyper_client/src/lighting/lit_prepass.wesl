// Depth prepass of `LitMaterial`: drops the pixels `lit_material.wesl` drops on glimpsed
// things, so what lies behind them is not hidden by depth they don't draw.
import bevy_pbr::prepass::io::VertexOutput;
import bevy_pbr::render::mesh_view_bindings::view;
import bevy_pbr::render::mesh_functions;

/// `LightLayers` in `materials.rs`.
struct LightLayers {
    centers: array<vec4<f32>, 2>,
    count: u32,
}

/// The start of `LitParams` in `lit_material.wesl`.
struct LitPrepassParams {
    glimpse: vec4<f32>,
    light_layers: LightLayers,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: LitPrepassParams;

/// The same in `lit_material.wesl`.
fn light_layer(layers: LightLayers) -> i32 {
    let eye = view.world_position.xy;
    var nearest = 0;
    var nearest_distance = 1e30;
    for (var i = 0u; i < layers.count; i++) {
        let offset = layers.centers[i].xy - eye;
        let distance = dot(offset, offset);
        if distance < nearest_distance {
            nearest_distance = distance;
            nearest = i32(i);
        }
    }
    return nearest;
}

/// How clearly the view drawing this draws the thing it belongs to (0..1): its byte of the
/// mesh's tag (`DrawnClarity::mesh_tag` in `glimpse.rs`) says how faint it is. The view is
/// the light layer's: one field per view, in view order. Untagged meshes are clear.
/// (The same in `lit_material.wesl`, `lit_prepass.wesl` and `glow_material.wesl`.)
fn drawn_clarity(instance_index: u32, layer: i32) -> f32 {
    let faint = (mesh_functions::get_tag(instance_index) >> (8u * u32(layer))) & 0xffu;
    return 1.0 - f32(faint) / 255.0;
}

/// How opaque a thing drawn at `clarity` is (`GlimpseLooks::opacity`).
fn glimpse_opacity(glimpse: vec4<f32>, clarity: f32) -> f32 {
    return saturate(clarity / glimpse.z);
}

/// A threshold in 0..1 per pixel (interleaved gradient noise): a thing at opacity `o` keeps
/// the pixels whose threshold is below `o`, an even scatter of that share.
fn dither_threshold(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715))));
}

@fragment
fn fragment(mesh: VertexOutput) {
    let clarity = drawn_clarity(mesh.instance_index, light_layer(params.light_layers));
    if glimpse_opacity(params.glimpse, clarity) <= dither_threshold(mesh.position.xy) {
        discard;
    }
}
