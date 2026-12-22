//! Extraction zones (PLAN §6.5): the only places a transport can be called from. A few
//! cells of the coordinate grid (`GridCell`) on the arena's rim, fewer than the ships, so
//! they get contested; a zone is its cell, named by it.
//!
//! The authoritative instance places them from the match seed, on an RNG of their own (so
//! the rest of the world is laid out as before), right after the megastructure, which they
//! keep clear of. They are spread round the rim: evenly spaced among its cells from a random
//! start. Everything placed after them keeps clear of them, and the Guards don't warp in
//! inside one. They are replicated, never change, and everyone sees them.

use std::f32::consts::FRAC_1_SQRT_2;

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
    /// The least share of a cell inside the arena for it to be a zone: the rim's cells
    /// that are mostly in play.
    pub least_inside: f32,
}

impl Default for ExtractionZoneConfig {
    fn default() -> Self {
        Self {
            count: 4,
            least_inside: 0.7,
        }
    }
}

/// A grid cell a ship has to be in to call a transport.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct ExtractionZone {
    pub cell: GridCell,
}

impl ExtractionZone {
    pub fn new(cell: GridCell) -> Self {
        Self { cell }
    }

    /// The zone `point` lies in.
    pub fn at(point: Vec2) -> Self {
        Self::new(GridCell::at(point))
    }

    pub fn area(&self) -> Rect {
        Rect::from_corners(self.cell.min(), self.cell.max())
    }

    pub fn centre(&self) -> Vec2 {
        self.cell.center()
    }

    pub fn contains(&self, point: Vec2) -> bool {
        self.area().contains(point)
    }

    /// The grid cell it is, and is named by.
    pub fn cell(&self) -> GridCell {
        self.cell
    }

    /// Whether a circle at `point` of `radius` keeps out of the zone.
    pub fn is_clear(&self, point: Vec2, radius: f32) -> bool {
        let area = self.area();
        point.distance(point.clamp(area.min, area.max)) > radius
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
        info!("extraction zone {} at {}", zone.cell(), zone.centre());
        commands.spawn((Name::new(format!("Extraction zone {}", zone.cell())), zone));
    }
}

/// The share of `cell` inside the arena, sampled on a 16 × 16 lattice.
fn share_inside(cell: GridCell, arena: &ArenaConfig) -> f32 {
    const SAMPLES: u32 = 16;
    let inside = (0..SAMPLES * SAMPLES)
        .filter(|index| {
            let at = Vec2::new((index % SAMPLES) as f32, (index / SAMPLES) as f32) + 0.5;
            let point = cell.min() + at / SAMPLES as f32 * GridCell::SIZE;
            point.length() <= arena.radius
        })
        .count();
    inside as f32 / (SAMPLES * SAMPLES) as f32
}

/// The rim's cells, anticlockwise from the east: mostly inside the arena
/// (`least_inside`), with a neighbour that is mostly outside it (or off the grid).
fn rim_cells(config: &ExtractionZoneConfig, arena: &ArenaConfig) -> Vec<GridCell> {
    let mostly_outside =
        |cell: Option<GridCell>| cell.is_none_or(|cell| share_inside(cell, arena) < 0.5);
    let mut rim: Vec<GridCell> = GridCell::all()
        .filter(|&cell| {
            share_inside(cell, arena) >= config.least_inside
                && cell.neighbours().into_iter().any(mostly_outside)
        })
        .collect();
    rim.sort_by(|a, b| {
        let angle = |cell: &GridCell| cell.center().to_angle().rem_euclid(std::f32::consts::TAU);
        angle(a).total_cmp(&angle(b))
    });
    rim
}

/// The zones for a match `seed`: `count` of the rim's cells, evenly spaced among them from a
/// random start. One that isn't clear of the megastructure gives way to the nearest clear
/// cell along the rim, within half the spacing; with none, it is left out.
fn lay_out_zones(
    seed: u64,
    config: &ExtractionZoneConfig,
    arena: &ArenaConfig,
    footprint: &MegastructureFootprint,
) -> Vec<ExtractionZone> {
    let rim = rim_cells(config, arena);
    if config.count == 0 || rim.is_empty() {
        return Vec::new();
    }
    let mut rng = ChaCha8Rng::seed_from_u64(seed ^ 0xe7ac_710e_2035_0001);
    let spacing = rim.len() as f32 / config.count as f32;
    let start = rng.random_range(0.0..rim.len() as f32);
    let reach = (spacing * 0.5) as i32;
    let mut zones: Vec<ExtractionZone> = Vec::new();
    for index in 0..config.count {
        let preferred = (start + spacing * index as f32) as i32;
        let found = (0..=reach)
            .flat_map(|step| [step, -step])
            .map(|step| rim[(preferred + step).rem_euclid(rim.len() as i32) as usize])
            .map(ExtractionZone::new)
            .find(|zone| {
                !zones.contains(zone)
                    && footprint.is_clear(zone.centre(), GridCell::SIZE * FRAC_1_SQRT_2)
            });
        zones.extend(found);
    }
    zones
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rim_is_the_cells_mostly_inside_at_the_edge() {
        let rim = rim_cells(&ExtractionZoneConfig::default(), &ArenaConfig::default());
        let names: Vec<String> = rim.iter().map(ToString::to_string).collect();
        for edge in ["I5", "E9", "A5", "E1"] {
            assert!(names.contains(&edge.to_string()), "{edge} in {names:?}");
        }
        for inner in ["E5", "D4", "A1", "I9"] {
            assert!(
                !names.contains(&inner.to_string()),
                "{inner} not in {names:?}"
            );
        }
    }

    #[test]
    fn zones_are_rim_cells_spread_round_it() {
        let config = ExtractionZoneConfig::default();
        let arena = ArenaConfig::default();
        let rim = rim_cells(&config, &arena);
        for seed in 0..32 {
            let zones = lay_out_zones(seed, &config, &arena, &MegastructureFootprint::default());
            assert_eq!(zones.len(), config.count);
            for (index, zone) in zones.iter().enumerate() {
                assert!(rim.contains(&zone.cell), "seed {seed}: {}", zone.cell);
                for other in &zones[index + 1..] {
                    assert!(
                        zone.centre().distance(other.centre()) >= 2.0 * GridCell::SIZE,
                        "seed {seed}: {} and {} too close",
                        zone.cell,
                        other.cell
                    );
                }
            }
        }
    }

    #[test]
    fn the_same_seed_places_the_same_zones() {
        let config = ExtractionZoneConfig::default();
        let arena = ArenaConfig::default();
        let footprint = MegastructureFootprint::default();
        let names = |seed| {
            lay_out_zones(seed, &config, &arena, &footprint)
                .iter()
                .map(|zone| zone.cell.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(7), names(7));
        assert!((1..8).any(|seed| names(seed) != names(0)));
    }

    #[test]
    fn a_zone_is_its_cell() {
        let zone = ExtractionZone::at(Vec2::new(0.0, 200.0));
        assert_eq!(zone.cell.to_string(), "E9");
        assert!(zone.contains(Vec2::new(24.0, 176.0)));
        assert!(!zone.contains(Vec2::new(26.0, 200.0)));
        assert!(zone.is_clear(Vec2::new(30.0, 200.0), 4.0));
        assert!(!zone.is_clear(Vec2::new(30.0, 200.0), 6.0));
    }
}
