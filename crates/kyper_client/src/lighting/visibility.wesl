// How the visibility rule (PLAN §7.3) is drawn, per view: which view draws a thing, and
// glimpsed things fading by their drawn clarity, dithered. (What the view's ship sees comes
// from `slice_visibility.wesl`, how sight shadow looks from `media.wesl`.) Shared by every
// material that draws things in the world; import from here, don't copy.
import bevy_pbr::render::{mesh_functions, mesh_view_bindings::view};
import super::slice_visibility::{view_nearest, in_sight};

/// The view drawing this: the one whose camera is nearest the camera drawing it. Its
/// index is also its byte of a `MeshTag` and its part of the media grid.
fn view_index() -> u32 {
    return view_nearest(view.world_position.xy);
}

/// How clearly the view drawing this draws the thing it belongs to (0..1): its byte of the
/// mesh's tag (`DrawnClarity::mesh_tag` in `glimpse.rs`) says how faint it is (`view_index`
/// in `slice_visibility.wesl`). Untagged meshes are clear.
fn drawn_clarity(instance_index: u32, layer: i32) -> f32 {
    let faint = (mesh_functions::get_tag(instance_index) >> (8u * u32(layer))) & 0xffu;
    return 1.0 - f32(faint) / 255.0;
}

/// How opaque a thing drawn at `clarity` is (`GlimpseLooks::opacity`). `glimpse` is
/// `GlimpseLooks::shader_params`: x = faint brightness, y = faint saturation, z = opaque
/// clarity.
fn glimpse_opacity(glimpse: vec4<f32>, clarity: f32) -> f32 {
    return saturate(clarity / glimpse.z);
}

/// How `color` looks on a thing drawn at `clarity`: darker and greyer the fainter it is.
fn glimpsed(glimpse: vec4<f32>, color: vec3<f32>, clarity: f32) -> vec3<f32> {
    let grey = vec3(dot(color, vec3(0.2126, 0.7152, 0.0722)));
    let saturation = mix(glimpse.y, 1.0, clarity);
    return mix(grey, color, saturation) * mix(glimpse.x, 1.0, clarity);
}

/// A threshold in 0..1 per pixel (interleaved gradient noise): a thing at opacity `o` keeps
/// the pixels whose threshold is below `o`, an even scatter of that share.
fn dither_threshold(pixel: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(floor(pixel), vec2(0.06711056, 0.00583715))));
}

/// Whether a thing drawn at `clarity` drops the pixel at `pixel`: faint things turn
/// transparent by dropping a share of their pixels, so they stay in the opaque passes (no
/// sorting, depth for the fog). Every pass that draws it must drop the same ones.
fn dithered_out(glimpse: vec4<f32>, clarity: f32, pixel: vec2<f32>) -> bool {
    return glimpse_opacity(glimpse, clarity) <= dither_threshold(pixel);
}

/// `SightFog` in `scene_material.rs`.
const SIGHT_FOG_FOGGED: u32 = 0u;
const SIGHT_FOG_COVERED: u32 = 2u;

/// Whether the pixel at `pixel` of a thing with `sight_fog` is dropped because the view's ship
/// doesn't see `point`. Every pass that draws it must drop the same ones.
fn covered(sight_fog: u32, view: u32, point: vec2<f32>, pixel: vec2<f32>) -> bool {
    return sight_fog == SIGHT_FOG_COVERED && in_sight(view, point) <= dither_threshold(pixel);
}
