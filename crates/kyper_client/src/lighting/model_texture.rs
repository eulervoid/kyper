//! The fine detail of the CAD models' surfaces, finer than their meshes: a solid texture in
//! each model's own space, as the models have no texture coordinates. Scene materials with
//! `SceneSurface::Model` and the base station's ship preview read it (`model_surface.wesl`).

use bevy::prelude::*;

use super::noise_texture::{mipmapped_tiling_image, tiling_value_noise};
use crate::random::decoration_random;

/// Texels along each side of the texture.
const MODEL_TEXELS: usize = 64;

/// The models' solid texture: r = wear, broad patches (0..1); g = fine noise, which the
/// shader stretches into brushed streaks and scratches (0..1); g, b and a together = how the
/// surface tilts, along each axis (0.5 = not at all).
#[derive(Resource, Clone)]
pub struct ModelTexture(pub Handle<Image>);

impl FromWorld for ModelTexture {
    fn from_world(world: &mut World) -> Self {
        let mut random = decoration_random(0x6d65_7461);
        let mut noise = |octaves: &[(usize, f32)]| {
            stretch_contrast(tiling_value_noise(&mut random, MODEL_TEXELS, octaves))
        };
        let wear = noise(&[(4, 0.5), (8, 0.3), (16, 0.2)]);
        let fine = noise(&[(16, 0.4), (32, 0.6)]);
        let (tilt_y, tilt_z) = (
            noise(&[(16, 0.4), (32, 0.6)]),
            noise(&[(16, 0.4), (32, 0.6)]),
        );
        let to_byte = |value: f32| (value * 255.0).round() as u8;
        let data = wear
            .iter()
            .zip(&fine)
            .zip(tilt_y.iter().zip(&tilt_z))
            .flat_map(|((&wear, &fine), (&y, &z))| [wear, fine, y, z].map(to_byte))
            .collect();
        let image = mipmapped_tiling_image(MODEL_TEXELS, data);
        Self(world.resource_mut::<Assets<Image>>().add(image))
    }
}

/// `values` scaled to fill 0..1.
fn stretch_contrast(mut values: Vec<f32>) -> Vec<f32> {
    let (lowest, highest) = values
        .iter()
        .fold((f32::MAX, f32::MIN), |(low, high), &value| {
            (low.min(value), high.max(value))
        });
    for value in &mut values {
        *value = (*value - lowest) / (highest - lowest);
    }
    values
}
