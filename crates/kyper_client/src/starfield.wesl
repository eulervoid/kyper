// The background stars (`starfield.rs`), in the main pass and in the prepass: a small soft
// core in a faint halo. Their sizes are angles (in radians), so a star covers the same share
// of the view at any depth and resolution.
import bevy_pbr::{
    prepass::io as prepass_io,
    render::{mesh_functions, mesh_view_bindings::view, pbr_prepass_functions},
};

/// Radius at which the core has fallen to 1/e.
const CORE_RADIUS: f32 = 0.0005;
/// The core is drawn at least this wide (its radius, in pixels), and dimmed by as much as that
/// widens it: finer, it would pop in and out as TAA's jittered samples hit and miss it.
const CORE_MIN_RADIUS: f32 = 0.7;
/// Where the core ends, in its radii.
const CORE_REACH: f32 = 2.6;
/// Radius at which the strongest halo ends.
const HALO_RADIUS: f32 = 0.0075;
/// Brightness of the strongest halo beside the core, as a share of the core's.
const HALO_BRIGHTNESS: f32 = 0.02;
/// Pixels where a star is dimmer than this keep the motion of what lies behind it.
const LEAST_MOVING_LIGHT: f32 = 0.01;

struct StarVertex {
    @builtin(instance_index) instance_index: u32,
    // The star's place, the same for all corners.
    @location(0) position: vec3<f32>,
    // Which corner this is (-1 or 1 each way).
    @location(1) corner: vec2<f32>,
    // rgb: the core's light, a: how much of a halo it has (0..1).
    @location(2) light: vec4<f32>,
}

struct StarFragment {
    @builtin(position) position: vec4<f32>,
    // From the star's centre, in pixels.
    @location(0) offset: vec2<f32>,
    @location(1) @interpolate(flat) light: vec4<f32>,
    @location(2) @interpolate(flat) star_position: vec3<f32>,
}

fn pixels_per_radian() -> f32 {
    return 0.5 * view.viewport.w * view.clip_from_view[1][1];
}

fn core_radius() -> f32 {
    return max(CORE_RADIUS * pixels_per_radian(), CORE_MIN_RADIUS);
}

/// Radius (in pixels) at which the halo of a star ends.
fn halo_radius(halo: f32) -> f32 {
    return HALO_RADIUS * halo * pixels_per_radian();
}

@vertex
fn vertex(in: StarVertex) -> StarFragment {
    let world_from_local = mesh_functions::get_world_from_local(in.instance_index);
    let star = mesh_functions::mesh_position_local_to_world(world_from_local, vec4(in.position, 1.0));
    var out: StarFragment;
    out.offset = in.corner * max(CORE_REACH * core_radius(), halo_radius(in.light.a));
    out.position = view.clip_from_world * star;
    out.position += vec4(out.offset * 2.0 / view.viewport.zw * out.position.w, 0.0, 0.0);
    out.light = in.light;
    out.star_position = star.xyz;
    return out;
}

fn starlight(star: StarFragment) -> vec3<f32> {
    let distance = length(star.offset);
    let radius = core_radius();
    let widening = radius / (CORE_RADIUS * pixels_per_radian());
    let from_core = distance / radius;
    let core = exp(-from_core * from_core) / (widening * widening);
    // Steep at the core, and down to nothing at the halo's end.
    let from_halo = saturate(distance / max(halo_radius(star.light.a), 1e-3));
    let halo = HALO_BRIGHTNESS * star.light.a * pow(1.0 - from_halo, 3.0);
    return star.light.rgb * (core + halo);
}

@if(!PREPASS_PIPELINE)
@fragment
fn fragment(in: StarFragment) -> @location(0) vec4<f32> {
    return vec4(starlight(in), 0.0);
}

@if(PREPASS_PIPELINE && PREPASS_FRAGMENT)
@fragment
fn fragment(in: StarFragment) -> prepass_io::FragmentOutput {
    let light = starlight(in);
    if max(light.r, max(light.g, light.b)) < LEAST_MOVING_LIGHT {
        discard;
    }
    var out: prepass_io::FragmentOutput;
@if(UNCLIPPED_DEPTH_ORTHO_EMULATION)
    out.frag_depth = in.position.z;
@if(NORMAL_PREPASS)
    out.normal = vec4(0.0);
@if(MOTION_VECTOR_PREPASS) {
    let star = vec4(in.star_position, 1.0);
    out.motion_vector = pbr_prepass_functions::calculate_motion_vector(star, star);
}
    return out;
}

@if(PREPASS_PIPELINE && !PREPASS_FRAGMENT)
@fragment
fn fragment(in: StarFragment) {
    discard;
}
