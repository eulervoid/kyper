//! Relief on a flat face of a slab: recesses cut into it and solids standing on it or down in
//! a recess. The megastructure's detail is built from these (`fittings.rs`).

use bevy::prelude::*;
use kyper_sim::prelude::*;

use super::{Coat, FlatMesh};

/// How far (m) a fitting may rise off its face: lower than the ribs, so the outline that
/// blocks ships and the shadow it throws stay the sim's.
pub(super) const FITTING_HEIGHT: f32 = 0.4;
/// Paint lies this far (m) above what it is on, so they don't fight.
pub(super) const PAINT_LIFT: f32 = 0.02;
/// How much darker a recess gets with its depth: at this depth (m) its surfaces are half as
/// light as on the face. The sky hardly reaches down there, and the screen-space occlusion
/// (which `GraphicsMode::Eco` does without) only finds the creases.
const HALF_LIGHT_DEPTH: f32 = 2.5;

/// The six sides of a slab.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SlabSide {
    Start,
    End,
    Right,
    Left,
    Bottom,
    Top,
}

impl SlabSide {
    pub(super) const ALL: [Self; 6] = [
        Self::Start,
        Self::End,
        Self::Right,
        Self::Left,
        Self::Bottom,
        Self::Top,
    ];
}

/// A flat face: `x` and `y` along it (m, from its middle), heights off it.
#[derive(Clone, Copy)]
pub(super) struct Face {
    centre: Vec3,
    x_axis: Vec3,
    y_axis: Vec3,
    normal: Vec3,
    pub(super) half_size: Vec2,
}

impl Face {
    /// `side` of `slab`. On the upright ones `y` points up the slab.
    pub(super) fn of(slab: &Slab, side: SlabSide) -> Self {
        let half = slab.half_size;
        let (x_axis, y_axis, half_size, reach) = match side {
            SlabSide::Start => (Vec3::NEG_Y, Vec3::Z, half.yz(), half.x),
            SlabSide::End => (Vec3::Y, Vec3::Z, half.yz(), half.x),
            SlabSide::Right => (Vec3::X, Vec3::Z, half.xz(), half.y),
            SlabSide::Left => (Vec3::NEG_X, Vec3::Z, half.xz(), half.y),
            SlabSide::Bottom => (Vec3::X, Vec3::NEG_Y, half.xy(), half.z),
            SlabSide::Top => (Vec3::X, Vec3::Y, half.xy(), half.z),
        };
        let normal = slab.rotation * x_axis.cross(y_axis);
        Self {
            centre: slab.center + normal * reach,
            x_axis: slab.rotation * x_axis,
            y_axis: slab.rotation * y_axis,
            normal,
            half_size,
        }
    }

    pub(super) fn area(&self) -> Rect {
        Rect::from_center_half_size(Vec2::ZERO, self.half_size)
    }

    pub(super) fn at(&self, point: Vec2, height: f32) -> Vec3 {
        self.centre + self.x_axis * point.x + self.y_axis * point.y + self.normal * height
    }

    /// Where an upright face crosses the plane (z = 0) at `x`, as a `y` on it.
    pub(super) fn plane_at(&self, x: f32) -> f32 {
        -(self.centre.z + self.x_axis.z * x) / self.y_axis.z.max(1e-3)
    }
}

/// Builds relief on one face. Heights are in metres off the face, negative ones in a recess.
pub(super) struct Fitter<'a> {
    pub(super) mesh: &'a mut FlatMesh,
    pub(super) face: Face,
}

