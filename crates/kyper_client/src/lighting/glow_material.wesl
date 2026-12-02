// Faint additive surfaces and specks (the dust, its motes, the grid, explosion glows),
// glowing where light reaches them and fading in sight shadow (see `materials.rs`).
import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::{lights, view},
    mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    shadows::fetch_directional_shadow,
};
import super::media::{fogged, media_lamp_light, media_grid_light};
import super::visibility::{view_index, drawn_clarity, glimpse_opacity, glimpsed};
import super::slice_visibility::in_sight;
import super::fog_shade::star_through_fog;

struct GlowParams {
    unlit_color: vec4<f32>,
    star_color: vec4<f32>,
    lamp_color: vec4<f32>,
    fog_hatch_color: vec4<f32>,
    fog_cover: f32,
    // x = faint brightness, y = faint saturation, z = opaque clarity (`GlimpseLooks`).
    glimpse: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: GlowParams;
// The media grid (`media_grid.rs`).
@group(constants::MATERIAL_BIND_GROUP) @binding(123) var media_grid: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(124) var media_grid_sampler: sampler;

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

/// The share of the star's light that reaches `mesh`'s point: Bevy's star shadow map (soft,
/// PCSS), and the fog its ray crosses.
fn star_reach(mesh: VertexOutput) -> f32 {
    if lights.n_directional_lights == 0u {
        return 0.0;
    }
    let star = lights.directional_lights[0];
    var reach = star_through_fog(mesh.world_position.xyz, star.direction_to_light);
    if (star.flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
        let view_z = (view.view_from_world * mesh.world_position).z;
        reach *= fetch_directional_shadow(0u, mesh.world_position, star.direction_to_light, view_z, mesh.position.xy);
    }
    return reach;
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let view = view_index();
    let point = mesh.world_position.xyz;
    // Below the plane (the dust sheet, the grid, the lowest motes), the plane's light, which
    // the sim lights things by: the lamps' cones, 1 m up, would reach under it only further
    // out, so the dust would show less of what is lit.
    let lamps = media_grid_light(media_grid, media_grid_sampler, view, vec3(point.xy, max(point.z, 0.0))).rgb;
    var color = params.unlit_color.rgb + params.lamp_color.rgb * media_lamp_light(lamps);
    if any(params.star_color.rgb > vec3(0.0)) {
        color += params.star_color.rgb * star_reach(mesh);
    }
    let fog = 1.0 - in_sight(view, point.xy);
    color = mix(color, fogged(color), fog) + params.fog_hatch_color.rgb * hatching(point.xy) * fog;
    // Glimpsed things (a faint ship's flames, its shield's shimmer) fade with it.
    let clarity = drawn_clarity(mesh.instance_index, i32(view));
    let opacity = glimpse_opacity(params.glimpse, clarity);
    color = glimpsed(params.glimpse, color, clarity) * opacity;
    // `AlphaMode::Premultiplied`: alpha 0 adds the colour to what's behind; the fog's cover
    // hides some of it.
    return vec4(color, params.fog_cover * fog * opacity);
}
