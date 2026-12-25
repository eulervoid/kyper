//! The rock surface's detail, finer than the rock meshes (`asteroid_mesh`): solid textures in
//! the rock's source space, so it sticks to a spinning rock, runs on across the faces a chip
//! cuts, and continues from one fragment to the next. They hold no stone of their own, only
//! building blocks: grain, a cell pattern and round nodules, which `rock_surface.wesl` puts
//! together into beds, clasts, crusts and so on, by the kind of stone. The substances in a rock
//! are drawn from them too. Detail normals throw no shadows, so at the low star they add relief
//! without the dark blotches bumps in the mesh would.

use bevy::prelude::*;

use super::noise_texture::{mipmapped_tiling_image, tiling_value_noise};
use crate::random::decoration_random;

/// Texels along each side of the texture.
const ROCK_TEXELS: usize = 64;
/// Lattice cells along each side for the cracks (cells of about 1.6 m at the period the
/// shader reads it, `ROCK_PERIOD` in `rock_surface.wesl`).
const CRACK_CELLS: usize = 5;
/// Width of a crack (in cells) and how deep it cuts into the grain.
const CRACK_WIDTH: f32 = 0.04;
const CRACK_DEPTH: f32 = 0.5;

/// Round nodules in the texture, and their radius (texels): from many small ones to a few big.
const NODULES: usize = 150;
const NODULE_RADIUS: std::ops::Range<f32> = 2.5..9.0;

/// The rock surface's solid textures.
#[derive(Resource, Clone)]
pub struct RockTextures {
    /// Its grain: rgb = the gradient of its height (scaled into 0..1, in texel steps),
    /// a = its height (0..1, low in pits and cracks).
    pub grain: Handle<Image>,
    /// A cell pattern: r = distance to the nearest edge of the cell (in cells), g = how thickly
    /// substances grow there (0..1), b and a = two random values per cell.
    pub cells: Handle<Image>,
    /// rgb = the gradient of the cell pattern's distance (scaled into 0..1), pointing into the
    /// cell.
    pub cell_slopes: Handle<Image>,
    /// Round nodules that don't touch: rgb = the gradient of their height, a = their height
    /// (0 between them, 1 in the middle of each).
    pub nodules: Handle<Image>,
}

impl FromWorld for RockTextures {
    fn from_world(world: &mut World) -> Self {
        let mut images = world.resource_mut::<Assets<Image>>();
        let [grain, cells, cell_slopes, nodules] =
            bake_rock_textures().map(|image| images.add(image));
        Self {
            grain,
            cells,
            cell_slopes,
            nodules,
        }
    }
}

/// The images of [`RockTextures`], in the order of its fields.
/// The grain has several sizes, cut by cracks along the edges of the cell pattern where a broad
/// noise lets them run, so some areas are cracked and others whole.
fn bake_rock_textures() -> [Image; 4] {
    let mut random = decoration_random(0x6b79_7065);
    let grain = tiling_value_noise(
        &mut random,
        ROCK_TEXELS,
        &[(4, 0.4), (8, 0.3), (16, 0.2), (32, 0.1)],
    );
    let cracked = tiling_value_noise(&mut random, ROCK_TEXELS, &[(2, 0.6), (4, 0.4)]);
    let cells = cell_pattern(&mut random, ROCK_TEXELS, CRACK_CELLS);
    // Fine enough that no rock with substances, down to about 2 m, lies in a bare stretch as a
    // whole and looks like one without.
    let growth = tiling_value_noise(&mut random, ROCK_TEXELS, &[(4, 0.3), (8, 0.7)]);
    let nodules = nodule_heights(&mut random);
    let height: Vec<f32> = (0..ROCK_TEXELS.pow(3))
        .map(|texel| {
            let crack = 1.0 - smoothstep(0.0, CRACK_WIDTH, cells[texel].edge_distance);
            let runs = smoothstep(0.45, 0.6, cracked[texel]);
            grain[texel] - CRACK_DEPTH * crack * runs
        })
        .collect();
    let edge_distance: Vec<f32> = cells.iter().map(|cell| cell.edge_distance).collect();
    let cell_data = cells
        .iter()
        .zip(&growth)
        .flat_map(|(cell, &growth)| {
            [cell.edge_distance, growth, cell.random[0], cell.random[1]].map(to_byte)
        })
        .collect();
    [
        relief_image(&height),
        mipmapped_tiling_image(ROCK_TEXELS, cell_data),
        relief_image(&edge_distance),
        relief_image(&nodules),
    ]
}

fn to_byte(value: f32) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