impl Fitter<'_> {
    /// `coat` as it looks at `height`: darker down in a recess.
    fn sunk(coat: Coat, height: f32) -> Coat {
        coat * (1.0 / (1.0 + (-height).max(0.0) / HALF_LIGHT_DEPTH))
    }

    /// A flat convex polygon, counter-clockwise from outside.
    fn polygon(&mut self, points: &[(Vec2, f32)], coat: Coat) {
        let at = |(point, height): (Vec2, f32)| self.face.at(point, height);
        let normal = (at(points[1]) - at(points[0]))
            .cross(at(points[2]) - at(points[0]))
            .normalize_or_zero();
        let corners: Vec<(Vec3, Coat)> = points
            .iter()
            .map(|&(point, height)| (at((point, height)), Self::sunk(coat, height)))
            .collect();
        self.mesh.polygon(&corners, normal);
    }

    /// A flat convex polygon parallel to the face.
    pub(super) fn level(&mut self, points: &[Vec2], height: f32, coat: Coat) {
        let points: Vec<_> = points.iter().map(|&point| (point, height)).collect();
        self.polygon(&points, coat);
    }

    pub(super) fn floor(&mut self, area: Rect, height: f32, coat: Coat) {
        self.level(&rect_corners(area), height, coat);
    }

    /// `area` at `height`, except the `openings` in it. Cut along the openings' edges all the
    /// way across, so no edge ends in the middle of another and lets a gap show.
    pub(super) fn floor_around(&mut self, area: Rect, openings: &[Rect], height: f32, coat: Coat) {
        let cuts = |from: f32, to: f32, inner: Vec<f32>| {
            let mut cuts = inner;
            cuts.retain(|&cut| cut > from && cut < to);
            cuts.extend([from, to]);
            cuts.sort_by(f32::total_cmp);
            cuts.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
            cuts
        };
        let columns = cuts(
            area.min.x,
            area.max.x,
            openings.iter().flat_map(|o| [o.min.x, o.max.x]).collect(),
        );
        let rows = cuts(
            area.min.y,
            area.max.y,
            openings.iter().flat_map(|o| [o.min.y, o.max.y]).collect(),
        );
        for column in columns.windows(2) {
            for row in rows.windows(2) {
                let cell = Rect::new(column[0], row[0], column[1], row[1]);
                if !openings
                    .iter()
                    .any(|opening| opening.contains(cell.center()))
                {
                    self.floor(cell, height, coat);
                }
            }
        }
    }

    /// The walls of a recess on the outline `rim` (counter-clockwise), from `top` down to
    /// `bottom`, facing into it.
    pub(super) fn walls(&mut self, rim: &[Vec2], top: f32, bottom: f32, coat: Coat) {
        for (index, &from) in rim.iter().enumerate() {
            let to = rim[(index + 1) % rim.len()];
            self.polygon(
                &[(to, bottom), (from, bottom), (from, top), (to, top)],
                coat,
            );
        }
    }

    /// A recess `depth` deep, with its floor.
    pub(super) fn recess(&mut self, area: Rect, depth: f32, coat: Coat) {
        self.walls(&rect_corners(area), 0.0, -depth, coat);
        self.floor(area, -depth, coat);
    }

    /// A solid on the outline `base` (counter-clockwise) from `bottom` to `top`, where it is
    /// drawn in by `bevel`.
    pub(super) fn solid(&mut self, base: &[Vec2], bottom: f32, top: f32, bevel: f32, coat: Coat) {
        let top = top.min(FITTING_HEIGHT);
        let count = base.len();
        // Each corner moves in along both its edges.
        let drawn_in: Vec<Vec2> = (0..count)
            .map(|index| {
                let (previous, here, next) = (
                    base[(index + count - 1) % count],
                    base[index],
                    base[(index + 1) % count],
                );
                let inward = |edge: Vec2| edge.normalize_or_zero().perp();
                let (one, other) = (inward(here - previous), inward(next - here));
                here + (one + other) * bevel / (1.0 + one.dot(other)).max(0.2)
            })
            .collect();
        // Upright up to where the bevel starts.
        let shoulder = (top - bevel).max(bottom);
        for index in 0..count {
            let next = (index + 1) % count;
            if shoulder > bottom {
                let side = [
                    (base[index], bottom),
                    (base[next], bottom),
                    (base[next], shoulder),
                    (base[index], shoulder),
                ];
                self.polygon(&side, coat);
            }
            if bevel > 0.0 {
                let slope = [
                    (base[index], shoulder),
                    (base[next], shoulder),
                    (drawn_in[next], top),
                    (drawn_in[index], top),
                ];
                self.polygon(&slope, coat);
            }
        }
        self.level(&drawn_in, top, coat);
    }

    pub(super) fn block(&mut self, area: Rect, bottom: f32, top: f32, bevel: f32, coat: Coat) {
        self.solid(&rect_corners(area), bottom, top, bevel, coat);
    }

    /// A beam from `from` to `to`, `depth` deep under its top.
    pub(super) fn beam(
        &mut self,
        [from, to]: [Vec2; 2],
        width: f32,
        depth: f32,
        top: f32,
        coat: Coat,
    ) {
        let across = (to - from).normalize_or_zero().perp() * width / 2.0;
        let base = [from - across, to - across, to + across, from + across];
        self.solid(&base, top - depth, top, 0.0, coat);
    }

    /// The upper half of a round body along the line from `from` to `to`, its axis at `axis`:
    /// `profile` lists how far along it is how thick (m, radius).
    pub(super) fn round(
        &mut self,
        [from, to]: [Vec2; 2],
        axis: f32,
        profile: &[(f32, f32)],
        coat: Coat,
    ) {
        const FACETS: usize = 6;
        let along = (to - from).normalize_or_zero();
        // From the right of the line over the top to its left.
        let ring = |(distance, radius): (f32, f32)| {
            std::array::from_fn::<_, { FACETS + 1 }, _>(|facet| {
                let turn = facet as f32 / FACETS as f32 * std::f32::consts::PI;
                let point = from + along * distance - along.perp() * turn.cos() * radius;
                (point, axis + turn.sin() * radius)
            })
        };
        for pair in profile.windows(2) {
            let (near, far) = (ring(pair[0]), ring(pair[1]));
            for facet in 0..FACETS {
                let corners = [near[facet], far[facet], far[facet + 1], near[facet + 1]];
                self.polygon(&corners, coat);
            }
        }
    }

    /// A pipe lying on the height `bottom`, with a collar every few metres.
    pub(super) fn pipe(&mut self, line: [Vec2; 2], bottom: f32, radius: f32, coat: Coat) {
        const COLLAR_SPACING: f32 = 3.2;
        let length = line[0].distance(line[1]);
        let axis = bottom + radius;
        self.round(line, axis, &[(0.0, radius), (length, radius)], coat);
        let collars = (length / COLLAR_SPACING) as usize;
        for collar in 0..collars {
            let middle = (collar as f32 + 0.5) * length / collars as f32;
            let thick = radius * 1.3;
            let (start, end) = (middle - 0.14, middle + 0.14);
            let profile = [(start, radius), (start, thick), (end, thick), (end, radius)];
            self.round(line, axis, &profile, coat);
        }
    }

    /// Paint: a convex polygon, counter-clockwise, on what lies at `height`.
    pub(super) fn paint(&mut self, points: &[Vec2], height: f32, coat: Coat) {
        self.level(points, height + PAINT_LIFT, coat);
    }

    pub(super) fn paint_line(
        &mut self,
        [from, to]: [Vec2; 2],
        width: f32,
        height: f32,
        coat: Coat,
    ) {
        let across = (to - from).normalize_or_zero().perp() * width / 2.0;
        let points = [from - across, to - across, to + across, from + across];
        self.paint(&points, height, coat);
    }

    /// The band between two outlines with as many points each.
    pub(super) fn band(&mut self, inner: &[Vec2], outer: &[Vec2], height: f32, coat: Coat) {
        for index in 0..inner.len() {
            let next = (index + 1) % inner.len();
            let points = [inner[index], outer[index], outer[next], inner[next]];
            self.level(&points, height, coat);
        }
    }

    /// Light on the height `height`: `outline` (seen whole from `middle`) blending from
    /// `bright` there to `faint` at its rim. Light doesn't get darker with the depth.
    pub(super) fn glow(
        &mut self,
        middle: Vec2,
        outline: &[Vec2],
        height: f32,
        [bright, faint]: [Coat; 2],
    ) {
        for (index, &from) in outline.iter().enumerate() {
            let to = outline[(index + 1) % outline.len()];
            let corners = [(middle, bright), (from, faint), (to, faint)];
            let corners = corners.map(|(point, coat)| (self.face.at(point, height), coat));
            self.mesh.polygon(&corners, self.face.normal);
        }
    }
}

