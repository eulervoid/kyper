// Faint additive surfaces in the plane, glowing where light reaches (see `lighting/mod.rs`).
import bevy_pbr::render::forward_io::VertexOutput;
import bevy_pbr::render::mesh_view_bindings::view;

/// `LightLayers` in `materials.rs`: where each layer of the light texture is centred.
struct LightLayers {
    centers: array<vec4<f32>, 2>,
    count: u32,
}

/// The layer of the light texture traced around the view drawing this: the one whose
/// field centre is nearest the view's camera. (The same in `lit_material.wesl`.)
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


struct GlowParams {
    unlit_color: vec4<f32>,
    star_color: vec4<f32>,
    light_source_color: vec4<f32>,
    field_size: f32,
    light_layers: LightLayers,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: GlowParams;
// r = hard star, g = soft star, b = star ceiling.
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var star_light: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var light_sampler: sampler;
// rgb = the light sources' light, in their colours.
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var source_light: texture_2d_array<f32>;

/// Share of the star glow that follows the hard (gameplay) shadow, so its edge reads
/// crisply; the rest follows the soft trails.
const HARD_SHARE: f32 = 0.55;
/// Light-source light saturates here; only flashes get near it.
const LIGHT_SOURCE_LIMIT: f32 = 6.0;

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let layer = light_layer(params.light_layers);
    let uv = mesh.world_position.xy / params.field_size;
    let star_here = textureSample(star_light, light_sampler, uv, layer);
    let sources = textureSample(source_light, light_sampler, uv, layer).rgb;
    let star = mix(star_here.g, star_here.r, HARD_SHARE);
    let color = params.unlit_color.rgb + params.star_color.rgb * star
        + params.light_source_color.rgb * min(sources, vec3(LIGHT_SOURCE_LIMIT));
    // `AlphaMode::Add` blends premultiplied: alpha 0 adds the colour to what's behind.
    return vec4(color, 0.0);
}
