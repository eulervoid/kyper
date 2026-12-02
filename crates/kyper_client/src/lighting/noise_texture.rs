//! Tiling 3D noise textures baked at startup (the fog's and the rocks'): computing the noise
//! in a shader costs far more than reading it.

use bevy::{
    asset::RenderAssetUsages,
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};

/// Uniform random numbers in 0..1 (xorshift), the same sequence for the same seed.
pub(super) fn random_sequence(seed: u32) -> impl FnMut() -> f32 {
    let mut state = seed;
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    }
}

/// Smooth value noise on lattices that wrap around the texture's edges, so it tiles: the
/// weighted sum of `octaves` (lattice cells along each side, weight), each lattice drawn
/// from `random` in turn. One value per texel, x fastest.
pub(super) fn tiling_value_noise(
    random: &mut impl FnMut() -> f32,
    texels: usize,
    octaves: &[(usize, f32)],
) -> Vec<f32> {
    let lattices: Vec<(usize, f32, Vec<f32>)> = octaves
        .iter()
        .map(|&(cells, weight)| (cells, weight, (0..cells.pow(3)).map(|_| random()).collect()))
        .collect();
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let octave = |lattice: &[f32], cells: usize, texel: [usize; 3]| {
        let cell_texels = (texels / cells) as f32;
        let at = texel.map(|axis| axis as f32 / cell_texels);
        let base = at.map(|axis| axis.floor() as usize);
        let t = [0, 1, 2].map(|axis| smooth(at[axis].fract()));
        let value = |dx: usize, dy: usize, dz: usize| {
            let [x, y, z] = [
                (base[0] + dx) % cells,
                (base[1] + dy) % cells,
                (base[2] + dz) % cells,
            ];
            lattice[(z * cells + y) * cells + x]
        };
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let plane = |dz| {
            lerp(
                lerp(value(0, 0, dz), value(1, 0, dz), t[0]),
                lerp(value(0, 1, dz), value(1, 1, dz), t[0]),
                t[1],
            )
        };
        lerp(plane(0), plane(1), t[2])
    };
    let mut values = Vec::with_capacity(texels.pow(3));
    for z in 0..texels {
        for y in 0..texels {
            for x in 0..texels {
                values.push(
                    lattices
                        .iter()
                        .map(|(cells, weight, lattice)| weight * octave(lattice, *cells, [x, y, z]))
                        .sum(),
                );
            }
        }
    }
    values
}

/// A cube of `texels` per side, Rgba8, repeating and linearly filtered.
pub(super) fn tiling_image(texels: usize, data: Vec<u8>) -> Image {
    let mut image = Image::new(
        Extent3d {
            width: texels as u32,
            height: texels as u32,
            depth_or_array_layers: texels as u32,
        },
        TextureDimension::D3,
        data,
        TextureFormat::Rgba8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
}
