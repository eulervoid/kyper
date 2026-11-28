// Faint additive surfaces in the plane, glowing where light reaches (see `lighting/mod.rs`).
import bevy_pbr::render::forward_io::VertexOutput;

struct GlowParams {
    unlit_color: vec4<f32>,
    star_color: vec4<f32>,
    light_source_color: vec4<f32>,
    field_size: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: GlowParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var light_texture: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var light_sampler: sampler;

/// Share of the star glow that follows the hard (gameplay) shadow, so its edge reads
/// crisply; the rest follows the soft trails.
const HARD_SHARE: f32 = 0.55;

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let light = textureSample(light_texture, light_sampler, mesh.world_position.xy / params.field_size);
    let star = mix(light.g, light.r, HARD_SHARE);
    let color = params.unlit_color.rgb + params.star_color.rgb * star
        + params.light_source_color.rgb * min(light.b, 1.5);
    // `AlphaMode::Add` blends premultiplied: alpha 0 adds the colour to what's behind.
    return vec4(color, 0.0);
}
