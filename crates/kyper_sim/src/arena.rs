//! The arena: whole cells of the coordinate grid, with a soft boundary, and everything that
//! goes by its shape. [`ArenaConfig`] knows which cells belong to it and answers all
//! questions about it from them, so nothing else assumes a square, a rectangle or a convex
//! shape.

use std::ops::Range;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::SimSet;
use crate::rng::SimRng;

/// The arena's cells and its soft boundary: bodies past the edge are pushed back.
#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ArenaConfig {
    /// Cells from west to east (at most 26: they are named A–Z) and from south to north,
    /// round the origin (an odd number reaches one cell further east or north).
    pub columns: u8,
    pub rows: u8,
    /// Restoring acceleration per metre of overshoot (m/s² per m).
    pub boundary_stiffness: f32,
}

impl Default for ArenaConfig {
    fn default() -> Self {
        Self {
            columns: 10,
            rows: 10,
            boundary_stiffness: 2.0,
        }
    }
}

/// Which of the arena's cells a question is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArenaPart {
    /// All of them: up to where the soft boundary starts.
    Whole,
    /// Those the asteroid field fills when a match starts: all but the open ring, the cells
    /// with a side or a corner on the edge.
    Field,
}

/// A side of an arena cell with no arena cell beyond it. All of them are the arena's edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeSide {
    pub cell: GridCell,
    /// Its ends, with the arena to the left on the way from one to the other.
    pub from: Vec2,
    pub to: Vec2,
    pub outward: Dir2,
}

/// A point on the arena's edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgePoint {
    pub point: Vec2,
    /// Straight out of the arena, across the side the point lies on.
    pub outward: Dir2,
}

impl EdgeSide {
    /// The side of `cell` towards its neighbour `step` cells away.
    fn of(cell: GridCell, step: (i8, i8)) -> Self {
        let outward = Vec2::new(step.0 as f32, step.1 as f32);
        let middle = cell.center() + outward * GridCell::SIZE * 0.5;
        let half = outward.perp() * GridCell::SIZE * 0.5;
        Self {
            cell,
            from: middle - half,
            to: middle + half,
            outward: Dir2::new(outward).expect("a step to a neighbour is a unit vector"),
        }
    }

    fn nearest_point(&self, point: Vec2) -> Vec2 {
        let along = (self.to - self.from) / GridCell::SIZE;
        let distance = (point - self.from).dot(along).clamp(0.0, GridCell::SIZE);
        self.from + along * distance
    }
}

/// Which cells there are.
impl ArenaConfig {
    /// Whether `cell` belongs to the arena: the only place that knows its shape, together
    /// with [`cell_range`](Self::cell_range).
    fn has_cell(&self, cell: GridCell) -> bool {
        let (columns, rows) = self.cell_range();
        columns.contains(&cell.column) && rows.contains(&cell.row)
    }

    /// The columns and rows the arena's cells lie in.
    fn cell_range(&self) -> (Range<i8>, Range<i8>) {
        let around_origin = |count: u8| {
            let first = -(count as i8 / 2);
            first..first + count as i8
        };
        (around_origin(self.columns), around_origin(self.rows))
    }

    fn part_has_cell(&self, part: ArenaPart, cell: GridCell) -> bool {
        self.has_cell(cell)
            && match part {
                ArenaPart::Whole => true,
                ArenaPart::Field => ALL_NEIGHBOURS
                    .into_iter()
                    .all(|step| self.has_cell(cell.offset(step))),
            }
    }

