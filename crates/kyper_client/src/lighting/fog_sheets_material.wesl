// The fog clouds drawn from their sheets (see `fog_sheets.rs`): each view ray crosses the
// sheets, which shift against each other as the camera moves, so one shows through another.
// A step costs two texture reads: the noise and the star's light are in the maps.
import bevy_pbr::{
    render::{
        forward_io::VertexOutput,
        mesh_view_bindings::{globals, lights, view},
        mesh_view_types::DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT,
        shadows::fetch_directional_shadow,
        view_transformations::{frag_coord_to_ndc, position_ndc_to_world},
    },
    prepass::utils::prepass_depth,
};
import super::media::{media_light, media_grid_light};
import super::visibility::view_index;
import super::fog_shade::{sheet_weights, SHEETS_BOTTOM};
import super::slice_visibility::{in_sight, out_of_sight};

/// `FogSheetsParams` in `fog_sheets.rs`.
struct FogSheetsParams {
    ambient_color: vec3<f32>,
    star_color: vec3<f32>,
    /// World size (m) of the maps.
    size: vec2<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: FogSheetsParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var density_map: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var density_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var starlight_map: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var starlight_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var noise_texture: texture_3d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(6) var noise_sampler: sampler;
@group(constants::MATERIAL_BIND_GROUP) @binding(123) var media_grid: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(124) var media_grid_sampler: sampler;

/// Steps each view ray takes from the fog's top to its bottom.
const STEPS: i32 = 10;
/// Extinction (per m) at density 1.
const EXTINCTION: f32 = 0.38;
/// The least share of a pixel for which a step reads the star's shadow map itself; fainter
/// ones take the shadow of the step above.
const SHADOW_SHARE: f32 = 0.03;
const ALBEDO: vec3<f32> = vec3(0.25, 0.265, 0.29);
const STAR_GAIN: f32 = 0.85;
/// The ambient light at the fog's bottom and top: its depths are darker.
const AMBIENT_BOTTOM: f32 = 0.15;
const AMBIENT_TOP: f32 = 0.6;
const LAMP_GAIN: f32 = 3.0;
const DRIFT: vec2<f32> = vec2(0.35, 0.12);
const TINT_SCALE: f32 = 50.0;
const TINT_STRENGTH: f32 = 0.09;
const NOISE_CELLS: f32 = 8.0;

/// `fog_tint` in `fog_material.wesl`.
fn fog_tint(point: vec2<f32>, time: f32) -> vec3<f32> {
    let at = (point - DRIFT * time) / (TINT_SCALE * NOISE_CELLS);
    let noise = textureSampleLevel(noise_texture, noise_sampler, vec3(at, 0.37), 0.0).ba;
    let axes = clamp((noise - 0.5) * 2.0, vec2(-1.0), vec2(1.0)) * TINT_STRENGTH;
    return vec3(1.0) + axes.x * vec3(1.0, -0.05, -1.0) + axes.y * vec3(0.6, -1.0, 1.0);
}

/// The share of the star's light the solid bodies let through to `point`.
fn star_unshadowed(point: vec3<f32>, towards_star: vec3<f32>, frag_coord: vec2<f32>) -> f32 {
    if (lights.directional_lights[0].flags & DIRECTIONAL_LIGHT_FLAGS_SHADOWS_ENABLED_BIT) == 0u {
        return 1.0;
    }
    let view_z = (view.view_from_world * vec4(point, 1.0)).z;
    return fetch_directional_shadow(0u, vec4(point, 1.0), towards_star, view_z, frag_coord);
}

/// `pixel_jitter` in `fog_material.wesl`.
fn pixel_jitter(frag_coord: vec2<f32>) -> f32 {
    let pattern = fract(52.9829189 * fract(dot(frag_coord, vec2(0.06711056, 0.00583715))));
    return fract(pattern + 0.618034 * f32(globals.frame_count % 64u));
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let eye = view.world_position;
    let entry = mesh.world_position.xyz;
    let direction = normalize(entry - eye);
    if direction.z > -1e-3 {
        discard;
    }
    let view = view_index();
    let bottom_length = (SHEETS_BOTTOM - entry.z) / direction.z;
    var march_length = bottom_length;
    @if(DEPTH_PREPASS) {
        let depth = prepass_depth(mesh.position, 0u);
        if depth > 0.0 {
            let ndc = frag_coord_to_ndc(vec4(mesh.position.xy, depth, 1.0));
            let opaque = position_ndc_to_world(ndc);
            march_length = min(march_length, max(dot(opaque - entry, direction), 0.0));
        }
    }

    if march_length <= 0.0 {
        discard;
    }
    // Outside the maps they wrap round. They cover all that a view shows, so the fog fades
    // out only in windows wider than 32:9, before its rays leave the maps lower down.
    let offset = abs(entry.xy - eye.xy) / (0.5 * params.size);
    let inside = 1.0 - smoothstep(0.85, 0.91, max(offset.x, offset.y));
    if inside <= 0.0 {
        discard;
    }

    let has_star = lights.n_directional_lights > 0u;
    let towards_star = select(vec3(0.0, 0.0, 1.0), lights.directional_lights[0].direction_to_light, has_star);
    let plane_length = -entry.z / direction.z;
    let step_length = march_length / f32(STEPS);
    let jitter = pixel_jitter(mesh.position.xy);
    var transmittance = 1.0;
    var light = vec3(0.0);
    // Weighted by how much of it shows, where the fog lies.
    var shown = 0.0;
    var shown_length = 0.0;
    var unshadowed = -1.0;
    for (var i = 0; i < STEPS; i++) {
        let along = (f32(i) + jitter) * step_length;
        let point = entry + direction * along;
        let weights = sheet_weights(point.z);
        let uv = point.xy / params.size;
        let density = dot(textureSampleLevel(density_map, density_sampler, uv, view, 0.0), weights);
        let coverage = 1.0 - exp(-EXTINCTION * density * step_length);
        if coverage < 0.002 {
            continue;
        }
        let share = transmittance * coverage;
        var star_reach = 0.0;
        if has_star {
            if unshadowed < 0.0 || share > SHADOW_SHARE {
                unshadowed = star_unshadowed(point, towards_star, mesh.position.xy);
            }
            let starlight = textureSampleLevel(starlight_map, starlight_sampler, uv, view, 0.0);
            star_reach = STAR_GAIN * unshadowed * dot(starlight, weights) / max(dot(weights, vec4(1.0)), 1e-3);
        }
        // The rocks block the lamps at the plane. Fog beside a rock but below the plane lies
        // under the rock, as the view rays lean outwards: it takes the light from where its
        // ray crossed the plane, or a dark seam ran round the rock.
        let lit_at = entry + direction * min(along, plane_length);
        let lamps = media_grid_light(media_grid, media_grid_sampler, view, lit_at).rgb;
        let ambient = mix(AMBIENT_BOTTOM, AMBIENT_TOP, saturate((point.z - SHEETS_BOTTOM) / (entry.z - SHEETS_BOTTOM)));
        light += share * media_light(params.star_color, star_reach, lamps, LAMP_GAIN, ambient * params.ambient_color);
        shown += share;
        shown_length += share * along;
        transmittance *= 1.0 - coverage;
        if transmittance < 0.01 {
            break;
        }
    }
    if shown < 0.001 {
        discard;
    }
    let at = entry + direction * shown_length / shown;
    // Sight, too, is blocked at the plane.
    let seen_at = entry + direction * min(shown_length / shown, plane_length);
    light *= ALBEDO * fog_tint(at.xy, globals.time);
    light = mix(out_of_sight(light), light, in_sight(view, seen_at.xy));
    return vec4(light, 1.0 - transmittance) * inside;
}
