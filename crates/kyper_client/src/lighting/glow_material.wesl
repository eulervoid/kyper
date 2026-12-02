// Faint additive surfaces in the plane, glowing where light reaches and fading in sight
// shadow (see `lighting/mod.rs`).
import bevy_pbr::render::forward_io::VertexOutput;
import super::visibility::{
    LightLayers, light_layer, fogged, drawn_clarity, glimpse_opacity, glimpsed,
};

struct GlowParams {
    unlit_color: vec4<f32>,
    star_color: vec4<f32>,
    light_source_color: vec4<f32>,
    fog_hatch_color: vec4<f32>,
    fog_cover: f32,
    field_size: f32,
    light_layers: LightLayers,
    // x = faint brightness, y = faint saturation, z = opaque clarity (`GlimpseLooks`).
    glimpse: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: GlowParams;
// r = hard star (the sim's test), g = soft star (see `star_light` in `light_field.wesl`).
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var star_light: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var light_sampler: sampler;
// rgb = the light sources' light, in their colours.
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var source_light: texture_2d_array<f32>;
// r = 1 where the view's ship sees, 0 in sight shadow.
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var sight: texture_2d_array<f32>;
// r = the share of the star's light the fog clouds let through (see `light_field.wesl`).
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var cloud_shade: texture_2d_array<f32>;

/// Share of the star glow that follows the sim's hard shadow in the plane, so its edge
/// reads crisply; the rest follows the soft trails.
const PLANE_SHARE: f32 = 0.55;

/// Light-source light saturates here; only flashes get near it.
const LIGHT_SOURCE_LIMIT: f32 = 6.0;

/// Spacing (m) and line width (m) of the fog's diagonal hatching.
const HATCH_SPACING: f32 = 0.8;
const HATCH_WIDTH: f32 = 0.09;

/// 1 on the fog's hatch lines, 0 between them, antialiased.
fn hatching(position: vec2<f32>) -> f32 {
    let across = (position.x + position.y) * 0.70710678 / HATCH_SPACING;
    let from_line = abs(fract(across) - 0.5) * HATCH_SPACING;
    let blur = max(fwidth(across) * HATCH_SPACING, 1e-4);
    return 1.0 - smoothstep(0.5 * HATCH_WIDTH - blur, 0.5 * HATCH_WIDTH + blur, from_line);
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let layer = light_layer(params.light_layers);
    let uv = mesh.world_position.xy / params.field_size;
    let star_here = textureSample(star_light, light_sampler, uv, layer);
    let sources_here = textureSample(source_light, light_sampler, uv, layer);
    let sources = sources_here.rgb;
    let fog = 1.0 - textureSample(sight, light_sampler, uv, layer).r;
    let through_fog = textureSample(cloud_shade, light_sampler, uv, layer).r;
    let star = mix(star_here.g, star_here.r, PLANE_SHARE) * through_fog;
    var color = params.unlit_color.rgb + params.star_color.rgb * star
        + params.light_source_color.rgb * min(sources, vec3(LIGHT_SOURCE_LIMIT));
    color = mix(color, fogged(color), fog) + params.fog_hatch_color.rgb * hatching(mesh.world_position.xy) * fog;
    // Glimpsed things (a faint ship's flames, its shield's shimmer) fade with it.
    let clarity = drawn_clarity(mesh.instance_index, layer);
    let opacity = glimpse_opacity(params.glimpse, clarity);
    color = glimpsed(params.glimpse, color, clarity) * opacity;
    // `AlphaMode::Premultiplied`: alpha 0 adds the colour to what's behind; the fog's cover
    // hides some of it.
    return vec4(color, params.fog_cover * fog * opacity);
}