/// A relief as the shader reads it: rgb = its gradient, so that the steepest is 0 or 1 and 0.5
/// is flat, a = its height, stretched to 0..1.
fn relief_image(height: &[f32]) -> Image {
    let at = |x: usize, y: usize, z: usize| {
        let wrap = |axis: usize| axis % ROCK_TEXELS;
        height[(wrap(z) * ROCK_TEXELS + wrap(y)) * ROCK_TEXELS + wrap(x)]
    };
    // One texel back, wrapped around.
    let back = ROCK_TEXELS - 1;
    let mut gradients = Vec::with_capacity(height.len());
    for z in 0..ROCK_TEXELS {
        for y in 0..ROCK_TEXELS {
            for x in 0..ROCK_TEXELS {
                gradients.push(
                    Vec3::new(
                        at(x + 1, y, z) - at(x + back, y, z),
                        at(x, y + 1, z) - at(x, y + back, z),
                        at(x, y, z + 1) - at(x, y, z + back),
                    ) * 0.5,
                );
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
    let data = gradients
        .iter()
        .zip(height)
        .flat_map(|(gradient, &h)| {
            let packed = *gradient / steepest * 0.5 + 0.5;
            [
                packed.x,
                packed.y,
                packed.z,
                (h - lowest) / (highest - lowest),
            ]
            .map(to_byte)
        })
        .collect();
    mipmapped_tiling_image(ROCK_TEXELS, data)
}

/// Domes scattered through the tiling cube, none touching another: 0 between them, 1 in the
/// middle of each.
fn nodule_heights(random: &mut impl FnMut() -> f32) -> Vec<f32> {
    let side = ROCK_TEXELS as f32;
    // To the nearest of the point's copies in the tiling.
    let across = |offset: Vec3| offset - (offset / side).round() * side;
    let mut nodules: Vec<(Vec3, f32)> = Vec::with_capacity(NODULES);
    let mut heights = vec![0.0; ROCK_TEXELS.pow(3)];
    for index in 0..NODULES {
        // The big ones first, the small ones between them.
        let share = 1.0 - index as f32 / NODULES as f32;
        let radius = NODULE_RADIUS.start.lerp(NODULE_RADIUS.end, share * share);
        // Left out if there is no room after a few tries.
        let Some(center) = (0..40)
            .map(|_| Vec3::new(random(), random(), random()) * side)
            .find(|&center| {
                nodules.iter().all(|&(other, other_radius)| {
                    across(center - other).length() > radius + other_radius + 1.0
                })
            })
        else {
            continue;
        };
        nodules.push((center, radius));
        let reach = radius.ceil() as i32;
        let middle = center.as_ivec3();
        for z in -reach..=reach {
            for y in -reach..=reach {
                for x in -reach..=reach {
                    let texel = middle + IVec3::new(x, y, z);
                    let distance = (texel.as_vec3() + 0.5).distance(center) / radius;
                    if distance < 1.0 {
                        let at = texel
                            .rem_euclid(IVec3::splat(ROCK_TEXELS as i32))
                            .to_array()
                            .map(|axis| axis as usize);
                        heights[(at[2] * ROCK_TEXELS + at[1]) * ROCK_TEXELS + at[0]] =
                            (1.0 - distance * distance).sqrt();
                    }
                }
            }
        }
    }
    heights
}

/// A texel of a [`cell_pattern`].
struct CellTexel {
    /// To the nearest edge of its cell (Worley's F2 − F1, in cells).
    edge_distance: f32,
    /// Random values (0..1), the same all over its cell.
    random: [f32; 2],
}

/// A cell pattern that tiles: one random point per lattice cell, and each texel belongs to
/// the nearest.
fn cell_pattern(random: &mut impl FnMut() -> f32, texels: usize, cells: usize) -> Vec<CellTexel> {
    let points: Vec<Vec3> = (0..cells.pow(3))
        .map(|_| Vec3::new(random(), random(), random()))
        .collect();
    let values: Vec<[f32; 2]> = (0..cells.pow(3)).map(|_| [random(), random()]).collect();
    let cell_texels = texels as f32 / cells as f32;
    let mut pattern = Vec::with_capacity(texels.pow(3));
    for z in 0..texels {
        for y in 0..texels {
            for x in 0..texels {
                let at = (Vec3::new(x as f32, y as f32, z as f32) + 0.5) / cell_texels;
                let cell = at.floor();
                let (mut nearest, mut second) = (f32::MAX, f32::MAX);
                let mut nearest_value = [0.0; 2];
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
