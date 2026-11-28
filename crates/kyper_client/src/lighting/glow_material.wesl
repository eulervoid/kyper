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
    light_source_count: u32,
    // xy = position, z = reach, w = brightness.
    light_source_spots: array<vec4<f32>, 24>,
    light_source_colors: array<vec4<f32>, 24>,
    light_layers: LightLayers,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: GlowParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var light_texture: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var light_sampler: sampler;

/// Share of the star glow that follows the hard (gameplay) shadow, so its edge reads
/// crisply; the rest follows the soft trails.
const HARD_SHARE: f32 = 0.55;
/// Light-source light saturates here; only flashes get near it.
const LIGHT_SOURCE_LIMIT: f32 = 6.0;

/// The colour of the light-source light at `position`: the lights' tints, weighted by
/// brightness and closeness. The light texture only says how much light arrives, not from
/// which light. Same in `lit_material.wesl` and `glow_material.wesl`.
fn light_source_tint(position: vec2<f32>) -> vec3<f32> {
    var tint = vec3(0.0);
    var total_weight = 0.0;
    for (var i = 0u; i < params.light_source_count; i++) {
        let spot = params.light_source_spots[i];
        let closeness = length(position - spot.xy) / max(spot.z, 1e-3);
        let weight = spot.w / (1.0 + closeness * closeness);
        tint += weight * params.light_source_colors[i].rgb;
        total_weight += weight;
    }
    return select(vec3(1.0), tint / total_weight, total_weight > 1e-6);
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let layer = light_layer(params.light_layers);
    let light = textureSample(light_texture, light_sampler, mesh.world_position.xy / params.field_size, layer);
    let star = mix(light.g, light.r, HARD_SHARE);
    let color = params.unlit_color.rgb + params.star_color.rgb * star
        + params.light_source_color.rgb * light_source_tint(mesh.world_position.xy) * min(light.b, LIGHT_SOURCE_LIMIT);
    // `AlphaMode::Add` blends premultiplied: alpha 0 adds the colour to what's behind.
    return vec4(color, 0.0);
}
