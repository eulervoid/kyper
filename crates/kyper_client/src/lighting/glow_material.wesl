// Faint additive surfaces in the plane, glowing where light reaches and fading in sight
// shadow (see `lighting/mod.rs`).
import bevy_pbr::render::forward_io::VertexOutput;
import bevy_pbr::render::mesh_view_bindings::view;
import bevy_pbr::render::mesh_functions;

/// `LightLayers` in `materials.rs`: where each layer of the light texture is centred.
struct LightLayers {
    centers: array<vec4<f32>, 2>,
    count: u32,
}

/// The layer of the light texture traced around the view drawing this: the one whose
/// field centre is nearest the view's camera. (The same in `lit_material.wesl`.)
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
// r = hard star, g = soft star, b = star ceiling times a, a = 1 where an occluder blocks the
// star at some height (see `star_light` in `light_field.wesl`).
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var star_light: texture_2d_array<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var light_sampler: sampler;
// rgb = the light sources' light, in their colours; a = the star ceiling's penumbra (half its
// width) times `star_light.a`.
@group(constants::MATERIAL_BIND_GROUP) @binding(3) var source_light: texture_2d_array<f32>;
// r = 1 where the view's ship sees, 0 in sight shadow.
@group(constants::MATERIAL_BIND_GROUP) @binding(4) var sight: texture_2d_array<f32>;
// r = the share of the star's light the fog clouds let through (see `light_field.wesl`).
@group(constants::MATERIAL_BIND_GROUP) @binding(5) var cloud_shade: texture_2d_array<f32>;

/// Share of the star glow that follows the shadow in the plane, so its edge reads crisply;
/// the rest follows the soft trails.
const PLANE_SHARE: f32 = 0.55;

/// The star in the plane: the sim's hard test (`star_light.r`) where the shadow's edge is
/// near its caster, fading out over the star's penumbra towards the tip, centred on the
/// sim's tip. Read from the star ceiling like rock surfaces do (`lit_material.wesl`), at
/// height 0.
fn star_in_plane(star_here: vec4<f32>, sources_here: vec4<f32>) -> f32 {
    let blocked = star_here.a;
    let ceiling = star_here.b / max(blocked, 1e-4);
    let penumbra = max(sources_here.a / max(blocked, 1e-4), 1e-4);
    let below_ceiling = 1.0 - smoothstep(ceiling - penumbra, ceiling + penumbra, 0.0);
    return 1.0 - blocked * below_ceiling;
}
/// Light-source light saturates here; only flashes get near it.
const LIGHT_SOURCE_LIMIT: f32 = 6.0;

/// Sight shadows (fog) keep this share of a colour's brightness and of its saturation.
/// (The same in `lit_material.wesl`.)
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
/// (The same in `lit_material.wesl`, `lit_prepass.wesl` and `glow_material.wesl`.)
fn drawn_clarity(instance_index: u32, layer: i32) -> f32 {
    let faint = (mesh_functions::get_tag(instance_index) >> (8u * u32(layer))) & 0xffu;
    return 1.0 - f32(faint) / 255.0;
}

/// How opaque a thing drawn at `clarity` is (`GlimpseLooks::opacity`).
fn glimpse_opacity(glimpse: vec4<f32>, clarity: f32) -> f32 {
    return saturate(clarity / glimpse.z);
}

/// How `color` looks on a thing drawn at `clarity`: darker and greyer the fainter it is.
fn glimpsed(glimpse: vec4<f32>, color: vec3<f32>, clarity: f32) -> vec3<f32> {
    let grey = vec3(dot(color, vec3(0.2126, 0.7152, 0.0722)));
    let saturation = mix(glimpse.y, 1.0, clarity);
    return mix(grey, color, saturation) * mix(glimpse.x, 1.0, clarity);
}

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
    let star = mix(star_here.g, star_in_plane(star_here, sources_here), PLANE_SHARE) * through_fog;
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
