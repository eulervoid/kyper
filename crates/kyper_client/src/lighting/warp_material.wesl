// A warp: a ragged rift that bends space, opens piece by piece, lets a hull through and closes
// again (see `warp_material.rs`). Everything is worked out per pixel on a flat panel, in metres.
import bevy_pbr::render::{
    forward_io::VertexOutput,
    mesh_functions,
    mesh_view_bindings::{view, view_transmission_texture, view_transmission_sampler},
};

/// `WarpParams` in `warp_material.rs`.
struct WarpParams {
    light: vec3<f32>,
    age: f32,
    rift: vec2<f32>,
    rift_at: f32,
    wake_from: f32,
    reach: f32,
    opening_secs: f32,
    hole_secs: f32,
    seconds: f32,
    seed: f32,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: WarpParams;

/// How much further red is bent than green, and green than blue, as a share, and at most (m): colours
/// further apart than that no longer belong to one picture.
const DISPERSION: f32 = 0.3;
const MOST_DISPERSION: f32 = 0.3;
/// What is left of the light of what shows through the rift.
const THROUGH_THE_RIFT: vec3<f32> = vec3(0.34, 0.28, 0.55);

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

/// Noise around the rift, seamless: `towards` is a unit vector, `channel` picks another one.
fn rim_noise(towards: vec2<f32>, frequency: f32, channel: f32) -> f32 {
    return noise(towards * frequency + vec2(params.seed * 1.37 + channel, channel * 0.61 - params.seed));
}

fn bell(offset: f32) -> f32 {
    return exp(-offset * offset);
}

fn span(point: vec2<f32>) -> f32 {
    return sqrt(dot(point, point));
}

/// The picture behind the panel at `place` (world space).
fn behind(place: vec3<f32>) -> vec3<f32> {
    let clip = view.clip_from_world * vec4(place, 1.0);
    let uv = clip.xy / clip.w * vec2(0.5, -0.5) + 0.5;
    return textureSampleLevel(view_transmission_texture, view_transmission_sampler, uv, 0.0).rgb;
}

/// What a point of the warp does.
struct Warped {
    /// How far (m) it shifts the picture.
    bend: vec2<f32>,
    /// How much of what shows there is seen through the rift (0..1).
    through: f32,
    /// The light it adds.
    light: vec3<f32>,
}

/// The rift. Every stretch of its rim opens and closes in its own time, as far as it likes, and
/// pulls at the space around it with its own strength.
fn rift(point: vec2<f32>) -> Warped {
    let age = params.age;
    var warped = Warped(vec2(0.0), 0.0, vec3(0.0));
    // The rift's own size, so that a small one is as ragged as a big one.
    let unit = params.rift.x;
    let from_middle = point - vec2(0.0, params.rift_at);
    if span(from_middle) >= params.reach {
        return warped;
    }
    let churn = params.seconds * 0.7;
    let swirl = vec2(
        noise(point / unit * 1.7 + vec2(params.seed, churn)),
        noise(point / unit * 1.7 + vec2(churn, -params.seed)),
    ) - 0.5;
    let fray = vec2(
        noise(point / unit * 5.0 + vec2(churn * 2.0, params.seed)),
        noise(point / unit * 5.0 + vec2(-params.seed, churn * 2.0)),
    ) - 0.5;
    let place = from_middle + swirl * unit * 0.8 + fray * unit * 0.3;
    let distance = max(span(place), 0.01);
    let outward = place / distance;
    let scaled = place / params.rift;
    let radius = max(span(scaled), 0.001);
    let towards = scaled / radius;
    // Metres for each step of `radius`.
    let metres = distance / radius;

    let broad = rim_noise(towards, 1.3, 0.0);
    let jags = rim_noise(towards, 4.3, 11.0);
    let teeth = rim_noise(towards, 13.0, 23.0);
    let late = smoothstep(0.2, 0.8, rim_noise(towards, 1.9, 41.0));
    let strength = smoothstep(0.15, 0.85, rim_noise(towards, 2.4, 67.0));

    // Cracks at first, wide open as the hull comes, then closing.
    let progress = clamp(1.0 + age / params.opening_secs, 0.0, 1.0);
    let cracks = smoothstep(0.3 + 0.4 * late, 0.6 + 0.4 * late, progress) * 0.42;
    let wide = smoothstep(-0.08, 0.1 + 0.15 * late, age);
    let closing = 1.0 - smoothstep(0.3 + 0.7 * strength, 0.9 + 1.2 * strength, age);
    let rim = mix(cracks, 1.0, wide) * closing
        * max(0.45 + 0.75 * broad + 0.55 * (jags - 0.5) + 0.25 * (teeth - 0.5), 0.05);
    let from_rim = (radius - rim) * metres;
    let is_open = smoothstep(0.02, 0.12, rim);

    // Space is drawn into the rift while it opens, thrown back as the hull comes, and swings
    // until it is still.
    let tension = progress * progress * (1.0 - wide) - wide * exp(-age / 0.55) * cos(age * 9.0);
    let fades = 1.0 - smoothstep(0.7, 1.0, span(from_middle) / params.reach);
    let width = unit * (0.3 + 0.9 * jags);
    let pull = tension * (0.25 + 1.1 * strength) * exp(-max(from_rim, 0.0) / width) * fades;
    let sideways = vec2(-outward.y, outward.x) * (broad - 0.5) * 2.2;
    let inner = smoothstep(0.0, 0.5 * unit, distance);
    warped.bend -= (outward + sideways) * pull * inner * unit * 0.55;

    // Through the rift: somewhere else, dark, small and the wrong way round.
    let hole = 1.0 - smoothstep(params.hole_secs * 0.3, params.hole_secs, age);
    warped.through = (1.0 - smoothstep(-0.12 * unit, 0.02 * unit, from_rim)) * is_open * hole;
    warped.bend += (from_middle * 1.7 + swirl * unit * 1.6) * warped.through;

    // A wave runs out, broken into pieces, each at its own pace.
    if age > 0.0 {
        let front = params.reach * (0.65 + 0.4 * broad) * (1.0 - exp(-age / 0.35));
        let thickness = unit * (0.25 + 0.4 * jags);
        let from_front = (distance - front) / thickness;
        let piece = smoothstep(0.35, 0.7, rim_noise(towards, 2.9, 83.0));
        warped.bend += outward * from_front * bell(from_front) * piece * thickness
            * exp(-age / 0.4) * fades * 1.3;
    }

    // Light only where the rim is thinnest: broken threads that flicker.
    let flicker = noise(vec2(teeth * 5.0 + params.seed, params.seconds * 6.0));
    let sparks = pow(rim_noise(towards, 6.0, 97.0), 2.0) * (0.4 + flicker);
    let lit = is_open * exp(-max(age, 0.0) / 0.6) * mix(progress * progress, 1.6, wide);
    warped.light += params.light * lit * (
        sparks * 2.2 * bell(from_rim / (0.025 * unit)) + sparks * 0.1 * exp(-abs(from_rim) / (0.1 * unit))
    );
    // And faint streaks deep inside.
    let depth = noise(from_middle / unit * vec2(4.0, 2.0) + vec2(params.seed, -params.seconds * 5.0));
    warped.light += params.light * warped.through * pow(depth, 5.0) * 0.12;
    return warped;
}

/// The wake of a hull on its way to the rift: space heaves in pieces along the lane.
fn wake(point: vec2<f32>) -> Warped {
    var warped = Warped(vec2(0.0), 0.0, vec3(0.0));
    let length = params.rift_at - params.wake_from;
    let along = (point.y - params.wake_from) / max(length, 0.01);
    if along <= 0.0 || along >= 1.0 {
        return warped;
    }
    let unit = params.rift.x;
    let own_time = noise(vec2(point.y * 0.21 + params.seed, 3.5));
    let since = params.age + (1.0 - along) * 0.35 - (own_time - 0.5) * 0.4;
    let heave = smoothstep(-0.15, 0.03, since) * exp(-max(since, 0.0) / 0.3)
        * smoothstep(0.35, 0.65, noise(vec2(point.y * 0.27 - params.seed, 8.5)))
        * smoothstep(0.0, 0.06, along) * (1.0 - smoothstep(0.75, 1.0, along));
    let shift = (noise(vec2(point.y * 0.35 + params.seed, 1.5)) - 0.5)
        + (noise(vec2(point.y * 1.7 - params.seed, 5.5)) - 0.5) * 0.35;
    let across = point.x - shift * unit * 0.9;
    let width = unit * (0.2 + 0.5 * noise(vec2(point.y * 0.5, params.seed)));
    warped.bend.x = across / width * bell(across / width) * heave * 2.4;
    let glint = pow(noise(vec2(point.y * 1.3 + params.seed, 6.5)), 3.0);
    warped.light = params.light * bell(across / 0.09) * heave * glint * 2.5;
    return warped;
}

@fragment
fn fragment(mesh: VertexOutput) -> @location(0) vec4<f32> {
    let at_rift = rift(mesh.uv);
    let in_wake = wake(mesh.uv);
    let shift = at_rift.bend + in_wake.bend;
    let light = at_rift.light + in_wake.light;

    // Beyond about a hundredth of a metre the bent picture replaces the straight one.
    let bends = max(smoothstep(0.004, 0.03, span(shift)), at_rift.through);
    if bends <= 0.0 && max(light.r, max(light.g, light.b)) < 0.001 {
        discard;
    }
    let bend = (mesh_functions::get_world_from_local(mesh.instance_index)
        * vec4(shift, 0.0, 0.0)).xyz;
    let here = mesh.world_position.xyz;
    let dispersion = min(DISPERSION, MOST_DISPERSION / max(span(shift), 0.01));
    let picture = vec3(
        behind(here - bend * (1.0 + dispersion)).r,
        behind(here - bend).g,
        behind(here - bend * (1.0 - dispersion)).b,
    ) * mix(vec3(1.0), THROUGH_THE_RIFT, at_rift.through);
    return vec4(picture * bends + light, bends);
}
