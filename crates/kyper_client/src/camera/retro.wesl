// The retro pass over a view's image (`retro.rs`): fewer levels, ordered dithering.
import bevy_render::color_operations::{linear_rgb_to_oklab, oklab_to_linear_rgb};

/// `RetroParams` in `retro.rs`.
struct RetroParams {
    mode: u32,
    levels: u32,
    dark_levels: f32,
    pattern: u32,
    cell_size: u32,
    dither_strength: f32,
    anchor: vec2<f32>,
    screen_size: vec2<f32>,
}

@group(constants::MATERIAL_BIND_GROUP) @binding(0) var<uniform> params: RetroParams;
@group(constants::MATERIAL_BIND_GROUP) @binding(1) var image: texture_2d<f32>;
@group(constants::MATERIAL_BIND_GROUP) @binding(2) var image_sampler: sampler;

/// `RetroMode`.
const MODE_OFF: u32 = 0u;
const MODE_LIGHTNESS: u32 = 1u;
const MODE_CHANNELS: u32 = 2u;
const MODE_PALETTE: u32 = 3u;
/// `DitherPattern`.
const PATTERN_BAYER4: u32 = 0u;
const PATTERN_BAYER8: u32 = 1u;

/// The palette (sRGB): blue-blacks and cold greys for space and shade, warm whites for the
/// starlight, browns for rock and lit dust, and the signal colours (the sentry's red, the
/// laser, explosions, substances, shields, the charge cannon).
const PALETTE_SIZE: u32 = 20u;
const PALETTE: array<vec3<f32>, 20> = array<vec3<f32>, 20>(
    vec3(0.0, 0.0, 0.0),
    vec3(0.04, 0.05, 0.09),
    vec3(0.10, 0.12, 0.20),
    vec3(0.20, 0.23, 0.32),
    vec3(0.36, 0.38, 0.47),
    vec3(0.60, 0.61, 0.66),
    vec3(0.85, 0.82, 0.77),
    vec3(1.0, 0.97, 0.88),
    vec3(0.16, 0.11, 0.09),
    vec3(0.33, 0.24, 0.18),
    vec3(0.55, 0.42, 0.30),
    vec3(0.80, 0.66, 0.45),
    vec3(0.55, 0.10, 0.10),
    vec3(1.0, 0.30, 0.22),
    vec3(1.0, 0.62, 0.25),
    vec3(1.0, 0.88, 0.45),
    vec3(0.40, 1.0, 0.80),
    vec3(0.45, 0.80, 1.0),
    vec3(0.20, 0.35, 0.85),
    vec3(0.75, 0.50, 1.0),
);

struct FragmentInput {
    @builtin(position) position: vec4<f32>,
    @location(2) uv: vec2<f32>,
}

@fragment
fn fragment(in: FragmentInput) -> @location(0) vec4<f32> {
    // The image is sRGB, so this is linear. At full render scale, pixels lie on the texels'
    // centres, so filtering changes nothing.
    let color = textureSampleLevel(image, image_sampler, in.uv, 0.0).rgb;
    if params.mode == MODE_OFF {
        return vec4(color, 1.0);
    }
    // On screen, not in the image: the cells stay whole screen pixels at any render scale.
    let pixel = floor(in.uv * params.screen_size);
    let cell = vec2<u32>((pixel + params.anchor) / f32(params.cell_size));
    // In (−0.5, 0.5): added before rounding to the nearest level.
    let offset = (threshold(cell) - 0.5) * params.dither_strength;
    var out: vec3<f32>;
    switch params.mode {
        case MODE_LIGHTNESS: { out = quantize_lightness(color, offset); }
        case MODE_CHANNELS: { out = quantize_channels(color, offset); }
        default: { out = nearest_in_palette(color, offset); }
    }
    return vec4(out, 1.0);
}

