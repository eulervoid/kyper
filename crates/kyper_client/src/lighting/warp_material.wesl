// A warp: space bending, tearing open along a line, and settling again (see
// `warp_material.rs`). Everything is worked out per pixel on a flat panel, in metres.
import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_functions,
    mesh_view_bindings::{view, view_transmission_texture, view_transmission_sampler},
};

/// `WarpParams` in `warp_material.rs`.
struct WarpParams {
    light: vec3<f32>,
    charge: f32,
    lane_color: vec3<f32>,
    age: f32,
    hull: vec2<f32>,
    tear: vec2<f32>,
    ring_reach: f32,
    seconds: f32,
    seed: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: WarpParams;

const WHITE_HOT: vec3<f32> = vec3(1.0, 1.0, 1.0);
/// How far (m) apart the lane's chevrons are, and how fast (m/s) they run along it.
const CHEVRON_SPACING: f32 = 3.0;
const CHEVRON_SPEED: f32 = 5.0;
/// How much further red is bent than blue, as a share.
const DISPERSION: f32 = 0.35;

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

fn bell(offset: f32) -> f32 {
    return exp(-offset * offset);
}

/// The picture behind the panel at `place` (world space).
fn behind(place: vec3<f32>) -> vec3<f32> {
    let clip = view.clip_from_world * vec4(place, 1.0);
    let uv = clip.xy / clip.w * vec2(0.5, -0.5) + 0.5;
    return textureSampleLevel(view_transmission_texture, view_transmission_sampler, uv, 0.0).rgb;
}

/// What a point of the warp does: how far (m) it bends the picture, and the light it adds.
struct Warped {
    bend: vec2<f32>,
    light: vec3<f32>,
}

/// Space gathers along the line: light runs in along it towards the hull's place, waves close
/// in on that place, and at last a seam opens.
fn build_up(point: vec2<f32>, pixel: f32) -> Warped {
    let length = params.tear.y - params.tear.x;
    let from_start = point.y - params.tear.x;
    let across = point.x / params.hull.x;
    let charge = params.charge;
    var warped = Warped(vec2(0.0), vec3(0.0));

    // The lane fills from its start: chevrons pointing the way the hull comes, behind a front.
    let front = charge * length;
    let in_lane = step(abs(across), 1.12) * step(0.0, from_start) * step(from_start, length);
    let filled = in_lane * step(from_start, front);
    let chevron_at = (point.y + abs(point.x) * 0.55 - params.seconds * CHEVRON_SPEED)
        / CHEVRON_SPACING;
    let to_chevron = abs(fract(chevron_at) - 0.5) * CHEVRON_SPACING;
    let chevron = 1.0 - smoothstep(0.1, 0.1 + 1.5 * pixel, to_chevron);
    let front_line = bell((from_start - front) / 0.18) + 0.25 * exp(-max(front - from_start, 0.0) / 1.6) * filled;
    warped.light += params.lane_color
        * (filled * (0.035 + 0.32 * chevron) + in_lane * front_line * 0.9);

    // Threads of light, drawn in closer to the line as it gathers.
    let gathering = charge * charge;
    let reach = params.hull.x * mix(1.5, 0.75, charge);
    let near = bell(point.x / reach);
    let along = smoothstep(params.tear.x - 1.0, params.tear.x + 4.0, point.y)
        * (1.0 - smoothstep(params.tear.y - 2.0, params.tear.y + 1.0, point.y));
    let squeezed = across * mix(3.0, 6.5, charge);
    let run = params.seconds * mix(9.0, 26.0, charge);
    let threads = noise(vec2(squeezed * 1.7 + params.seed, (point.y - run) * 0.09))
        * noise(vec2(squeezed * 3.9 - params.seed, (point.y - run * 1.6) * 0.16));
    let has_come = max(step(from_start, front), step(dot(params.lane_color, vec3(1.0)), 0.0));
    warped.light += params.light * pow(threads, 3.0) * near * along * has_come * gathering * 5.0;

    // The seam.
    let opening = smoothstep(0.72, 1.0, charge);
    let jag = (noise(vec2(point.y * 0.7 + params.seed, params.seconds * 7.0)) - 0.5) * 0.7
        + (noise(vec2(point.y * 2.9, params.seconds * 13.0 + params.seed)) - 0.5) * 0.25;
    let seam_ends = along * smoothstep(1.0 - opening, 1.25 - opening, 1.0 - abs(point.y) / length);
    let from_seam = abs(point.x + jag * params.hull.x * 0.35);
    warped.light += seam_ends * opening * (
        WHITE_HOT * bell(from_seam / (0.05 + 0.13 * opening)) * 3.0
        + params.light * exp(-from_seam / (0.25 + 0.6 * opening)) * 1.6
    );

    // Space leans in to the line, and waves close in on the hull's place.
    let lean = near * along * has_come * (0.25 * gathering + 0.75 * opening);
    warped.bend.x += sign(point.x) * lean * smoothstep(0.0, 0.8, abs(point.x));
    let ripple = sin(point.y * 1.3 - params.seconds * 11.0) * near * along * has_come * gathering;
    warped.bend.y += ripple * 0.3;
    let distance = span(point);
    let wave_reach = params.hull.y * 2.2;
    let wave = sin((distance + params.seconds * 7.0) * 1.6)
        * smoothstep(0.35, 1.0, charge) * (1.0 - smoothstep(0.3, 1.0, distance / wave_reach));
    warped.bend += point / max(distance, 0.3) * wave * 0.32;
    warped.light += params.light * pow(max(wave, 0.0), 6.0) * 0.12;
    return warped;
}

fn span(point: vec2<f32>) -> f32 {
    return sqrt(dot(point, point));
}

/// Space torn open in a flash, a shock ring running out, and the tear closing in glowing shreds.
fn tear_open(point: vec2<f32>, pixel: f32) -> Warped {
    let age = params.age;
    let length = params.tear.y - params.tear.x;
    var warped = Warped(vec2(0.0), vec3(0.0));

    // Wide open at once, then closing to a thread. Pointed at the far end.
    let along = smoothstep(params.tear.x, params.tear.x + length * 0.35, point.y)
        * (1.0 - smoothstep(params.tear.y - params.hull.y * 0.7, params.tear.y, point.y));
    let far_along = smoothstep(params.tear.x, params.tear.x + 3.0, point.y)
        * (1.0 - smoothstep(params.tear.y - 3.0, params.tear.y, point.y));
    let jag = (noise(vec2(point.y * 0.55 + params.seed, age * 3.0)) - 0.5)
        + (noise(vec2(point.y * 2.1 - params.seed, age * 5.0)) - 0.5) * 0.45;
    let from_line = abs(point.x + jag * params.hull.x * 0.45 * smoothstep(0.0, 0.25, age));
    let open = params.hull.x * 0.95 * exp(-age / 0.13) * along + 0.03;
    let flash = exp(-age / 0.11);
    warped.light += far_along * flash * (
        WHITE_HOT * bell(from_line / open) * 5.0
        + params.light * exp(-from_line / (open * 1.3 + 0.4)) * 4.0
    );

    // What is left of the tear: a jagged thread, breaking up.
    let left = exp(-age / 0.55) * (1.0 - smoothstep(1.6, 2.4, age));
    let shreds = noise(vec2(point.y * 0.45 + params.seed * 2.0, age * 1.2));
    let whole = smoothstep(age * 0.45 - 0.1, age * 0.45 + 0.15, shreds);
    let settled = smoothstep(0.05, 0.2, age);
    // It lets go of the hull first.
    let on_hull = 1.0 - smoothstep(params.hull.y, params.hull.y + 2.5, abs(point.y));
    let clear_of_hull = 1.0 - on_hull * smoothstep(0.15, 0.45, age);
    warped.light += far_along * settled * left * whole * clear_of_hull * (
        WHITE_HOT * bell(from_line / 0.09) * 2.2
        + params.light * exp(-from_line / 0.45) * 1.7
    );

    // Glowing filaments peel off it to both sides, fraying as they go.
    let spread = params.hull.x * (0.45 + 1.0 * sqrt(age));
    let swirl = vec2(noise(point * 0.4 + params.seed), noise(point * 0.4 - params.seed)) - 0.5;
    // Each side its own.
    let side = vec2(0.0, step(0.0, point.x) * 37.0);
    let drifting = vec2(abs(point.x) - age * 1.6, point.y * 0.22) + side + swirl * 2.2;
    let ridge = 1.0 - abs(noise(drifting * vec2(1.5, 1.0) + params.seed) * 2.0 - 1.0);
    let fine_ridge = 1.0 - abs(noise(drifting * vec2(4.0, 2.4) - params.seed) * 2.0 - 1.0);
    let frayed = smoothstep(0.1 + age * 0.3, 0.7 + age * 0.3, noise(point * 0.9 + age));
    let filaments = pow(ridge, 10.0) + 0.6 * pow(fine_ridge, 9.0) * pow(ridge, 2.0);
    let glowing = params.light * far_along * settled * exp(-age / 0.6) * bell(point.x / spread);
    warped.light += glowing * (filaments * frayed * 1.5 + 0.12);

    // The shock ring, round the hull's length at first and rounder as it grows.
    let run = 1.0 - exp(-age / 0.4);
    let ring = params.ring_reach * run;
    let stretch = params.hull.y * (1.0 - run);
    let from_hull = vec2(point.x, sign(point.y) * max(abs(point.y) - stretch, 0.0));
    let distance = span(from_hull);
    let outward = from_hull / max(distance, 0.01);
    let weaker = exp(-age / 0.42);
    let thickness = params.ring_reach * (0.035 + 0.05 * run);
    let from_ring = (distance - ring) / thickness;
    let shock = bell(from_ring) * weaker;
    warped.bend += outward * from_ring * shock * thickness * 1.9;
    warped.bend += outward * bell(from_ring * 0.6 + 1.0) * weaker * thickness * 0.5;
    let grain = 0.6 + 0.8 * noise(vec2(atan2(point.y, point.x) * 9.0, params.seed + age * 2.0));
    warped.light += params.light * (
        bell(from_ring / 0.28) * 0.75 + step(from_ring, 0.0) * exp(from_ring / 1.4) * 0.16
    ) * weaker * grain;

    // Space springs back around the tear.
    let spring = exp(-age / 0.45) * cos(age * 15.0);
    let near = bell(point.x / (params.hull.x * 1.3)) * far_along;
    warped.bend.x += sign(point.x) * smoothstep(0.0, 0.8, abs(point.x)) * near * spring * 1.3;
    return warped;
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let point = mesh.uv;
    let pixel = max(fwidth(point.x) + fwidth(point.y), 1e-4);
    var warped: Warped;
    if params.age < 0.0 {
        warped = build_up(point, pixel);
    } else {
        warped = tear_open(point, pixel);
    }

    // Beyond about a hundredth of a metre the bent picture replaces the straight one.
    let bends = smoothstep(0.004, 0.03, span(warped.bend));
    if bends <= 0.0 && max(warped.light.r, max(warped.light.g, warped.light.b)) < 0.001 {
        discard;
    }
    let bend = (mesh_functions::get_world_from_local(mesh.instance_index)
        * vec4(warped.bend, 0.0, 0.0)).xyz;
    let here = mesh.world_position.xyz;
    let picture = vec3(
        behind(here - bend * (1.0 + DISPERSION)).r,
        behind(here - bend).g,
        behind(here - bend * (1.0 - DISPERSION)).b,
    );
    return vec4(picture * bends + warped.light, bends);
}
