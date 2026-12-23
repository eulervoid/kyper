//! The rock surface's detail, finer than the rock meshes (`asteroid_mesh`): a solid texture
//! in the rock's source space, so it sticks to a spinning rock, runs on across the faces a
//! chip cuts, and continues from one fragment to the next. Scene materials with
//! `SceneSurface::Rock` read it for detail normals, darker pits and cracks, the patches,
//! layers and roughness of the kind of stone (`rock_surface.wesl`) and the crystals in the rock. Detail normals throw no
//! shadows, so at the low star they add grain without the dark blotches bumps in the mesh
//! would.

use bevy::prelude::*;

use super::noise_texture::{mipmapped_tiling_image, random_sequence, tiling_value_noise};

/// Texels along each side of the texture.
const ROCK_TEXELS: usize = 64;
/// Lattice cells along each side for the cracks (cells of about 1.6 m at the period the
/// shader reads it, `ROCK_PERIOD` in `scene_material.wesl`).
const CRACK_CELLS: usize = 5;
/// Width of a crack (in cells) and how deep it cuts into the grain.
const CRACK_WIDTH: f32 = 0.04;
const CRACK_DEPTH: f32 = 0.5;

/// The rock surface's solid textures.
#[derive(Resource, Clone)]
pub struct RockTextures {
    /// Its detail: rgb = the gradient of its height (scaled into 0..1, in texel steps),
    /// a = its height (0..1, low in pits and cracks).
    pub detail: Handle<Image>,
    /// Where crystals show in a rock that has them: r = distance to the nearest edge of the
    /// cells the cracks run along (in cells), g = how thickly they grow (0..1), b = a random
    /// value per cell.
    pub crystals: Handle<Image>,
}

impl FromWorld for RockTextures {
    fn from_world(world: &mut World) -> Self {
        let (detail, crystals) = bake_rock_textures();
        let mut images = world.resource_mut::<Assets<Image>>();
        Self {
            detail: images.add(detail),
            crystals: images.add(crystals),
        }
    }
}

/// Grain at several sizes, cut by cracks along the edges of a cell pattern where a broad
/// noise lets them run, so some areas are cracked and others whole.
/// The crystals follow the same cells.
fn bake_rock_textures() -> (Image, Image) {
    let mut random = random_sequence(0x6b79_7065);
    let grain = tiling_value_noise(
        &mut random,
        ROCK_TEXELS,
        &[(4, 0.4), (8, 0.3), (16, 0.2), (32, 0.1)],
    );
    let cracked = tiling_value_noise(&mut random, ROCK_TEXELS, &[(2, 0.6), (4, 0.4)]);
    let cells = cell_pattern(&mut random, ROCK_TEXELS, CRACK_CELLS);
    // Fine enough that no rock with crystals, down to about 2 m, lies in a bare stretch as a
    // whole and looks like one without.
    let growth = tiling_value_noise(&mut random, ROCK_TEXELS, &[(4, 0.3), (8, 0.7)]);
    let height: Vec<f32> = (0..ROCK_TEXELS.pow(3))
        .map(|texel| {
            let crack = 1.0 - smoothstep(0.0, CRACK_WIDTH, cells[texel].edge_distance);
            let runs = smoothstep(0.45, 0.6, cracked[texel]);
            grain[texel] - CRACK_DEPTH * crack * runs
        })
        .collect();

    let index = |[x, y, z]: [usize; 3]| {
        let wrap = |axis: usize| axis % ROCK_TEXELS;
        (wrap(z) * ROCK_TEXELS + wrap(y)) * ROCK_TEXELS + wrap(x)
    };
    let mut gradients = Vec::with_capacity(height.len());
    for z in 0..ROCK_TEXELS {
        for y in 0..ROCK_TEXELS {
            for x in 0..ROCK_TEXELS {
                let before = |axis: usize| {
                    let mut at = [x, y, z];
                    at[axis] += ROCK_TEXELS - 1;
                    height[index(at)]
                };
                let after = |axis: usize| {
                    let mut at = [x, y, z];
                    at[axis] += 1;
                    height[index(at)]
                };
                gradients.push(Vec3::from_array(
                    [0, 1, 2].map(|axis| (after(axis) - before(axis)) * 0.5),
                ));
            }
        }
    }
    let steepest = gradients
        .iter()
        .map(|gradient| gradient.abs().max_element())
        .fold(1e-6, f32::max);
    let (lowest, highest) = height.iter().fold((f32::MAX, f32::MIN), |(low, high), &h| {
        (low.min(h), high.max(h))
    });
    let to_byte = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    let data = gradients
        .iter()
        .zip(&height)
        .flat_map(|(gradient, &h)| {
            let packed = *gradient / steepest * 0.5 + 0.5;
            [
                to_byte(packed.x),
                to_byte(packed.y),
                to_byte(packed.z),
                to_byte((h - lowest) / (highest - lowest)),
            ]
        })
        .collect();
    let crystals = cells
        .iter()
        .zip(&growth)
        .flat_map(|(cell, &growth)| {
            [
                to_byte(cell.edge_distance),
                to_byte(growth),
                to_byte(cell.random),
                u8::MAX,
            ]
        })
        .collect();
    (
        mipmapped_tiling_image(ROCK_TEXELS, data),
        mipmapped_tiling_image(ROCK_TEXELS, crystals),
    )
}

/// A texel of a [`cell_pattern`].
struct CellTexel {
    /// To the nearest edge of its cell (Worley's F2 − F1, in cells).
    edge_distance: f32,
    /// A random value (0..1), the same all over its cell.
    random: f32,
}

/// A cell pattern that tiles: one random point per lattice cell, and each texel belongs to
/// the nearest.
fn cell_pattern(random: &mut impl FnMut() -> f32, texels: usize, cells: usize) -> Vec<CellTexel> {
    let points: Vec<Vec3> = (0..cells.pow(3))
        .map(|_| Vec3::new(random(), random(), random()))
        .collect();
    let values: Vec<f32> = (0..cells.pow(3)).map(|_| random()).collect();
    let cell_texels = texels as f32 / cells as f32;
    let mut pattern = Vec::with_capacity(texels.pow(3));
    for z in 0..texels {
        for y in 0..texels {
            for x in 0..texels {
                let at = (Vec3::new(x as f32, y as f32, z as f32) + 0.5) / cell_texels;
                let cell = at.floor();
                let (mut nearest, mut second) = (f32::MAX, f32::MAX);
                let mut nearest_value = 0.0;
                for dz in -1..=1 {
                    for dy in -1..=1 {
                        for dx in -1..=1 {
                            let neighbour = cell + Vec3::new(dx as f32, dy as f32, dz as f32);
                            let wrapped = neighbour.rem_euclid(Vec3::splat(cells as f32));
                            let index = ((wrapped.z as usize * cells) + wrapped.y as usize) * cells
                                + wrapped.x as usize;
                            let distance = (neighbour + points[index]).distance(at);
                            if distance < nearest {
                                second = nearest;
                                nearest = distance;
                                nearest_value = values[index];
                            } else if distance < second {
                                second = distance;
                            }
                        }
                    }
                }
                pattern.push(CellTexel {
                    edge_distance: second - nearest,
                    random: nearest_value,
                });
            }
        }
    }
    pattern
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