/// The cell's threshold, in (0, 1).
fn threshold(cell: vec2<u32>) -> f32 {
    switch params.pattern {
        case PATTERN_BAYER4: { return bayer(cell, 2u); }
        case PATTERN_BAYER8: { return bayer(cell, 3u); }
        default: {
            // Interleaved gradient noise (Jimenez 2014).
            let p = vec2<f32>(cell % vec2(64u));
            return fract(52.9829189 * fract(dot(p, vec2(0.06711056, 0.00583715))));
        }
    }
}

/// The ordered (Bayer) threshold of a 2^bits × 2^bits matrix: each level of the recursion
/// adds two bits, the finest pixel bits the most significant.
fn bayer(cell: vec2<u32>, bits: u32) -> f32 {
    var value = 0u;
    for (var bit = 0u; bit < bits; bit++) {
        let x = (cell.x >> bit) & 1u;
        let y = (cell.y >> bit) & 1u;
        value |= (((x ^ y) << 1u) | y) << (2u * (bits - 1u - bit));
    }
    let count = f32(1u << (2u * bits));
    return (f32(value) + 0.5) / count;
}

/// `value` (0..1) at the nearest level, the levels spread by `dark_levels`.
fn quantize(value: f32, offset: f32) -> f32 {
    let steps = f32(params.levels - 1u);
    let spread = pow(max(value, 0.0), 1.0 / params.dark_levels);
    let stepped = clamp(round(spread * steps + offset) / steps, 0.0, 1.0);
    return pow(stepped, params.dark_levels);
}

/// Lightness in steps; hue kept, and saturation as a share of the lightness, so a dark pixel
/// rounded up doesn't turn garish.
fn quantize_lightness(color: vec3<f32>, offset: f32) -> vec3<f32> {
    let lab = linear_rgb_to_oklab(max(color, vec3(0.0)));
    let lightness = quantize(lab.x, offset);
    if lightness <= 0.0 {
        return vec3(0.0);
    }
    let chroma_scale = min(lightness / max(lab.x, 1e-4), 1.5);
    return max(oklab_to_linear_rgb(vec3(lightness, lab.yz * chroma_scale)), vec3(0.0));
}

/// Each channel in steps, evenly in sRGB (perceived) values.
fn quantize_channels(color: vec3<f32>, offset: f32) -> vec3<f32> {
    let encoded = linear_to_srgb(saturate(color));
    let stepped = vec3(
        quantize(encoded.r, offset),
        quantize(encoded.g, offset),
        quantize(encoded.b, offset),
    );
    return srgb_to_linear(stepped);
}

/// The nearest palette colour or, by the threshold, the next nearest, in proportion to how
/// close the pixel is to each (in OKLab, so by how different they look).
fn nearest_in_palette(color: vec3<f32>, offset: f32) -> vec3<f32> {
    let lab = linear_rgb_to_oklab(max(color, vec3(0.0)));
    var nearest = vec3(0.0);
    var next = vec3(0.0);
    var nearest_distance = 1e9;
    var next_distance = 1e9;
    for (var index = 0u; index < PALETTE_SIZE; index++) {
        let candidate = srgb_to_linear(PALETTE[index]);
        let distance = length(linear_rgb_to_oklab(candidate) - lab);
        if distance < nearest_distance {
            next = nearest;
            next_distance = nearest_distance;
            nearest = candidate;
            nearest_distance = distance;
        } else if distance < next_distance {
            next = candidate;
            next_distance = distance;
        }
    }
    // 0 on the nearest colour, 0.5 halfway to the next.
    let share = nearest_distance / max(nearest_distance + next_distance, 1e-6);
    if offset + 0.5 < share {
        return next;
    }
    return nearest;
}

fn linear_to_srgb(color: vec3<f32>) -> vec3<f32> {
    return select(1.055 * pow(color, vec3(1.0 / 2.4)) - 0.055, color * 12.92, color <= vec3(0.0031308));
}

fn srgb_to_linear(color: vec3<f32>) -> vec3<f32> {
    return select(pow((color + 0.055) / 1.055, vec3(2.4)), color / 12.92, color <= vec3(0.04045));
}
