use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::SimSet;

/// Circular arena with a soft boundary: bodies past `radius` are pushed back.
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ArenaConfig {
    pub radius: f32,
    /// Restoring acceleration per metre of overshoot (m/s² per m).
    pub boundary_stiffness: f32,
}

impl Default for ArenaConfig {
    fn default() -> Self {
        Self {
            radius: 225.0,
            boundary_stiffness: 2.0,
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ArenaConfig>()
        .init_resource::<ArenaConfig>()
        .add_systems(
            FixedUpdate,
            soft_boundary
                .in_set(SimSet::Gameplay)
                .after(crate::transport::carry_callers),
        );
}

pub(crate) fn soft_boundary(arena: Res<ArenaConfig>, mut bodies: Query<(&RigidBody, Forces)>) {
    for (body, mut forces) in &mut bodies {
        if !body.is_dynamic() {
            continue;
        }
        let pos = forces.position();
        let overshoot = pos.length() - arena.radius;
        if overshoot > 0.0 {
            forces
                .apply_linear_acceleration(-pos.normalize() * overshoot * arena.boundary_stiffness);
        }
    }
}

/// A cell of the coordinate grid over the arena, so places can be named: 9 × 9 cells of
/// 50 m, labelled like a chessboard, columns A–I from west (−x) to east and rows 1–9 from
/// south (−y) to north, so E5 is the centre. The grid spans the default arena's 450 m.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GridCell {
    /// 0 = A.
    column: u8,
    /// 0 = row 1.
    row: u8,
}

impl GridCell {
    /// A cell's side, in metres.
    pub const SIZE: f32 = 50.0;
    /// Cells per side.
    pub const COUNT: u8 = 9;
    /// Half the grid's side: its edges lie at ±`HALF_EXTENT` on both axes.
    pub const HALF_EXTENT: f32 = Self::SIZE * Self::COUNT as f32 * 0.5;

    /// The cell `position` lies in; past the grid's edge (the arena's corners lie inside
    /// it, but a ship can overshoot the soft boundary), the nearest edge cell.
    pub fn at(position: Vec2) -> Self {
        let index = |coordinate: f32| {
            ((coordinate + Self::HALF_EXTENT) / Self::SIZE)
                .floor()
                .clamp(0.0, (Self::COUNT - 1) as f32) as u8
        };
        Self {
            column: index(position.x),
            row: index(position.y),
        }
    }

    /// All cells, row by row from A1.
    pub fn all() -> impl Iterator<Item = Self> {
        (0..Self::COUNT).flat_map(|row| (0..Self::COUNT).map(move |column| Self { column, row }))
    }

    /// The corner with the smallest coordinates (south-west).
    pub fn min(self) -> Vec2 {
        Vec2::new(self.column as f32, self.row as f32) * Self::SIZE - Self::HALF_EXTENT
    }

    /// The corner with the largest coordinates (north-east).
    pub fn max(self) -> Vec2 {
        self.min() + Self::SIZE
    }

    pub fn center(self) -> Vec2 {
        self.min() + Self::SIZE * 0.5
    }

    /// The four cells sharing a side with it, east, north, west, south; `None` past the
    /// grid's edge.
    pub fn neighbours(self) -> [Option<Self>; 4] {
        let offset = |column: i8, row: i8| {
            let column = self.column.checked_add_signed(column)?;
            let row = self.row.checked_add_signed(row)?;
            (column < Self::COUNT && row < Self::COUNT).then_some(Self { column, row })
        };
        [offset(1, 0), offset(0, 1), offset(-1, 0), offset(0, -1)]
    }
}

/// The cell's name, such as `E5`.
impl std::fmt::Display for GridCell {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{}{}", (b'A' + self.column) as char, self.row + 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_spans_the_arena() {
        assert_eq!(GridCell::HALF_EXTENT, ArenaConfig::default().radius);
    }

    #[test]
    fn cells_are_named_like_a_chessboard() {
        assert_eq!(GridCell::at(Vec2::ZERO).to_string(), "E5");
        assert_eq!(GridCell::at(Vec2::new(-224.0, -224.0)).to_string(), "A1");
        assert_eq!(GridCell::at(Vec2::new(224.0, -224.0)).to_string(), "I1");
        assert_eq!(GridCell::at(Vec2::new(-224.0, 224.0)).to_string(), "A9");
        assert_eq!(GridCell::at(Vec2::new(224.0, 224.0)).to_string(), "I9");
        // East of the centre cell, which spans −25 to 25.
        assert_eq!(GridCell::at(Vec2::new(25.0, 0.0)).to_string(), "F5");
        assert_eq!(GridCell::at(Vec2::new(24.9, -25.1)).to_string(), "E4");
    }

    #[test]
    fn past_the_edge_is_the_edge_cell() {
        assert_eq!(GridCell::at(Vec2::new(-300.0, 0.0)).to_string(), "A5");
        assert_eq!(GridCell::at(Vec2::new(0.0, 1e6)).to_string(), "E9");
    }

    #[test]
    fn every_cell_contains_its_centre() {
        let cells: Vec<_> = GridCell::all().collect();
        assert_eq!(cells.len(), 81);
        for cell in cells {
            assert_eq!(GridCell::at(cell.center()), cell);
            assert_eq!(cell.max() - cell.min(), Vec2::splat(GridCell::SIZE));
        }
    }
}
