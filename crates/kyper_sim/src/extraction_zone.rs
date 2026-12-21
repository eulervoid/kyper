//! Extraction zones (PLAN §6.5): the only places a transport can be called from. A few
//! fixed circles just inside the arena edge, fewer than the ships, so they get contested.
//!
//! The authoritative instance places them from the match seed, on an RNG of their own (so
//! the rest of the world is laid out as before), right after the megastructure, which they
//! keep clear of. They are spread round the edge: evenly spaced from a random start, each
//! nudged a little. Everything placed after them keeps clear of them, and the Guards don't
//! warp in inside one. They are replicated, never change, and everyone sees them.

use std::f32::consts::TAU;

use bevy::prelude::*;
use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, GridCell};
use crate::match_loop::{MatchState, RunningMatch};
use crate::megastructure::MegastructureFootprint;

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ExtractionZoneConfig {
    /// Zones per match.
    pub count: usize,
    /// Radius (m) of a zone.
    pub radius: f32,
    /// Gap (m) between a zone and the arena edge.
    pub edge_gap: f32,
    /// Largest angle (rad) a zone strays from even spacing round the edge.
    pub jitter: f32,
}

impl Default for ExtractionZoneConfig {
    fn default() -> Self {
        Self {
            count: 4,
            radius: 25.0,
            edge_gap: 5.0,
            jitter: 0.25,
        }
    }
}

/// A circle a ship has to be in to call a transport.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct ExtractionZone {
    pub centre: Vec2,
    pub radius: f32,
}

impl ExtractionZone {
    pub fn contains(&self, point: Vec2) -> bool {
        point.distance(self.centre) <= self.radius
    }

    /// The grid cell it is named by.
    pub fn cell(&self) -> GridCell {
        GridCell::at(self.centre)
    }

    /// Whether a circle at `point` of `radius` keeps out of the zone.
    pub fn is_clear(&self, point: Vec2, radius: f32) -> bool {
        point.distance(self.centre) > self.radius + radius
    }
}

/// Whether a circle at `point` of `radius` keeps out of every one of `zones`.
pub fn clear_of_zones<'a>(
    zones: impl IntoIterator<Item = &'a ExtractionZone>,
    point: Vec2,
    radius: f32,
) -> bool {
    zones.into_iter().all(|zone| zone.is_clear(point, radius))
}

/// The zone `point` lies in, if any.
pub fn zone_at<'a>(
    zones: impl IntoIterator<Item = &'a ExtractionZone>,
    point: Vec2,
) -> Option<&'a ExtractionZone> {
    zones.into_iter().find(|zone| zone.contains(point))
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ExtractionZoneConfig>()
        .register_type::<ExtractionZone>()
        .init_resource::<ExtractionZoneConfig>();
}

/// Places the zones from the match seed. Authoritative; runs when a match starts, after
/// the megastructure.
pub(crate) fn place_extraction_zones(
    mut commands: Commands,
    running: Res<RunningMatch>,
    config: Res<ExtractionZoneConfig>,
    arena: Res<ArenaConfig>,
    footprint: Res<MegastructureFootprint>,
) {
    for zone in lay_out_zones(running.seed, &config, &arena, &footprint) {
        info!("extraction zone {} at {}", zone.cell(), zone.centre);
        commands.spawn((Name::new(format!("Extraction zone {}", zone.cell())), zone));
    }
}

/// The zones for a match `seed`: `count` of them, evenly spaced round the edge from a
/// random start, each turned by up to `jitter`, then turned on in small steps (either way)
/// until it is clear of the megastructure. One that finds no clear spot within half the
/// spacing is left out.
fn lay_out_zones(
    seed: u64,
    config: &ExtractionZoneConfig,
    arena: &ArenaConfig,
    footprint: &MegastructureFootprint,
) -> Vec<ExtractionZone> {
    if config.count == 0 {
        return Vec::new();
    }
    let mut rng = ChaCha8Rng::seed_from_u64(seed ^ 0xe7ac_710e_2035_0001);
    let distance = arena.radius - config.edge_gap - config.radius;
    let spacing = TAU / config.count as f32;
    let start = rng.random_range(0.0..TAU);
    // Steps of about a quarter zone along the circle the centres lie on.
    let step = config.radius * 0.25 / distance.max(1.0);
    let steps = (spacing * 0.5 / step) as i32;
    (0..config.count)
        .filter_map(|index| {
            let angle =
                start + spacing * index as f32 + rng.random_range(-config.jitter..=config.jitter);
            (0..=steps)
                .flat_map(|n| [n, -n])
                .map(|n| Vec2::from_angle(angle + step * n as f32) * distance)
                .find(|&centre| footprint.is_clear(centre, config.radius))
                .map(|centre| ExtractionZone {
                    centre,
                    radius: config.radius,
                })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones_lie_just_inside_the_edge_and_spread_round_it() {
        let config = ExtractionZoneConfig::default();
        let arena = ArenaConfig::default();
        for seed in 0..32 {
            let zones = lay_out_zones(seed, &config, &arena, &MegastructureFootprint::default());
            assert_eq!(zones.len(), config.count);
            for zone in &zones {
                let outer = zone.centre.length() + zone.radius;
                assert!(outer <= arena.radius && outer > arena.radius - 10.0);
            }
            // Evenly spaced but for the jitter: neighbours at least the spacing less twice
            // the jitter apart.
            let mut angles: Vec<f32> = zones.iter().map(|zone| zone.centre.to_angle()).collect();
            angles.sort_by(f32::total_cmp);
            let least_gap = TAU / config.count as f32 - 2.0 * config.jitter - 1e-3;
            for (index, angle) in angles.iter().enumerate() {
                let next = angles.get(index + 1).copied().unwrap_or(angles[0] + TAU);
                assert!(next - angle >= least_gap, "seed {seed}: {angles:?}");
            }
        }
    }

    #[test]
    fn the_same_seed_places_the_same_zones() {
        let config = ExtractionZoneConfig::default();
        let arena = ArenaConfig::default();
        let footprint = MegastructureFootprint::default();
        assert_eq!(
            lay_out_zones(7, &config, &arena, &footprint),
            lay_out_zones(7, &config, &arena, &footprint)
        );
        assert_ne!(
            lay_out_zones(7, &config, &arena, &footprint),
            lay_out_zones(8, &config, &arena, &footprint)
        );
    }
}
