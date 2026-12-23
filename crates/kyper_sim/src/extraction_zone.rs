//! Extraction zones (PLAN §6.5): the only places a transport can be called from. A few
//! cells of the coordinate grid (`GridCell`) along the arena's edge, fewer than the ships, so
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
}

impl Default for ExtractionZoneConfig {
    fn default() -> Self {
        Self { count: 4 }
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
        self.cell.area()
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
        let name = arena.cell_name(zone.cell());
        info!("extraction zone {name} at {}", zone.centre());
        commands.spawn((Name::new(format!("Extraction zone {name}")), zone));
    }
}

/// The cells along the arena's edge a zone can lie in, in the order the edge runs: those
/// with one side on it. Corner cells, with two, are left out: they are a fair way further
/// from everything, have two ways in fewer, so whoever holds one is hard to get at, and
/// with as many rim cells between them as between zones, every zone of a match would lie
/// in a corner at once.
fn rim_cells(arena: &ArenaConfig) -> Vec<GridCell> {
    let edge = arena.edge();
    let sides_of = |cell: GridCell| edge.iter().filter(|side| side.cell == cell).count();
    edge.iter()
        .map(|side| side.cell)
        .filter(|&cell| sides_of(cell) == 1)
        .collect()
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
    let rim = rim_cells(arena);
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
    fn the_rim_is_the_cells_along_the_edge_but_the_corners() {
        for (columns, rows) in [(10, 10), (6, 10)] {
            let arena = ArenaConfig {
                columns,
                rows,
                ..default()
            };
            let rim = rim_cells(&arena);
            assert_eq!(rim.len(), 2 * (columns + rows - 4) as usize);
            for pair in rim.windows(2) {
                // Next to each other, or either side of a corner.
                let apart = pair[0].center().distance(pair[1].center());
                assert!(apart < 1.5 * GridCell::SIZE, "{apart}");
            }
            let names: Vec<String> = rim.iter().map(|&cell| arena.cell_name(cell)).collect();
            for corner in [Vec2::ONE, Vec2::NEG_ONE, Vec2::new(-1.0, 1.0)] {
                let corner = arena.cell_name(arena.nearest_cell(corner * 1e4));
                assert!(!names.contains(&corner), "{corner} in {names:?}");
            }
            assert!(!names.contains(&"C5".to_string()));
        }
    }

    /// The rim's cells divide evenly among the zones, so each side gets one.
    #[test]
    fn every_side_of_the_square_has_a_zone() {
        let (config, arena) = (ExtractionZoneConfig::default(), ArenaConfig::default());
        for seed in 0..32 {
            let zones = lay_out_zones(seed, &config, &arena, &MegastructureFootprint::default());
            for outward in [Dir2::X, Dir2::Y, Dir2::NEG_X, Dir2::NEG_Y] {
                let on_side = zones
                    .iter()
                    .filter(|zone| arena.nearest_edge(zone.centre()).outward == outward)
                    .count();
                assert_eq!(on_side, 1, "seed {seed}: {outward:?}");
            }
        }
    }

    #[test]
    fn zones_are_rim_cells_spread_round_it() {
        let config = ExtractionZoneConfig::default();
        let arena = ArenaConfig::default();
        let rim = rim_cells(&arena);
        for seed in 0..32 {
            let zones = lay_out_zones(seed, &config, &arena, &MegastructureFootprint::default());
            assert_eq!(zones.len(), config.count);
            for (index, zone) in zones.iter().enumerate() {
                assert!(rim.contains(&zone.cell), "seed {seed}: {:?}", zone.cell);
                for other in &zones[index + 1..] {
                    assert!(
                        zone.centre().distance(other.centre()) >= 2.0 * GridCell::SIZE,
                        "seed {seed}: {:?} and {:?} too close",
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
        let cells = |seed| {
            lay_out_zones(seed, &config, &arena, &footprint)
                .iter()
                .map(|zone| zone.cell)
                .collect::<Vec<_>>()
        };
        assert_eq!(cells(7), cells(7));
        assert!((1..8).any(|seed| cells(seed) != cells(0)));
    }

    #[test]
    fn a_zone_is_its_cell() {
        let zone = ExtractionZone::at(Vec2::new(10.0, 220.0));
        assert_eq!(ArenaConfig::default().cell_name(zone.cell), "F10");
        assert!(zone.contains(Vec2::new(49.0, 201.0)));
        assert!(!zone.contains(Vec2::new(51.0, 220.0)));
        assert!(zone.is_clear(Vec2::new(55.0, 220.0), 4.0));
        assert!(!zone.is_clear(Vec2::new(55.0, 220.0), 6.0));
    }
}