pub(super) fn rect_corners(area: Rect) -> [Vec2; 4] {
    [
        area.min,
        Vec2::new(area.max.x, area.min.y),
        area.max,
        Vec2::new(area.min.x, area.max.y),
    ]
}

pub(super) fn circle<const CORNERS: usize>(centre: Vec2, radius: f32) -> [Vec2; CORNERS] {
    std::array::from_fn(|corner| {
        let turn = (corner as f32 + 0.5) / CORNERS as f32;
        centre + Vec2::from_angle(turn * std::f32::consts::TAU) * radius
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lighting::Finish;

    /// Every polygon faces the way its normal says: out of the slab, up from a recess's floor.
    #[test]
    fn relief_faces_outwards() {
        let slab = Slab {
            center: Vec3::ZERO,
            half_size: Vec3::new(4.0, 3.0, 2.0),
            rotation: Quat::IDENTITY,
            kind: SlabKind::Girder,
        };
        let coat = Coat::new(Vec3::splat(0.2), Finish::HULL);
        for side in SlabSide::ALL {
            let face = Face::of(&slab, side);
            assert!(face.at(Vec2::ZERO, 0.0).dot(face.normal) > 0.0, "{side:?}");
            let mut mesh = FlatMesh::default();
            let mut fitter = Fitter {
                mesh: &mut mesh,
                face,
            };
            let area = Rect::from_center_half_size(Vec2::ZERO, Vec2::splat(1.0));
            fitter.solid(&rect_corners(area), 0.0, 0.3, 0.1, coat);
            for corner in mesh.positions.iter().zip(&mesh.normals) {
                let (position, normal) = (Vec3::from(*corner.0), Vec3::from(*corner.1));
                let middle = face.at(Vec2::ZERO, 0.0);
                assert!((position - middle).dot(normal) > 0.0, "{side:?}");
            }
            let mut mesh = FlatMesh::default();
            let mut fitter = Fitter {
                mesh: &mut mesh,
                face,
            };
            fitter.recess(area, 1.0, coat);
            for corner in mesh.positions.iter().zip(&mesh.normals) {
                let (position, normal) = (Vec3::from(*corner.0), Vec3::from(*corner.1));
                let inside = face.at(Vec2::ZERO, -0.5);
                assert!((position - inside).dot(normal) < 0.0, "{side:?}");
            }
        }
    }
}
