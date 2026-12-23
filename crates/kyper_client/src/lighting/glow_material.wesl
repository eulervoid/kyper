// Faint additive surfaces and specks (the dust, its motes, the grid, explosion glows),
// glowing where light reaches them and fading in sight shadow (see `materials.rs`).
import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_view_bindings::{lights, view},
    mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
    shadows::fetch_directional_shadow,
};
import super::media::{drawn_over, media_lamp_light, media_grid_light, starlight_beside_lamps};
import super::visibility::{view_index, drawn_clarity, glimpse_opacity, glimpsed};
import super::slice_visibility::{in_sight, occlusion_looks, out_of_sight};
import super::fog_shade::star_through_fog;

struct GlowParams {
    unlit_color: vec4<f32>,
    star_color: vec4<f32>,
    lamp_color: vec4<f32>,
    // How many times as strongly it takes the lamps' light as a surface.
    lamp_gain: f32,
    // `GLOW_*`.
    kind: u32,
    // x = faint brightness, y = faint saturation, z = opaque clarity (`GlimpseLooks`).
    glimpse: vec4<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: GlowParams;
// The media grid (`media_grid.rs`).
@group(constants::MATERIAL_BIND_GROUP) @binding(123) var media_grid: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(124) var media_grid_sampler: sampler;

/// `GlowKind` in `materials.rs`: the ground is what the fog of war is drawn on (the dust
/// sheet), the specks are the dust motes.
const GLOW_GROUND: u32 = 1u;
const GLOW_SPECKS: u32 = 2u;

/// A speck is drawn at least this wide (its radius, in pixels).
const SPECK_MIN_RADIUS: f32 = 0.7;

/// `OcclusionStyle` in `occlusion.rs`.
const STYLE_HATCHING: u32 = 0u;
const STYLE_DOTS: u32 = 1u;
const STYLE_VEIL: u32 = 2u;
const STYLE_EDGE: u32 = 3u;
const STYLE_VEIL_AND_EDGE: u32 = 4u;

/// Line width of the hatching, as a share of its spacing.
const HATCH_WIDTH: f32 = 0.11;

/// 1 on the hatch lines, 0 between them, antialiased.
fn hatching(position: vec2<f32>, spacing: f32) -> f32 {
    let across = (position.x + position.y) * 0.70710678 / spacing;
    let from_line = abs(fract(across) - 0.5) * spacing;
    let blur = max(fwidth(across) * spacing, 1e-4);
    let width = HATCH_WIDTH * spacing;
    return 1.0 - smoothstep(0.5 * width - blur, 0.5 * width + blur, from_line);
}

/// 1 on the dots of a grid `spacing` apart, `radius` px across, 0 between them.
fn dots(position: vec2<f32>, spacing: f32, radius: f32, metres_per_pixel: f32) -> f32 {
    let from_dot = length(fract(position / spacing) - 0.5) * spacing / max(metres_per_pixel, 1e-6);
    return 1.0 - smoothstep(radius - 0.5, radius + 0.5, from_dot);
}

/// 1 on the out-of-sight side of the edge of what the view's ship sees, within `step_x` and
/// `step_y` (a line's width, in metres along the screen's axes), 0 elsewhere.
fn sight_edge(view: u32, point: vec2<f32>, seen: f32, step_x: vec2<f32>, step_y: vec2<f32>) -> f32 {
    var edge = 0.0;
    edge = max(edge, in_sight(view, point + step_x) - seen);
    edge = max(edge, in_sight(view, point - step_x) - seen);
    edge = max(edge, in_sight(view, point + step_y) - seen);
    edge = max(edge, in_sight(view, point - step_y) - seen);
    return saturate(edge);
}

/// What the ground shows out of sight (`OcclusionLooks`): rgb added, a how much of what
/// lies behind it is hidden. `fog` is how far out of sight the point is (0..1).
fn occluded_ground(view: u32, point: vec2<f32>, fog: f32, step_x: vec2<f32>, step_y: vec2<f32>) -> vec4<f32> {
    let looks = occlusion_looks();
    let cover = looks.veil.a * fog;
    let metres_per_pixel = 0.5 * (length(step_x) + length(step_y)) / max(looks.edge.a, 1e-3);
    switch looks.style {
        case STYLE_HATCHING: {
            return vec4(looks.pattern.rgb * hatching(point, looks.pattern.a) * fog, cover);
        }
        case STYLE_DOTS: {
            return vec4(looks.pattern.rgb * dots(point, looks.pattern.a, looks.tint.a, metres_per_pixel) * fog, cover);
        }
        case STYLE_VEIL: {
            return vec4(looks.veil.rgb * fog, cover);
        }
        case STYLE_EDGE: {
            let edge = sight_edge(view, point, 1.0 - fog, step_x, step_y);
            return vec4(looks.edge.rgb * edge, cover);
        }
        case STYLE_VEIL_AND_EDGE: {
            let edge = sight_edge(view, point, 1.0 - fog, step_x, step_y);
            return vec4(looks.veil.rgb * fog + looks.edge.rgb * edge, cover);
        }
        default: {
            return vec4(0.0, 0.0, 0.0, cover);
        }
    }
}

/// The share of the star's light that reaches `point`: Bevy's star shadow map (soft, PCSS),
/// and the fog its ray crosses.
fn star_reach(point: vec3<f32>, frag_coord: vec2<f32>) -> f32 {
    if lights.n_directional_lights == 0u {
        return 0.0;
    }
    let star = lights.directional_lights[0];
    var reach = star_through_fog(point, star.direction_to_light);
    if (star.flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) != 0u {
        let view_z = (view.view_from_world * vec4(point, 1.0)).z;
        reach *= fetch_directional_shadow(0u, vec4(point, 1.0), star.direction_to_light, view_z, frag_coord);
    }
    return reach;
}

/// How bright a speck is at `offset` from its centre (in its radii), a pixel being
/// `pixel_radii` wide: a soft dot, as much dimmer as it is drawn wider than the speck is, so
/// it gives off the same light at any resolution.
fn speck_brightness(offset: vec2<f32>, pixel_radii: f32) -> f32 {
    let radius = max(1.0, SPECK_MIN_RADIUS * pixel_radii);
    return exp(-dot(offset, offset) / (radius * radius)) / (radius * radius);
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let camera = view.world_position;
    let view = view_index();
    var point = mesh.world_position.xyz;
    if params.kind == GLOW_SPECKS {
        // The motes float further from the plane than the media grid and the lamps' cones
        // reach. They take the light and the sight of the plane where they are drawn over
        // it, so they show in a beam, and in the shadows in it, exactly where the dust sheet
        // does, however far their layer is from it, and stay dark over rocks.
        point = drawn_over(camera, point, 0.0);
    }
    // Below the plane (the dust sheet, the grid), the plane's light, which
    // the sim lights things by: the lamps' cones, 1 m up, would reach under it only further
    // out, so the dust would show less of what is lit; and the low star would shift a rock's
    // shadow by 8 times the depth, off a small rock and past the sim's footprint.
    let lit_point = vec3(point.xy, max(point.z, 0.0));
    let lamps = media_grid_light(media_grid, media_grid_sampler, view, lit_point).rgb;
    let lamp_light = params.lamp_color.rgb * media_lamp_light(params.lamp_gain * lamps);
    var color = params.unlit_color.rgb + lamp_light;
    if any(params.star_color.rgb > vec3(0.0)) {
        let starlight = params.star_color.rgb * star_reach(lit_point, mesh.position.xy);
        color += starlight_beside_lamps(starlight, lamp_light);
    }
    @if(VERTEX_UVS_A)
    if params.kind == GLOW_SPECKS {
        color *= speck_brightness(mesh.uv, length(dpdx(mesh.uv)));
    }
    let fog = 1.0 - in_sight(view, point.xy);
    color = mix(color, out_of_sight(color), fog);
    // The edge line's width in metres along the screen's axes, taken here, where every
    // pixel runs (derivatives).
    let width = occlusion_looks().edge.a;
    let step_x = dpdx(point.xy) * width;
    let step_y = dpdy(point.xy) * width;
    var cover = 0.0;
    if params.kind == GLOW_GROUND {
        let ground = occluded_ground(view, point.xy, fog, step_x, step_y);
        color += ground.rgb;
        cover = ground.a;
    }
    // Glimpsed things (a faint ship's flames, its shield's shimmer) fade with it.
    let clarity = drawn_clarity(mesh.instance_index, i32(view));
    let opacity = glimpse_opacity(params.glimpse, clarity);
    color = glimpsed(params.glimpse, color, clarity) * opacity;
    // `AlphaMode::Premultiplied`: alpha 0 adds the colour to what's behind; the ground's
    // cover out of sight hides some of it.
    return vec4(color, cover * opacity);
}
