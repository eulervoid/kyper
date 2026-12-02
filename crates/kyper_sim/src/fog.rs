//! Fog clouds (PLAN §7.4): patches of fog in the plane, placed when a match starts and
//! always visible. For now they only change the looks: the client draws them as a volume lit
//! by the light field and adds drifting detail of its own. Their shape is analytic, a few
//! soft blobs, so the sim can read the fog at a point ([`FogCloud::density_at`]) once fog
//! conceals ships.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::arena::ArenaConfig;
use crate::asteroid::{AsteroidFieldConfig, AsteroidShape};
use crate::match_loop::MatchState;
use crate::mine::hazard_spots;
use crate::rng::SimRng;

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct FogConfig {
    /// Clouds per match, at random between these. The first lies by a tall rock, so its
    /// shadow cuts through the fog; the others in open space.
    pub min_clouds: usize,
    pub max_clouds: usize,
    /// Blobs per cloud, at random between these, at most [`FogCloud::MAX_BLOBS`].
    pub min_blobs: usize,
    pub max_blobs: usize,
    /// Radius (m) of a blob, at random between these.
    pub min_blob_radius: f32,
    pub max_blob_radius: f32,
    /// How far (m) a blob's centre lies from the cloud's at most.
    pub spread: f32,
    /// Rocks at least this tall (m) are the ones the first cloud lies by.
    pub min_rock_height: f32,
}

impl Default for FogConfig {
    fn default() -> Self {
        Self {
            min_clouds: 1,
            max_clouds: 2,
            min_blobs: 3,
            max_blobs: 5,
            min_blob_radius: 7.0,
            max_blob_radius: 13.0,
            spread: 10.0,
            min_rock_height: 4.0,
        }
    }
}

/// A cloud of fog: a few soft blobs that merge into one. Fixed in the world, it never moves
/// or changes during a match.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct FogCloud {
    blobs: Vec<FogBlob>,
}

/// One blob of a [`FogCloud`]: thickest at its centre, thinning out to nothing at its radius.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FogBlob {
    /// World position (m).
    pub center: Vec2,
    /// Where it thins out to nothing (m).
    pub radius: f32,
    /// How thick it is at its centre (0..1).
    pub density: f32,
}

impl FogBlob {
    /// How thick this blob is at `point` (0..`density`): a smooth bump, flat at the centre
    /// and at its radius, so blobs merge without creases.
    pub fn density_at(&self, point: Vec2) -> f32 {
        let reach = (point.distance_squared(self.center) / (self.radius * self.radius)).min(1.0);
        self.density * (1.0 - reach) * (1.0 - reach)
    }
}

impl FogCloud {
    /// Most blobs a cloud has: the client's fog material holds this many.
    pub const MAX_BLOBS: usize = 6;

    /// A cloud of up to [`Self::MAX_BLOBS`] blobs; any more are left out.
    pub fn new(mut blobs: Vec<FogBlob>) -> Self {
        blobs.truncate(Self::MAX_BLOBS);
        Self { blobs }
    }

    pub fn blobs(&self) -> &[FogBlob] {
        &self.blobs
    }

    /// How thick the fog is at `point` (0..1): the blobs added up, at most 1.
    pub fn density_at(&self, point: Vec2) -> f32 {
        self.blobs
            .iter()
            .map(|blob| blob.density_at(point))
            .sum::<f32>()
            .min(1.0)
    }

    /// The smallest rectangle outside which the fog is 0.
    pub fn bounds(&self) -> Rect {
        self.blobs
            .iter()
            .map(|blob| Rect::from_center_half_size(blob.center, Vec2::splat(blob.radius)))
            .reduce(|bounds, blob| bounds.union(blob))
            .unwrap_or_default()
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<FogConfig>()
        .register_type::<FogCloud>()
        .init_resource::<FogConfig>();
}

/// The match's fog clouds: the first by a tall rock outside the spawn area, the others at
/// spots clear of rocks. Authoritative; runs when a match starts, after the asteroid field.
pub(crate) fn place_fog(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<FogConfig>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    asteroids: Query<(&Position, &AsteroidShape)>,
) {
    let count = rng.random_range(config.min_clouds..=config.max_clouds.max(config.min_clouds));
    if count == 0 {
        return;
    }
    let mut centers = Vec::new();
    // The rocks are in spawn order, so the pick repeats with the seed.
    let tall_rocks: Vec<(Vec2, f32)> = asteroids
        .iter()
        .filter(|(position, shape)| {
            shape.height >= config.min_rock_height
                && position.0.length() > field.spawn_clearance + config.spread
                && position.0.length() < arena.radius - config.spread - config.max_blob_radius
        })
        .map(|(position, shape)| {
            let radius = shape
                .vertices
                .iter()
                .map(|v| v.length())
                .fold(0.0, f32::max);
            (position.0, radius)
        })
        .collect();
    if !tall_rocks.is_empty() {
        let (rock, radius) = tall_rocks[rng.random_range(0..tall_rocks.len())];
        // Beside the rock, so part of the cloud lies in its shadow and part in the open.
        centers.push(rock + Vec2::from_angle(rng.random_range(0.0..TAU)) * radius);
    }
    let open = hazard_spots(
        &mut rng,
        &arena,
        &field,
        &asteroids,
        &centers,
        count - centers.len(),
        config.min_blob_radius,
        config.spread * 4.0,
    );
    centers.extend(open);
    for center in centers {
        let blob_count =
            rng.random_range(config.min_blobs..=config.max_blobs.max(config.min_blobs));
        let blobs = (0..blob_count)
            .map(|index| {
                // The first blob sits on the centre, so the cloud has a thick core there.
                let offset = if index == 0 {
                    Vec2::ZERO
                } else {
                    Vec2::from_angle(rng.random_range(0.0..TAU))
                        * rng.random_range(0.3..1.0f32).sqrt()
                        * config.spread
                };
                FogBlob {
                    center: center + offset,
                    radius: rng.random_range(config.min_blob_radius..=config.max_blob_radius),
                    density: rng.random_range(0.55..1.0),
                }
            })
            .collect();
        commands.spawn((Name::new("FogCloud"), FogCloud::new(blobs)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cloud() -> FogCloud {
        FogCloud::new(vec![
            FogBlob {
                center: Vec2::ZERO,
                radius: 10.0,
                density: 0.8,
            },
            FogBlob {
                center: Vec2::new(8.0, 0.0),
                radius: 6.0,
                density: 0.6,
            },
        ])
    }

    #[test]
    fn density_is_thickest_in_the_core_and_zero_outside() {
        let cloud = cloud();
        assert!((cloud.density_at(Vec2::ZERO) - 0.8).abs() < 1e-5);
        assert!(cloud.density_at(Vec2::new(5.0, 0.0)) > cloud.density_at(Vec2::new(0.0, 5.0)));
        assert_eq!(cloud.density_at(Vec2::new(0.0, 10.0)), 0.0);
        assert_eq!(cloud.density_at(Vec2::new(30.0, 30.0)), 0.0);
        // Where blobs overlap, they add up, but never past 1.
        assert!(cloud.density_at(Vec2::new(6.0, 0.0)) <= 1.0);
    }

    #[test]
    fn bounds_cover_every_blob() {
        let bounds = cloud().bounds();
        assert_eq!(bounds.min, Vec2::new(-10.0, -10.0));
        assert_eq!(bounds.max, Vec2::new(14.0, 10.0));
    }
}