    /// The cells of `part`, row by row from the south-west.
    pub fn cells(&self, part: ArenaPart) -> impl Iterator<Item = GridCell> + '_ {
        let (columns, rows) = self.cell_range();
        rows.flat_map(move |row| columns.clone().map(move |column| GridCell { column, row }))
            .filter(move |&cell| self.part_has_cell(part, cell))
    }

    /// The name of an arena cell, like a chessboard's: columns A, B, … from the west, rows
    /// 1, 2, … from the south, so A1 is the south-west corner of the grid.
    pub fn cell_name(&self, cell: GridCell) -> String {
        let (columns, rows) = self.cell_range();
        let column = (b'A' as i8 + cell.column - columns.start) as u8 as char;
        format!("{column}{}", cell.row - rows.start + 1)
    }

    /// The arena cell `point` lies in; past the edge (a ship can overshoot the soft
    /// boundary), the nearest one.
    pub fn nearest_cell(&self, point: Vec2) -> GridCell {
        self.nearest_in_part(ArenaPart::Whole, point, 0.0).0
    }

    /// The smallest rectangle round the arena.
    pub fn bounds(&self) -> Rect {
        self.cells(ArenaPart::Whole)
            .map(GridCell::area)
            .reduce(|bounds, area| bounds.union(area))
            .unwrap_or_default()
    }
}

/// Its edge.
impl ArenaConfig {
    fn sides(&self, part: ArenaPart) -> impl Iterator<Item = EdgeSide> + '_ {
        self.cells(part).flat_map(move |cell| {
            SIDE_NEIGHBOURS
                .into_iter()
                .filter(move |&step| !self.part_has_cell(part, cell.offset(step)))
                .map(move |step| EdgeSide::of(cell, step))
        })
    }

    /// The arena's edge, side by side in the order one follows it, anticlockwise. (Round a
    /// hole it would follow after the outer edge.)
    pub fn edge(&self) -> Vec<EdgeSide> {
        let mut left: Vec<EdgeSide> = self.sides(ArenaPart::Whole).collect();
        let mut edge: Vec<EdgeSide> = Vec::with_capacity(left.len());
        while !left.is_empty() {
            // Cell corners are whole multiples of the cell size, so they compare exactly.
            let next = edge
                .last()
                .and_then(|last| left.iter().position(|side| side.from == last.to))
                .unwrap_or(0);
            edge.push(left.remove(next));
        }
        edge
    }

    /// How far (m) `point` lies inside the edge of `part`; negative outside it.
    pub fn distance_to_edge(&self, part: ArenaPart, point: Vec2) -> f32 {
        let distance = self
            .sides(part)
            .map(|side| side.nearest_point(point).distance(point))
            .fold(f32::INFINITY, f32::min);
        if self.is_inside(part, point, 0.0) {
            distance
        } else {
            -distance
        }
    }

    /// The point on the arena's edge nearest to `point`, from inside or outside.
    pub fn nearest_edge(&self, point: Vec2) -> EdgePoint {
        self.sides(ArenaPart::Whole)
            .map(|side| EdgePoint {
                point: side.nearest_point(point),
                outward: side.outward,
            })
            .min_by(|a, b| {
                let distance = |edge: &EdgePoint| edge.point.distance(point);
                // Past a corner both sides are as near: the one `point` is further out of.
                let out = |edge: &EdgePoint| (point - edge.point).dot(*edge.outward);
                distance(a)
                    .total_cmp(&distance(b))
                    .then(out(b).total_cmp(&out(a)))
            })
            .expect("the arena has cells")
    }

    /// How far (m) from `point` along `direction` the arena ends; 0 for a way that leads
    /// away from it.
    pub fn distance_to_exit(&self, point: Vec2, direction: Dir2) -> f32 {
        // Slack (m) for a way out right through a corner.
        const SLACK: f32 = 1e-2;
        self.sides(ArenaPart::Whole)
            .filter_map(|side| {
                let outwards = direction.dot(*side.outward);
                if outwards <= 1e-6 {
                    return None;
                }
                let distance = (side.from - point).dot(*side.outward) / outwards;
                let exit = point + *direction * distance;
                (distance >= 0.0 && side.nearest_point(exit).distance(exit) <= SLACK)
                    .then_some(distance)
            })
            .reduce(f32::min)
            .unwrap_or(0.0)
    }

    /// A random point on the edge, any as likely as any other.
    pub fn random_on_edge(&self, rng: &mut SimRng) -> EdgePoint {
        let sides: Vec<EdgeSide> = self.sides(ArenaPart::Whole).collect();
        let side = sides[rng.random_range(0..sides.len())];
        EdgePoint {
            point: side.from.lerp(side.to, rng.random_range(0.0..1.0)),
            outward: side.outward,
        }
    }
}

