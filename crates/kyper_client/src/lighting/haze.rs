//! How the haze of open space takes the star's light (PLAN §7.4, *Open space*). It is drawn on
//! one sheet (`render::spawn_dust`), but shaded as a slab round the plane: each point of the
//! sheet shows the average of the starlight at the heights its view ray crosses, so a rock's
//! shadow in it thins out towards its tip and its flanks, like a shadow in a volume. The
//! media grid's pass works it out (`haze_starlight` in `media_grid.wesl`).

use bevy::prelude::*;
use bevy_inspector_egui::prelude::*;

pub(super) fn plugin(app: &mut App) {
    app.register_type::<HazeLooks>()
        .init_resource::<HazeLooks>();
}

/// Heights the starlight is averaged over, evenly spaced through the slab. Must match
/// `media_grid.wesl`.
pub(super) const HAZE_HEIGHTS: usize = 20;

/// How the star's shadows look in the haze (F2).
#[derive(Resource, Reflect, InspectorOptions, Debug, Clone, Copy, PartialEq)]
#[reflect(Resource, InspectorOptions)]
pub struct HazeLooks {
    /// How thick the slab is (m), half of it above the plane and half below. At the star's 7°,
    /// 1 m of height shifts a shadow by about 8 m.
    #[inspector(min = 0.0, max = 12.0, speed = 0.05_f32)]
    pub thickness: f32,
    /// How much more the heights near the plane count than those at the slab's faces: 0 counts
    /// all the same, 1 falls off evenly towards the faces, more gathers them at the plane.
    /// Always the same above and below, so a shadow's fade stays centred on the sim's edge.
    #[inspector(min = 0.0, max = 8.0, speed = 0.05_f32)]
    pub focus: f32,
}

impl Default for HazeLooks {
    fn default() -> Self {
        Self {
            thickness: 3.0,
            focus: 2.0,
        }
    }
}

impl HazeLooks {
    /// How much each height counts, from the lowest up, four to a vector: 1 all together.
    pub(super) fn weights(&self) -> [Vec4; HAZE_HEIGHTS / 4] {
        let weights: [f32; HAZE_HEIGHTS] = std::array::from_fn(|index| {
            let height = (2 * index + 1) as f32 / HAZE_HEIGHTS as f32 - 1.0;
            (1.0 - height.abs()).powf(self.focus)
        });
        let total: f32 = weights.iter().sum();
        std::array::from_fn(|index| Vec4::from_slice(&weights[4 * index..]) / total)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn heights_count_the_same_above_and_below_the_plane() {
        for focus in [0.0, 1.0, HazeLooks::default().focus, 8.0] {
            let looks = HazeLooks { focus, ..default() };
            let weights = looks.weights().map(|four| four.to_array()).concat();
            let (below, above) = weights.split_at(HAZE_HEIGHTS / 2);
            for (below, above) in below.iter().rev().zip(above) {
                assert!((below - above).abs() < 1e-6, "{focus}: {weights:?}");
            }
            assert!((weights.iter().sum::<f32>() - 1.0).abs() < 1e-5);
        }
    }
}
