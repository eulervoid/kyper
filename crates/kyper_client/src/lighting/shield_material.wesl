// A shield's bubble: a glossy, see-through film over the hull, bright at its rim, lit where
// it was struck (see `shield_material.rs`). Drawn on a flat panel: the shape is worked out
// per pixel, so it is as sharp and round as the screen allows at any zoom.
import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_functions,
};
import super::visibility::{view_index, drawn_clarity, glimpse_opacity, glimpsed};
import super::slice_visibility::{in_sight, out_of_sight};

/// `MAX_EDGES` and `MAX_STRIKES` in `shield_material.rs`.
const MAX_EDGES: u32 = 16u;
const MAX_STRIKES: u32 = 8u;

/// `ShieldParams` in `shield_material.rs`.
struct ShieldParams {
    edges: array<vec4<f32>, MAX_EDGES>,
    strikes: array<vec4<f32>, MAX_STRIKES>,
    glimpse: vec4<f32>,
    edge_count: u32,
    strike_count: u32,
    margin: f32,
    smoothing: f32,
    depth: f32,
    film: f32,
    weakness: f32,
    burst_growth: f32,
    burst: f32,
    recharge: f32,
    recharge_front: f32,
    seconds: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: ShieldParams;

const DEEP_BLUE: vec3<f32> = vec3(0.03, 0.26, 1.0);
const PALE_BLUE: vec3<f32> = vec3(0.12, 0.60, 1.0);
const WHITE_HOT: vec3<f32> = vec3(0.75, 0.95, 1.0);
/// How high the bubble arches, as a share of its half width.
const ARCH: f32 = 0.7;
/// Where the sheen's reflected light comes from (world space): up and to the left.
const SHEEN_LIGHT: vec3<f32> = vec3(-0.46, 0.56, 0.69);

/// `ShieldOutline::signed_distance` in `shield.rs`, with the outward direction there: x, y =
/// direction, z = distance (m), negative inside.
fn outline(point: vec2<f32>) -> vec3<f32> {
    var nearest = -1e6;
    for (var i = 0u; i < params.edge_count; i++) {
        nearest = max(nearest, dot(params.edges[i].xy, point) - params.edges[i].z);
    }
    var sum = 0.0;
    var direction = vec2(0.0);
    for (var i = 0u; i < params.edge_count; i++) {
        let distance = dot(params.edges[i].xy, point) - params.edges[i].z;
        let weight = exp((distance - nearest) / params.smoothing);
        sum += weight;
        direction += params.edges[i].xy * weight;
    }
    return vec3(direction / sum, nearest + params.smoothing * log(sum) - params.margin);
}

fn hash(cell: vec2<f32>) -> f32 {
    return fract(sin(dot(cell, vec2(127.1, 311.7))) * 43758.547);
}

fn noise(point: vec2<f32>) -> f32 {
    let cell = floor(point);
    let within = smoothstep(vec2(0.0), vec2(1.0), fract(point));
    return mix(
        mix(hash(cell), hash(cell + vec2(1.0, 0.0)), within.x),
        mix(hash(cell + vec2(0.0, 1.0)), hash(cell + vec2(1.0, 1.0)), within.x),
        within.y,
    );
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    // The panel's UVs are metres in the ship's own frame.
    let point = mesh.uv;
    let shape = outline(point);
    let inset = params.burst_growth - shape.z;
    let pixel = max(fwidth(shape.z), 1e-4);
    let inside = smoothstep(0.0, 1.5 * pixel, inset);

    // 0 at the rim, 1 over the middle, where the film faces the camera.
    let across = saturate(inset / (params.depth + params.burst_growth));
    let lean = 1.0 - across;
    let height = sqrt(max(1.0 - lean * lean, 0.0));
    let rim = pow(lean, 5.0) * 0.55 + exp(-inset / max(0.07, 1.5 * pixel));

    let outward = (mesh_functions::get_world_from_local(mesh.instance_index)
        * vec4(shape.xy, 0.0, 0.0)).xyz;
    let normal = normalize(vec3(outward.xy * lean, height + 0.02));
    let facing = max(dot(normal, normalize(SHEEN_LIGHT)), 0.0);
    let sheen = 0.5 * pow(facing, 60.0) + 0.14 * pow(facing, 9.0);

    // The whole film. A weak one is patchy.
    let jump = vec2(floor(params.seconds * 14.0) * 3.7);
    let patches = 0.6 * noise(point * 1.9 + jump) + 0.4 * noise(point * 5.3 - jump);
    let whole = mix(1.0, 0.25 + 0.95 * smoothstep(0.25, 0.75, patches), params.weakness);
    let film = 0.07 + rim + sheen;
    let tint = mix(PALE_BLUE, DEEP_BLUE, pow(lean, 2.0));
    var color = tint * film * params.film * whole;

    // The strikes: a white-hot spot, the film lit around it, and a wave running out.
    let on_film = vec3(point, height * params.depth * ARCH);
    for (var i = 0u; i < params.strike_count; i++) {
        let strike = params.strikes[i];
        let distance = length(on_film - vec3(strike.xy, 0.0));
        let reach = strike.w;
        let lit = exp(-distance * distance / (reach * reach));
        let core = exp(-distance * distance / (0.12 * reach * reach));
        let from_wave = (distance - 1.25 * reach) / (0.2 * reach);
        let wave = 0.3 * exp(-from_wave * from_wave);
        color += strike.z * whole * (
            PALE_BLUE * (lit * (0.35 + 2.0 * rim + 2.0 * sheen) + wave * (0.3 + rim))
            + WHITE_HOT * core * 0.9
        );
    }

    // Recharging: the film fills up from stern to bow behind a bright front.
    if params.recharge > 0.0 {
        let behind = params.recharge_front - point.y;
        let filled = smoothstep(-0.03, 0.03, behind);
        let front = exp(-behind * behind / 0.012) + 0.5 * exp(-max(behind, 0.0) / 0.35) * filled;
        let streams = 0.5 + 0.5 * sin((point.y - params.seconds * 5.0) * 9.0);
        color += params.recharge * (
            tint * filled * (0.10 + 1.1 * rim + sheen + 0.08 * streams)
            + WHITE_HOT * front * 0.8
        );
    }

    // Breaking: the rim flies apart, tearing into shreds.
    if params.burst > 0.0 {
        let torn = smoothstep(1.0 - params.burst, 1.25 - params.burst, noise(point * 1.7 + 11.0));
        let shell = exp(-inset / 0.18) + 0.03 * lean;
        color += mix(DEEP_BLUE, PALE_BLUE, params.burst) * shell * torn * params.burst * 5.0;
    }
    color *= inside;

    let view = view_index();
    let fog = 1.0 - in_sight(view, mesh.world_position.xy);
    color = mix(color, out_of_sight(color), fog);
    let clarity = drawn_clarity(mesh.instance_index, i32(view));
    color = glimpsed(params.glimpse, color, clarity) * glimpse_opacity(params.glimpse, clarity);
    // `AlphaMode::Premultiplied`: alpha 0 only adds, so the hull always shows through.
    return vec4(color, 0.0);
}