/// What lies inside it. A `margin` (m) is how far off the edge's sides a point has to keep,
/// at most a cell's size; where the arena is too narrow for it, the middle will do.
impl ArenaConfig {
    /// The part of `cell` that keeps `margin` from the edge of `part`.
    fn inset(&self, part: ArenaPart, cell: GridCell, margin: f32) -> Rect {
        let margin_towards = |step| {
            if self.part_has_cell(part, cell.offset(step)) {
                0.0
            } else {
                margin
            }
        };
        let [east, north, west, south] = SIDE_NEIGHBOURS.map(margin_towards);
        let area = cell.area();
        let min = area.min + Vec2::new(west, south);
        let max = area.max - Vec2::new(east, north);
        let middle = (min + max) * 0.5;
        Rect {
            min: min.min(middle),
            max: max.max(middle),
        }
    }

    pub fn is_inside(&self, part: ArenaPart, point: Vec2, margin: f32) -> bool {
        let cell = GridCell::at(point);
        self.part_has_cell(part, cell) && self.inset(part, cell, margin).contains(point)
    }

    /// The point of `part` nearest to `point`: itself if it lies inside.
    pub fn nearest_inside(&self, part: ArenaPart, point: Vec2, margin: f32) -> Vec2 {
        self.nearest_in_part(part, point, margin).1
    }

    /// The nearest point of `part`, and its cell. An arena too small to have a field is
    /// all field.
    fn nearest_in_part(&self, part: ArenaPart, point: Vec2, margin: f32) -> (GridCell, Vec2) {
        let here = GridCell::at(point);
        if self.is_inside(part, point, margin) {
            return (here, point);
        }
        self.cells(part)
            .map(|cell| {
                let area = self.inset(part, cell, margin);
                (cell, point.clamp(area.min, area.max))
            })
            .min_by(|(_, a), (_, b)| a.distance(point).total_cmp(&b.distance(point)))
            .unwrap_or_else(|| self.nearest_in_part(ArenaPart::Whole, point, margin))
    }

    /// A random point of `part`, any as likely as any other.
    pub fn random_point(&self, part: ArenaPart, margin: f32, rng: &mut SimRng) -> Vec2 {
        const TRIES: usize = 64;
        let cells: Vec<GridCell> = self.cells(part).collect();
        if cells.is_empty() {
            return self.random_point(ArenaPart::Whole, margin, rng);
        }
        let mut point = Vec2::ZERO;
        for _ in 0..TRIES {
            let cell = cells[rng.random_range(0..cells.len())];
            let share = Vec2::new(rng.random_range(0.0..1.0), rng.random_range(0.0..1.0));
            point = cell.min() + share * GridCell::SIZE;
            if self.inset(part, cell, margin).contains(point) {
                return point;
            }
        }
        self.nearest_inside(part, point, margin)
    }

