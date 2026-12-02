// How the visibility rule (PLAN §7.3) is drawn, per view: the light layer a view reads,
// sight shadows as fog, and glimpsed things fading by their drawn clarity, dithered. Shared
// by every material that draws things in the world; import from here, don't copy.
import bevy_pbr::render::mesh_view_bindings::view;
import bevy_pbr::render::mesh_functions;

/// `LightLayers` in `materials.rs`: where each layer of the light texture is centred.
struct LightLayers {
    centers: array<vec4<f32>, 2>,
    count: u32,
}

/// The layer of the light texture traced around the view drawing this: the one whose
/// field centre is nearest the view's camera. Also the view's index, for `drawn_clarity`.
fn light_layer(layers: LightLayers) -> i32 {
    let eye = view.world_position.xy;
    var nearest = 0;
    var nearest_distance = 1e30;
    for (var i = 0u; i < layers.count; i++) {
        let offset = layers.centers[i].xy - eye;
        let distance = dot(offset, offset);
        if distance < nearest_distance {
            nearest_distance = distance;
            nearest = i32(i);
        }
    }
    return nearest;
}

/// Sight shadows (fog) keep this share of a colour's brightness and of its saturation.
const FOG_BRIGHTNESS: f32 = 0.35;
const FOG_SATURATION: f32 = 0.2;

/// How `color` looks in sight shadow: darker and nearly grey.
fn fogged(color: vec3<f32>) -> vec3<f32> {
    let grey = vec3(dot(color, vec3(0.2126, 0.7152, 0.0722)));
    return mix(grey, color, FOG_SATURATION) * FOG_BRIGHTNESS;
}

/// How clearly the view drawing this draws the thing it belongs to (0..1): its byte of the
/// mesh's tag (`DrawnClarity::mesh_tag` in `glimpse.rs`) says how faint it is. The view is
/// the light layer's: one field per view, in view order. Untagged meshes are clear.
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
