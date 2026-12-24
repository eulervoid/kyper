// The media shading model (PLAN §7.4): how the fog clouds, smoke, blast dust and the dust
// motes turn the light that reaches them into the light they scatter, and how sight shadow
// (the fog of war) looks. Plain WGSL, without imports or bindings: materials import it, and
// the particle shaders (bevy_hanabi), which can't import, include it as text
// (`lighting::MEDIA_WGSL`). Change it here only.

/// Sight shadows (fog) keep this share of a colour's brightness and of its saturation.
const FOG_OF_WAR_BRIGHTNESS: f32 = 0.35;
const FOG_OF_WAR_SATURATION: f32 = 0.2;

/// The lamps' light in a medium eases into this brightness (its brightest channel), keeping
/// its hue: near a lamp, it stays its own colour instead of washing out into white.
const MEDIA_LAMP_KNEE: f32 = 8.0;
/// The lamps' light in a medium is this much more saturated, so a coloured lamp still tints
/// it clearly through its grey and the tonemapping.
const MEDIA_LAMP_SATURATION: f32 = 1.4;

/// How `color` looks in sight shadow: darker and nearly grey.
fn fogged(color: vec3<f32>) -> vec3<f32> {
    let grey = vec3(dot(color, vec3(0.2126, 0.7152, 0.0722)));
    return mix(grey, color, FOG_OF_WAR_SATURATION) * FOG_OF_WAR_BRIGHTNESS;
}

/// `color` eased into a brightness of `MEDIA_LAMP_KNEE` (its brightest channel), keeping
/// its hue, and made more saturated.
fn media_lamp_light(color: vec3<f32>) -> vec3<f32> {
    let eased = color / (1.0 + max(color.r, max(color.g, color.b)) / MEDIA_LAMP_KNEE);
    let grey = vec3(dot(eased, vec3(0.2126, 0.7152, 0.0722)));
    return max(mix(grey, eased, MEDIA_LAMP_SATURATION), vec3(0.0));
}

/// What is left to see of the star's light (`star`) on something the lamps light too
/// (`lamps`), both as bright as they'd be drawn alone: a lamp much brighter than the star
/// drowns it out, so the edge of a star shadow nearly vanishes there, and one much dimmer
/// leaves it as it is. Surfaces and media alike add their light up this way. More of either
/// light never makes the sum darker.
fn starlight_beside_lamps(star: vec3<f32>, lamps: vec3<f32>) -> vec3<f32> {
    let luminance = vec3(0.2126, 0.7152, 0.0722);
    let star_brightness = dot(star, luminance);
    let lamp_brightness = dot(lamps, luminance);
    let star_squared = star_brightness * star_brightness;
    return star * (star_squared / max(star_squared + lamp_brightness * lamp_brightness, 1e-12));
}

/// The light a medium scatters (before its albedo): the star's light where it reaches
/// (`star_reach`, 0..1, past the rocks and the fog), the lamps' light (`lamps`, in their
/// colours, past the cross-sections and the fog), scattered `lamp_gain` times as strongly as
/// a surface takes it, which drowns out the star's where it is the brighter
/// (`starlight_beside_lamps`), and the ambient light. Out of the view's sight, fog the result
/// (`fogged`).
fn media_light(
    star_color: vec3<f32>,
    star_reach: f32,
    lamps: vec3<f32>,
    lamp_gain: f32,
    ambient: vec3<f32>,
) -> vec3<f32> {
    let lamp_light = media_lamp_light(lamp_gain * lamps);
    return starlight_beside_lamps(star_color * star_reach, lamp_light) + lamp_light + ambient;
}

/// The share of the light that reaches a point inside a medium past an optical depth
/// `depth` of it: what crosses unscattered, plus a wider, weaker lobe that stands in for the
/// light bouncing around inside, so the medium's far side and core are dark but not black.
fn media_self_shadow(depth: f32) -> f32 {
    return (exp(-depth) + 0.5 * exp(-0.3 * depth)) / 1.5;
}

// The media grid's layout (`media_grid.rs`; a test checks they match).
const MEDIA_GRID_SIZE: vec2<f32> = vec2(220.0, 104.0);
const MEDIA_GRID_BOTTOM: f32 = -2.0;
const MEDIA_GRID_LAYER_STEP: f32 = 0.5;
const MEDIA_GRID_HEIGHTS: u32 = 13u;
const MEDIA_GRID_LAYERS_PER_VIEW: u32 = 14u;

/// The light the media grid `grid` holds for view `view` at `point`, between the two height
/// layers around it: rgb = the lamps' light, a = the star's share.
fn media_grid_light(grid: texture_2d_array<f32>, grid_sampler: sampler, view: u32, point: vec3<f32>) -> vec4<f32> {
    let uv = point.xy / MEDIA_GRID_SIZE;
    let height = clamp((point.z - MEDIA_GRID_BOTTOM) / MEDIA_GRID_LAYER_STEP, 0.0, f32(MEDIA_GRID_HEIGHTS - 1u));
    let below = min(u32(height), MEDIA_GRID_HEIGHTS - 2u);
    let first = view * MEDIA_GRID_LAYERS_PER_VIEW + below;
    let lower = textureSampleLevel(grid, grid_sampler, uv, first, 0.0);
    let upper = textureSampleLevel(grid, grid_sampler, uv, first + 1u, 0.0);
    return mix(lower, upper, height - f32(below));
}

/// Whether view `view`'s ship sees `point` (0..1), from the media grid `grid`.
fn media_grid_in_sight(grid: texture_2d_array<f32>, grid_sampler: sampler, view: u32, point: vec2<f32>) -> f32 {
    let layer = view * MEDIA_GRID_LAYERS_PER_VIEW + MEDIA_GRID_HEIGHTS;
    return textureSampleLevel(grid, grid_sampler, point / MEDIA_GRID_SIZE, layer, 0.0).r;
}

/// The star's light in the haze where view `view` draws it over `point` of the plane, from the
/// media grid `grid` (`haze_starlight` in `media_grid.wesl`).
fn media_grid_haze_starlight(grid: texture_2d_array<f32>, grid_sampler: sampler, view: u32, point: vec2<f32>) -> f32 {
    let layer = view * MEDIA_GRID_LAYERS_PER_VIEW + MEDIA_GRID_HEIGHTS;
    return textureSampleLevel(grid, grid_sampler, point / MEDIA_GRID_SIZE, layer, 0.0).g;
}

/// The point at `height` on the ray from `camera` through `point`: there, `point` is drawn
/// at the same spot of the screen.
fn drawn_over(camera: vec3<f32>, point: vec3<f32>, height: f32) -> vec3<f32> {
    return camera + (point - camera) * (camera.z - height) / (camera.z - point.z);
}