    /// Where the line through `origin` along `direction` runs inside the arena, in metres
    /// along it from `origin`: sorted, apart from each other.
    pub fn stretches_inside(&self, origin: Vec2, direction: Dir2, margin: f32) -> Vec<Range<f32>> {
        // Slack (m) for joining the stretches through neighbouring cells.
        const SLACK: f32 = 1e-2;
        let mut stretches: Vec<Range<f32>> = self
            .cells(ArenaPart::Whole)
            .filter_map(|cell| {
                let area = self.inset(ArenaPart::Whole, cell, margin);
                let mut stretch = f32::NEG_INFINITY..f32::INFINITY;
                for axis in 0..2 {
                    let (min, max) = (area.min[axis] - origin[axis], area.max[axis] - origin[axis]);
                    if direction[axis].abs() > 1e-6 {
                        let (a, b) = (min / direction[axis], max / direction[axis]);
                        stretch = stretch.start.max(a.min(b))..stretch.end.min(a.max(b));
                    } else if min > 0.0 || max < 0.0 {
                        return None;
                    }
                }
                (stretch.start <= stretch.end).then_some(stretch)
            })
            .collect();
        stretches.sort_by(|a, b| a.start.total_cmp(&b.start));
        let mut joined: Vec<Range<f32>> = Vec::new();
        for stretch in stretches {
            match joined.last_mut() {
                Some(last) if stretch.start <= last.end + SLACK => {
                    last.end = last.end.max(stretch.end);
                }
                Some(_) | None => joined.push(stretch),
            }
        }
        joined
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

/// Pushes what is past the edge towards the nearest point inside, harder the further out:
/// straight in at a side, diagonally at a corner.
pub(crate) fn soft_boundary(arena: Res<ArenaConfig>, mut bodies: Query<(&RigidBody, Forces)>) {
    for (body, mut forces) in &mut bodies {
        if !body.is_dynamic() {
            continue;
        }
        let position = forces.position();
        let overshoot = position - arena.nearest_inside(ArenaPart::Whole, position, 0.0);
        if overshoot != Vec2::ZERO {
            forces.apply_linear_acceleration(-overshoot * arena.boundary_stiffness);
        }
    }
}

/// A cell of the coordinate grid, so places can be named: 50 m square, on a lattice with a
/// corner at the origin. Which cells there are, and so what they are called, is up to
/// the arena ([`ArenaConfig::cells`], [`ArenaConfig::cell_name`]).
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct GridCell {
    /// Eastwards (+x) and northwards (+y) from the cell whose south-west corner is the origin.
    column: i8,
    row: i8,
}

/// The steps to the four cells sharing a side with a cell: east, north, west, south.
const SIDE_NEIGHBOURS: [(i8, i8); 4] = [(1, 0), (0, 1), (-1, 0), (0, -1)];
/// To those and the four sharing only a corner.
const ALL_NEIGHBOURS: [(i8, i8); 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];

impl GridCell {
    /// A cell's side, in metres.
    pub const SIZE: f32 = 50.0;

    /// The cell `position` lies in, in the arena or not.
    pub fn at(position: Vec2) -> Self {
        // The cast saturates, far outside any arena.
        let index = |coordinate: f32| (coordinate / Self::SIZE).floor() as i8;
        Self {
            column: index(position.x),
            row: index(position.y),
        }
    }

    /// The corner with the smallest coordinates (south-west).
    pub fn min(self) -> Vec2 {
        Vec2::new(self.column as f32, self.row as f32) * Self::SIZE
    }

    /// The corner with the largest coordinates (north-east).
    pub fn max(self) -> Vec2 {
        self.min() + Self::SIZE
    }

    pub fn area(self) -> Rect {
        Rect {
            min: self.min(),
            max: self.max(),
        }
    }

    pub fn center(self) -> Vec2 {
        self.min() + Self::SIZE * 0.5
    }

    fn offset(self, (columns, rows): (i8, i8)) -> Self {
        Self {
            column: self.column.saturating_add(columns),
            row: self.row.saturating_add(rows),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ArenaPart::{Field, Whole};

    /// 300 m from west to east, 500 m from south to north.
    fn tall() -> ArenaConfig {
        ArenaConfig {
            columns: 6,
            rows: 10,
            ..default()
        }
    }

    fn name_at(arena: &ArenaConfig, x: f32, y: f32) -> String {
        arena.cell_name(arena.nearest_cell(Vec2::new(x, y)))
    }

    #[test]
    fn cells_are_named_like_a_chessboard() {
        let square = ArenaConfig::default();
        assert_eq!(name_at(&square, -249.0, -249.0), "A1");
        assert_eq!(name_at(&square, 249.0, -249.0), "J1");
        assert_eq!(name_at(&square, -249.0, 249.0), "A10");
        assert_eq!(name_at(&square, 249.0, 249.0), "J10");
        // Four cells meet in the middle.
        assert_eq!(name_at(&square, -1.0, -1.0), "E5");
        assert_eq!(name_at(&square, 1.0, 1.0), "F6");
        assert_eq!(name_at(&tall(), -149.0, -249.0), "A1");
        assert_eq!(name_at(&tall(), 149.0, 249.0), "F10");
        // Past the edge, the nearest one.
        assert_eq!(name_at(&square, -300.0, 10.0), "A6");
        assert_eq!(name_at(&square, 10.0, 1e3), "F10");
        assert_eq!(name_at(&tall(), 400.0, -400.0), "F1");
    }

    #[test]
    fn the_grid_spans_the_arena_and_the_field_all_but_its_outer_ring() {
        for (arena, cells, field, half_size) in [
            (ArenaConfig::default(), 100, 64, Vec2::new(250.0, 250.0)),
            (tall(), 60, 32, Vec2::new(150.0, 250.0)),
        ] {
            assert_eq!(arena.cells(Whole).count(), cells);
            assert_eq!(arena.cells(Field).count(), field);
            assert_eq!(
                arena.bounds(),
                Rect::from_center_half_size(Vec2::ZERO, half_size)
            );
            for cell in arena.cells(Whole) {
                assert_eq!(GridCell::at(cell.center()), cell);
                let in_ring = cell.center().abs().cmpgt(half_size - 50.0).any();
                assert_eq!(arena.is_inside(Field, cell.center(), 0.0), !in_ring);
            }
        }
    }

    #[test]
    fn the_edge_follows_the_outer_sides_all_round() {
        for (arena, sides) in [(ArenaConfig::default(), 40), (tall(), 32)] {
            let edge = arena.edge();
            assert_eq!(edge.len(), sides);
            for (index, side) in edge.iter().enumerate() {
                assert_eq!(side.to, edge[(index + 1) % sides].from);
                let middle = side.from.midpoint(side.to);
                assert!(arena.is_inside(Whole, middle - *side.outward, 0.0));
                assert!(!arena.is_inside(Whole, middle + *side.outward, 0.0));
            }
        }
    }

    #[test]
    fn inside_with_a_margin_and_the_nearest_point_inside() {
        let arena = tall();
        let at = Vec2::new(145.0, 0.0);
        assert!(arena.is_inside(Whole, at, 4.0));
        assert!(!arena.is_inside(Whole, at, 6.0));
        assert!(!arena.is_inside(Field, at, 0.0));
        let nearest = |x, y, margin| arena.nearest_inside(Whole, Vec2::new(x, y), margin);
        assert_eq!(nearest(12.0, 34.0, 5.0), Vec2::new(12.0, 34.0));
        assert_eq!(nearest(170.0, 34.0, 0.0), Vec2::new(150.0, 34.0));
        assert_eq!(nearest(170.0, 270.0, 0.0), Vec2::new(150.0, 250.0));
        assert_eq!(nearest(170.0, -248.0, 5.0), Vec2::new(145.0, -245.0));
        assert_eq!(
            arena.nearest_inside(Field, Vec2::new(-149.0, 0.0), 2.0),
            Vec2::new(-98.0, 0.0)
        );
    }

    #[test]
    fn the_nearest_edge_and_how_far_it_is() {
        let arena = tall();
        let edge = |x, y| {
            let EdgePoint { point, outward } = arena.nearest_edge(Vec2::new(x, y));
            (point, *outward)
        };
        assert_eq!(edge(100.0, 10.0), (Vec2::new(150.0, 10.0), Vec2::X));
        assert_eq!(edge(10.0, -200.0), (Vec2::new(10.0, -250.0), Vec2::NEG_Y));
        assert_eq!(edge(-170.0, 10.0), (Vec2::new(-150.0, 10.0), Vec2::NEG_X));
        // Past a corner, out of the side it is further out of.
        assert_eq!(edge(155.0, 280.0), (Vec2::new(150.0, 250.0), Vec2::Y));
        assert_eq!(edge(180.0, 255.0), (Vec2::new(150.0, 250.0), Vec2::X));
        let distance = |part, x, y| arena.distance_to_edge(part, Vec2::new(x, y));
        assert_eq!(distance(Whole, 100.0, 10.0), 50.0);
        assert_eq!(distance(Whole, 153.0, 254.0), -5.0);
        assert_eq!(distance(Field, 90.0, 10.0), 10.0);
        assert_eq!(distance(Field, 110.0, 10.0), -10.0);
    }

    #[test]
    fn a_ray_leaves_through_the_side_it_meets() {
        let arena = tall();
        let exit =
            |x, y, dx, dy| arena.distance_to_exit(Vec2::new(x, y), Dir2::from_xy(dx, dy).unwrap());
        assert!((exit(100.0, 0.0, 1.0, 0.0) - 50.0).abs() < 1e-3);
        assert!((exit(100.0, 0.0, -1.0, 0.0) - 250.0).abs() < 1e-3);
        assert!((exit(100.0, 0.0, 3.0, 4.0) - 250.0 / 3.0).abs() < 1e-3);
        // Right through a corner.
        assert!((exit(50.0, 150.0, 1.0, 1.0) - 100.0 * 2f32.sqrt()).abs() < 1e-2);
        assert_eq!(exit(160.0, 0.0, 1.0, 0.0), 0.0);
    }

    #[test]
    fn a_line_runs_inside_from_edge_to_edge() {
        let arena = tall();
        let stretches = |x, y, dx, dy, margin| {
            arena.stretches_inside(Vec2::new(x, y), Dir2::from_xy(dx, dy).unwrap(), margin)
        };
        assert_eq!(stretches(0.0, 10.0, 1.0, 0.0, 4.0), vec![-146.0..146.0]);
        // On the line between two rows of cells.
        assert_eq!(stretches(0.0, 50.0, 1.0, 0.0, 0.0), vec![-150.0..150.0]);
        assert_eq!(stretches(0.0, 260.0, 1.0, 0.0, 0.0), vec![]);
        let diagonal = stretches(-150.0, 0.0, 1.0, 1.0, 0.0);
        assert_eq!(diagonal.len(), 1);
        assert!(diagonal[0].start.abs() < 1e-2);
        assert!((diagonal[0].end - 250.0 * 2f32.sqrt()).abs() < 1e-2);
    }

    #[test]
    fn random_points_are_spread_evenly_and_keep_their_margin() {
        let mut rng = SimRng::from_seed(3);
        let arena = tall();
        let mut per_cell = std::collections::HashMap::<GridCell, u32>::new();
        for _ in 0..32_000 {
            let point = arena.random_point(Field, 0.0, &mut rng);
            *per_cell.entry(GridCell::at(point)).or_default() += 1;
        }
        assert_eq!(per_cell.len(), 32, "every cell of the field, corners too");
        assert!(per_cell.values().all(|count| (800..1200).contains(count)));

        let mut on_side = std::collections::HashMap::<[i32; 2], u32>::new();
        for _ in 0..3_200 {
            let point = arena.random_point(Whole, 12.0, &mut rng);
            assert!(arena.distance_to_edge(Whole, point) >= 12.0);
            let EdgePoint { point, outward } = arena.random_on_edge(&mut rng);
            assert!(arena.distance_to_edge(Whole, point).abs() < 1e-3);
            *on_side.entry(outward.as_ivec2().to_array()).or_default() += 1;
        }
        // The long sides get as many more as they are longer.
        assert!((900..1100).contains(&on_side[&[1, 0]]));
        assert!((500..700).contains(&on_side[&[0, 1]]));
    }

    #[test]
    fn an_arena_without_room_for_a_field_is_all_field() {
        let arena = ArenaConfig {
            columns: 2,
            rows: 2,
            ..default()
        };
        assert_eq!(arena.cells(Field).count(), 0);
        let point = arena.random_point(Field, 5.0, &mut SimRng::from_seed(1));
        assert!(arena.is_inside(Whole, point, 5.0));
        assert_eq!(
            arena.nearest_inside(Field, Vec2::new(80.0, 0.0), 5.0),
            Vec2::new(45.0, 0.0)
        );
    }
}
