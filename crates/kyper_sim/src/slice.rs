//! The two 2D slices the sim plays on, derived from a solid body's 3D mesh (PLAN §7.4):
//!
//! - the [`CrossSection`] where the mesh cuts the plane (z = 0): the collider, and what
//!   blocks sight and light sources in the plane;
//! - the [`StarFootprint`]: the shadow the part above the plane casts onto it, along the
//!   star's direction. It depends on the star's direction in the body's frame, which
//!   changes as the body turns, so the [`ShadowCaster`] (that part of the mesh) is kept
//!   and the footprint derived from it where it is needed.
//!
//! Parts above or below the plane cast shadows but don't block ships or sight.

use avian2d::parry::transformation::hertel_mehlhorn;
use avian2d::prelude::*;
use bevy::prelude::*;

use crate::geometry::{clip_half_plane, convex_hull, polygon_area, polygon_distance};

/// Where a solid body cuts the plane, as convex parts in its local frame (as many as a
/// concave section needs). Blocks ships (it is the body's collider), sight and light
/// sources (PLAN §7.3). Holes in a section are filled.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
pub struct CrossSection {
    /// Counter-clockwise convex polygons.
    parts: Vec<Vec<Vec2>>,
    /// The edges between solid and space, each with the solid on its left: the parts'
    /// edges without those they share.
    surface: Vec<[Vec2; 2]>,
}

/// Distance (m) below which two points of a section count as one, and a point as lying on
/// the line through its neighbours.
const SECTION_EPSILON: f32 = 1e-4;

impl CrossSection {
    /// A convex section, such as a prism's.
    pub fn convex(outline: &[Vec2]) -> Self {
        let hull = convex_hull(outline);
        Self {
            surface: closed_edges(&hull).collect(),
            parts: vec![hull],
        }
    }

    /// The section with a simple, counter-clockwise `outline`, which may be concave.
    pub fn of_outline(outline: &[Vec2]) -> Self {
        Self {
            parts: convex_parts(outline),
            surface: closed_edges(outline).collect(),
        }
    }

    /// A section made of convex parts, such as a body of several prisms.
    pub fn of_convex_parts<'a>(outlines: impl IntoIterator<Item = &'a [Vec2]>) -> Self {
        Self {
            parts: outlines.into_iter().map(convex_hull).collect(),
        }
    }

    /// The section of a closed, outward-facing triangle mesh at z = 0, or `None` if the
    /// mesh doesn't cross the plane.
    ///
    /// Every triangle that crosses the plane gives a segment, oriented with the solid on
    /// its left; the segments chain into loops through the mesh edges they cross. Loops
    /// running counter-clockwise are outlines, clockwise ones holes, which are dropped.
    /// Concave outlines are triangulated and merged into convex parts (Hertel-Mehlhorn).
    /// Built only from the mesh's vertices and their order, so it comes out the same
    /// wherever it is built from the same mesh. The mesh must be closed, with shared
    /// vertices (a crack drops the loop it is on).
    pub fn of_mesh(vertices: &[Vec3], triangles: &[[u32; 3]]) -> Option<Self> {
        let outlines: Vec<Vec<Vec2>> = section_loops(vertices, triangles)
            .into_iter()
            .filter(|outline| outline.len() >= 3 && signed_area(outline) > SECTION_EPSILON)
            .collect();
        let parts: Vec<Vec<Vec2>> = outlines
            .iter()
            .flat_map(|outline| convex_parts(outline))
            .collect();
        let surface = outlines
            .iter()
            .flat_map(|outline| closed_edges(outline))
            .collect();
        (!parts.is_empty()).then_some(Self { parts, surface })
    }

    /// The part on the `normal` side of the line through `point`, or `None` if nothing
    /// is left. A body cut by a vertical plane has this section.
    pub fn clipped(&self, point: Vec2, normal: Vec2) -> Option<Self> {
        let parts: Vec<Vec<Vec2>> = self
            .parts
            .iter()
            .map(|part| simplify(clip_half_plane(part, point, normal)))
            .filter(|part| part.len() >= 3 && polygon_area(part) > SECTION_EPSILON)
            .collect();
        let normal = normal.normalize_or_zero();
        let height = |corner: Vec2| (corner - point).dot(normal);
        let kept = self
            .surface
            .iter()
            .filter_map(|&edge| clip_edge(edge, height));
        // The cut itself: where the parts now end on it.
        let cut = parts
            .iter()
            .flat_map(|part| closed_edges(part))
            .filter(|&[start, end]| {
                height(start).abs() < ON_CUT
                    && height(end).abs() < ON_CUT
                    // Not a surface that was there before, facing the other way.
                    && (end - start).perp_dot(normal) > 0.0
            });
        let surface = kept.chain(cut).collect();
        (!parts.is_empty()).then_some(Self { parts, surface })
    }

    /// The same section with every point moved by `offset`.
    pub fn translated(&self, offset: Vec2) -> Self {
        Self {
            parts: self
                .parts
                .iter()
                .map(|part| part.iter().map(|&point| point + offset).collect())
                .collect(),
            surface: self
                .surface
                .iter()
                .map(|edge| edge.map(|point| point + offset))
                .collect(),
        }
    }

    /// The same section `scale` times as big.
    pub fn scaled(&self, scale: f32) -> Self {
        Self {
            parts: self
                .parts
                .iter()
                .map(|part| part.iter().map(|&point| point * scale).collect())
                .collect(),
            surface: self
                .surface
                .iter()
                .map(|edge| edge.map(|point| point * scale))
                .collect(),
        }
    }

    /// Counter-clockwise convex polygons in the body's local frame.
    pub fn parts(&self) -> &[Vec<Vec2>] {
        &self.parts
    }

    /// The edges between solid and space, each with the solid on its left.
    pub fn surface(&self) -> &[[Vec2; 2]] {
        &self.surface
    }

    /// The point on the surface nearest to `point` (local frame) and the outward normal
    /// there: that of the surface around it, so at a corner it points between the two
    /// sides and small unevenness doesn't turn it.
    pub fn nearest_surface(&self, point: Vec2) -> Option<(Vec2, Vec2)> {
        /// How far (m) around the nearest point the surface counts.
        const AROUND: f32 = 0.3;
        let on_edge = |[start, end]: [Vec2; 2], point: Vec2| {
            let along = (point - start).dot(end - start)
                / (end - start).length_squared().max(f32::MIN_POSITIVE);
            start.lerp(end, along.clamp(0.0, 1.0))
        };
        let outward = |[start, end]: [Vec2; 2]| -(end - start).perp();
        let (edge, nearest) = self
            .surface
            .iter()
            .map(|&edge| (edge, on_edge(edge, point)))
            .min_by(|(_, a), (_, b)| {
                a.distance_squared(point)
                    .total_cmp(&b.distance_squared(point))
            })?;
        let around: Vec2 = self
            .surface
            .iter()
            .filter_map(|&[start, end]| {
                // The stretch of this edge within the circle.
                let direction = (end - start).try_normalize()?;
                let middle = (nearest - start).dot(direction);
                let aside = nearest.distance_squared(start + direction * middle);
                let half = (AROUND * AROUND - aside).max(0.0).sqrt();
                let from = (middle - half).max(0.0);
                let to = (middle + half).min(start.distance(end));
                (to > from).then(|| outward([start, end]).normalize_or_zero() * (to - from))
            })
            .sum();
        let normal = around
            .try_normalize()
            .or_else(|| outward(edge).try_normalize())?;
        Some((nearest, normal))
    }

    /// Distance (m) from `point` (local frame) to the section: 0 inside.
    pub fn distance(&self, point: Vec2) -> f32 {
        if self.contains(point) {
            return 0.0;
        }
        self.parts
            .iter()
            .map(|part| polygon_distance(part, point))
            .fold(f32::INFINITY, f32::min)
    }

    /// Whether the surface runs through a convex, counter-clockwise polygon (local frame).
    pub fn surface_crosses(&self, polygon: &[Vec2]) -> bool {
        self.surface.iter().any(|&edge| {
            closed_edges(polygon)
                .try_fold(edge, |edge, [start, end]| {
                    clip_edge(edge, |point| (end - start).perp_dot(point - start))
                })
                .is_some()
        })
    }

    /// The convex hull of each connected piece of the section, biggest first. Pieces that
    /// hang together by less than `NECK` count as apart.
    pub(crate) fn island_hulls(&self) -> Vec<Vec<Vec2>> {
        let mut islands: Vec<Vec<&Vec<Vec2>>> = Vec::new();
        for part in &self.parts {
            // Joins every island it touches into one.
            let (touching, apart): (Vec<_>, Vec<_>) = islands
                .into_iter()
                .partition(|island| island.iter().any(|other| are_joined(part, other)));
            islands = apart;
            islands.push(touching.into_iter().flatten().chain([part]).collect());
        }
        let mut hulls: Vec<Vec<Vec2>> = islands
            .into_iter()
            .map(|island| convex_hull(&island.into_iter().flatten().copied().collect::<Vec<_>>()))
            .collect();
        hulls.sort_by(|a, b| polygon_area(b).total_cmp(&polygon_area(a)));
        hulls
    }

    pub fn area(&self) -> f32 {
        self.parts.iter().map(|part| polygon_area(part)).sum()
    }

    /// Whether `point` (local frame) lies in the section.
    pub fn contains(&self, point: Vec2) -> bool {
        self.parts.iter().any(|part| {
            (0..part.len()).all(|i| {
                let (a, b) = (part[i], part[(i + 1) % part.len()]);
                (b - a).perp_dot(point - a) >= -1e-6
            })
        })
    }

    /// The body's collider: one convex polygon per part.
    pub fn collider(&self) -> Option<Collider> {
        let mut parts: Vec<Collider> = self
            .parts
            .iter()
            .filter_map(|part| Collider::convex_hull(part))
            .collect();
        match parts.len() {
            0 => None,
            1 => parts.pop(),
            _ => Some(Collider::compound(
                parts
                    .into_iter()
                    .map(|part| (Position::default(), Rotation::default(), part))
                    .collect(),
            )),
        }
    }
}

/// Distance (m) within which a corner counts as lying on a cut.
const ON_CUT: f32 = 5e-4;
/// How long (m) the seam between two parts of one piece of rock is at least.
const NECK: f32 = 0.05;

/// The edges of a closed polygon.
fn closed_edges(polygon: &[Vec2]) -> impl Iterator<Item = [Vec2; 2]> + '_ {
    (0..polygon.len()).map(|index| [polygon[index], polygon[(index + 1) % polygon.len()]])
}

/// The stretch of an edge where `height` (linear in the point) is positive.
fn clip_edge([start, end]: [Vec2; 2], height: impl Fn(Vec2) -> f32) -> Option<[Vec2; 2]> {
    let (at_start, at_end) = (height(start), height(end));
    if at_start <= 0.0 && at_end <= 0.0 {
        return None;
    }
    let crossing = || start.lerp(end, at_start / (at_start - at_end));
    Some([
        if at_start < 0.0 { crossing() } else { start },
        if at_end < 0.0 { crossing() } else { end },
    ])
}

/// Whether two convex, counter-clockwise polygons share a stretch of an edge, on either
/// side of it.
fn are_joined(a: &[Vec2], b: &[Vec2]) -> bool {
    closed_edges(a).any(|[start, end]| {
        let Some(direction) = (end - start).try_normalize() else {
            return false;
        };
        let length = start.distance(end);
        closed_edges(b).any(|other| {
            let [from, to] = other.map(|corner| (corner - start).dot(direction));
            let on_line = other
                .iter()
                .all(|&corner| direction.perp_dot(corner - start).abs() < ON_CUT);
            // The other polygon runs the opposite way along it.
            on_line && from.min(length) - to.max(0.0) > NECK
        })
    })
}

/// Closed loops where the mesh crosses z = 0, solid on the left. Vertices at exactly
/// z = 0 count as above the plane, so every crossing lies on an edge from a vertex below
/// to one above, and each such edge is shared by the two triangles it chains together.
fn section_loops(vertices: &[Vec3], triangles: &[[u32; 3]]) -> Vec<Vec<Vec2>> {
    let above = |index: u32| vertices[index as usize].z >= 0.0;
    let edge_key = |a: u32, b: u32| if a < b { (a, b) } else { (b, a) };
    // From the edge where a triangle goes below the plane (counter-clockwise) to the one
    // where it comes back up: that runs along `z × normal`, with the solid on its left.
    let mut segments: Vec<((u32, u32), (u32, u32))> = Vec::new();
    for triangle in triangles {
        let mut down = None;
        let mut up = None;
        for corner in 0..3 {
            let (a, b) = (triangle[corner], triangle[(corner + 1) % 3]);
            match (above(a), above(b)) {
                (true, false) => down = Some(edge_key(a, b)),
                (false, true) => up = Some(edge_key(a, b)),
                _ => {}
            }
        }
        if let (Some(down), Some(up)) = (down, up) {
            segments.push((down, up));
        }
    }
    // The point on an edge depends only on the edge, so both triangles that share it
    // agree to the bit.
    let crossing = |(a, b): (u32, u32)| {
        let (a, b) = (vertices[a as usize], vertices[b as usize]);
        a.lerp(b, a.z / (a.z - b.z)).truncate()
    };

    let mut starting_at: std::collections::BTreeMap<(u32, u32), usize> = segments
        .iter()
        .enumerate()
        .map(|(index, &(start, _))| (start, index))
        .collect();
    let mut loops = Vec::new();
    for first in 0..segments.len() {
        let start = segments[first].0;
        if starting_at.remove(&start).is_none() {
            continue; // already part of a loop
        }
        let mut points = vec![crossing(start)];
        let mut end = segments[first].1;
        while end != start {
            let Some(next) = starting_at.remove(&end) else {
                break; // an open mesh: drop the chain
            };
            points.push(crossing(end));
            end = segments[next].1;
        }
        if end == start {
            loops.push(simplify(points));
        }
    }
    loops
}

/// Drops repeated points and points on the line through their neighbours: vertices at
/// z = 0 and old cuts leave both, and they would only make more parts.
fn simplify(mut points: Vec<Vec2>) -> Vec<Vec2> {
    loop {
        let count = points.len();
        if count < 3 {
            return points;
        }
        let redundant = (0..count).find(|&i| {
            let previous = points[(i + count - 1) % count];
            let next = points[(i + 1) % count];
            let point = points[i];
            let span = next - previous;
            point.distance(previous) < SECTION_EPSILON
                || span.length() < SECTION_EPSILON
                || (span.perp_dot(point - previous) / span.length()).abs() < SECTION_EPSILON
                    && (point - previous).dot(span) > 0.0
                    && (point - next).dot(span) < 0.0
        });
        match redundant {
            Some(index) => {
                points.remove(index);
            }
            None => return points,
        }
    }
}

fn signed_area(polygon: &[Vec2]) -> f32 {
    (0..polygon.len())
        .map(|i| polygon[i].perp_dot(polygon[(i + 1) % polygon.len()]))
        .sum::<f32>()
        * 0.5
}

fn is_convex(polygon: &[Vec2]) -> bool {
    let count = polygon.len();
    (0..count).all(|i| {
        let (a, b, c) = (
            polygon[i],
            polygon[(i + 1) % count],
            polygon[(i + 2) % count],
        );
        (b - a).perp_dot(c - b) >= 0.0
    })
}

/// A counter-clockwise outline as convex polygons: itself if it is convex, otherwise its
/// triangles merged into as few as Hertel-Mehlhorn finds.
fn convex_parts(outline: &[Vec2]) -> Vec<Vec<Vec2>> {
    if is_convex(outline) {
        return vec![outline.to_vec()];
    }
    let mut indices: Vec<u32> = Vec::new();
    earcut::Earcut::new().earcut(
        outline.iter().map(|point| point.to_array()),
        &[] as &[u32],
        &mut indices,
    );
    let triangles: Vec<[u32; 3]> = indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|&[a, b, c]| {
            let ccw = (outline[b as usize] - outline[a as usize])
                .perp_dot(outline[c as usize] - outline[a as usize])
                >= 0.0;
            if ccw { [a, b, c] } else { [a, c, b] }
        })
        .collect();
    hertel_mehlhorn(outline, &triangles)
}

/// The part of a solid body above the plane, as triangles in its local frame (clipped at
/// z = 0, outward facing). It casts the body's [`StarFootprint`].
#[derive(Component, Debug, Clone, PartialEq)]
pub struct ShadowCaster {
    triangles: Vec<[Vec3; 3]>,
    /// Farthest any triangle reaches from the local origin in the plane (m).
    reach: f32,
    /// Highest point (m).
    top: f32,
}

impl ShadowCaster {
    /// The part above z = 0 of a closed, outward-facing triangle mesh.
    pub fn of_mesh(vertices: &[Vec3], triangles: &[[u32; 3]]) -> Self {
        let mut above: Vec<[Vec3; 3]> = Vec::new();
        for triangle in triangles {
            let corners = triangle.map(|index| vertices[index as usize]);
            let clipped = clip_above_plane(&corners);
            // A fan: the clipped polygon is convex (a triangle or a quad).
            for i in 1..clipped.len().saturating_sub(1) {
                above.push([clipped[0], clipped[i], clipped[i + 1]]);
            }
        }
        let corners = || above.iter().flatten();
        Self {
            reach: corners()
                .map(|corner| corner.truncate().length())
                .fold(0.0, f32::max),
            top: corners().map(|corner| corner.z).fold(0.0, f32::max),
            triangles: above,
        }
    }

    /// A vertical prism over a convex outline, `height` tall and centred on the plane.
    pub fn prism(outline: &[Vec2], height: f32) -> Self {
        let outline = convex_hull(outline);
        let count = outline.len() as u32;
        let half = height * 0.5;
        let vertices: Vec<Vec3> = outline
            .iter()
            .map(|corner| corner.extend(-half))
            .chain(outline.iter().map(|corner| corner.extend(half)))
            .collect();
        let mut triangles = Vec::new();
        for i in 0..count {
            let next = (i + 1) % count;
            triangles.push([i, next, count + next]);
            triangles.push([i, count + next, count + i]);
        }
        for i in 1..count.saturating_sub(1) {
            triangles.push([count, count + i, count + i + 1]);
            triangles.push([0, i + 1, i]);
        }
        Self::of_mesh(&vertices, &triangles)
    }

    /// Everything these cast, as one body.
    pub fn union(casters: impl IntoIterator<Item = Self>) -> Self {
        casters.into_iter().fold(
            Self {
                triangles: Vec::new(),
                reach: 0.0,
                top: 0.0,
            },
            |mut all, caster| {
                all.triangles.extend(caster.triangles);
                all.reach = all.reach.max(caster.reach);
                all.top = all.top.max(caster.top);
                all
            },
        )
    }

    /// Highest point above the plane (m).
    pub fn top(&self) -> f32 {
        self.top
    }

    /// The shadow on the plane with the star along `star` (unit vector towards it, in the
    /// local frame, above the plane).
    pub fn footprint(&self, star: Vec3) -> StarFootprint {
        let triangles: Vec<[Vec2; 3]> = self.footprint_parts(star).collect();
        let corners = || triangles.iter().flatten().copied();
        StarFootprint {
            min: corners().fold(Vec2::MAX, Vec2::min),
            max: corners().fold(Vec2::MIN, Vec2::max),
            triangles,
        }
    }

    /// Whether the body shades `point` (local frame) from the star along `star`: the
    /// point lies in the [`StarFootprint`]. Points nowhere near the shadow cost a distance
    /// test, the rest a pass over the triangles that would make up the footprint, without
    /// building it.
    pub fn shades(&self, point: Vec2, star: Vec3) -> bool {
        if star.z <= 0.0 {
            return false;
        }
        // The shadow lies within `reach` of the line from the origin along the shadow,
        // as long as the highest point's shadow.
        let tip = -star.truncate() * (self.top / star.z);
        let along = (point.dot(tip) / tip.length_squared().max(1e-12)).clamp(0.0, 1.0);
        if point.distance_squared(tip * along) > self.reach * self.reach {
            return false;
        }
        self.footprint_parts(star)
            .any(|triangle| triangle_contains(&triangle, point))
    }

    /// The triangles facing the star, projected along it onto the plane. Every ray from
    /// the plane towards the star that meets the body leaves it through one of them, so
    /// together they are its shadow.
    fn footprint_parts(&self, star: Vec3) -> impl Iterator<Item = [Vec2; 3]> + '_ {
        let shift = -star.truncate() / star.z;
        self.triangles.iter().filter_map(move |corners| {
            let normal = (corners[1] - corners[0]).cross(corners[2] - corners[0]);
            (normal.dot(star) > 0.0)
                .then(|| corners.map(|corner| corner.truncate() + shift * corner.z))
        })
    }
}

/// The part of a triangle at or above z = 0, in order: none, a triangle or a quad.
fn clip_above_plane(corners: &[Vec3; 3]) -> Vec<Vec3> {
    let mut clipped = Vec::with_capacity(4);
    for i in 0..3 {
        let (current, next) = (corners[i], corners[(i + 1) % 3]);
        if current.z >= 0.0 {
            clipped.push(current);
        }
        if (current.z >= 0.0) != (next.z >= 0.0) {
            // Interpolated from the lower corner, so both triangles sharing the edge get
            // the same point.
            let (low, high) = if current.z < next.z {
                (current, next)
            } else {
                (next, current)
            };
            let mut point = low.lerp(high, low.z / (low.z - high.z));
            point.z = 0.0;
            clipped.push(point);
        }
    }
    clipped
}

/// Whether `point` lies in a triangle of either orientation, edges included.
fn triangle_contains(triangle: &[Vec2; 3], point: Vec2) -> bool {
    let side = |a: Vec2, b: Vec2| (b - a).perp_dot(point - a);
    let sides = [
        side(triangle[0], triangle[1]),
        side(triangle[1], triangle[2]),
        side(triangle[2], triangle[0]),
    ];
    sides.iter().all(|&side| side >= -1e-6) || sides.iter().all(|&side| side <= 1e-6)
}

/// The star's shadow of a body on the plane, in its local frame: the union of convex
/// parts (triangles), for one direction of the star (PLAN §7.2).
#[derive(Debug, Clone, PartialEq)]
pub struct StarFootprint {
    triangles: Vec<[Vec2; 3]>,
    min: Vec2,
    max: Vec2,
}

impl StarFootprint {
    pub fn parts(&self) -> &[[Vec2; 3]] {
        &self.triangles
    }

    pub fn contains(&self, point: Vec2) -> bool {
        point.cmpge(self.min).all()
            && point.cmple(self.max).all()
            && self
                .triangles
                .iter()
                .any(|triangle| triangle_contains(triangle, point))
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<CrossSection>();
}

#[cfg(test)]
mod tests {
    use parry3d::query::Ray;
    use parry3d::query::{PointQuery, RayCast};
    use parry3d::shape::{TriMesh, TriMeshFlags};

    use super::*;
    use crate::asteroid::AsteroidShape;
    use crate::asteroid_model::AsteroidModels;
    use crate::procedural_rock::RockFamily;
    use crate::rock_mesh::RockMesh;
    use crate::rock_mesh::tests::{bundled_models, worn_rock};

    /// The star at 7° above the plane, from `azimuth`.
    fn star(azimuth: f32) -> Vec3 {
        let elevation: f32 = 0.12;
        (Vec2::from_angle(azimuth) * elevation.cos()).extend(elevation.sin())
    }

    fn trimesh(mesh: &RockMesh) -> TriMesh {
        TriMesh::with_flags(
            mesh.vertices().to_vec(),
            mesh.triangles().to_vec(),
            TriMeshFlags::ORIENTED,
        )
        .unwrap()
    }

    /// Points on a grid of `spacing` over a square of half-size `extent`, offset so they
    /// don't line up with anything.
    fn grid(extent: f32, spacing: f32) -> impl Iterator<Item = Vec2> {
        let steps = (extent / spacing) as i32;
        (-steps..=steps).flat_map(move |y| {
            (-steps..=steps).map(move |x| Vec2::new(x as f32 + 0.137, y as f32 + 0.291) * spacing)
        })
    }

    /// The rocks the slices are checked on: procedural ones, uncut, cut and worn, and the
    /// bundled models, uncut and cut.
    fn rocks() -> Vec<(AsteroidShape, AsteroidModels)> {
        let procedural = AsteroidModels::default();
        let rock = AsteroidShape::procedural(RockFamily::Boulder, 11, 6.0);
        let cut = |shape: &AsteroidShape, models: &AsteroidModels, point, normal| {
            shape.cut(models, point, normal).swap_remove(0).shape
        };
        let fragment = cut(&rock, &procedural, Vec2::new(1.0, 0.5), Vec2::new(1.0, 0.3));
        let mut rocks = vec![
            (rock, procedural.clone()),
            (fragment, procedural.clone()),
            (worn_rock(40), procedural.clone()),
        ];
        for family in RockFamily::ALL {
            let rock = AsteroidShape::procedural(family, 4, 6.0);
            let fragment = cut(&rock, &procedural, Vec2::new(0.5, 0.0), Vec2::new(1.0, 0.3));
            rocks.push((rock, procedural.clone()));
            rocks.push((fragment, procedural.clone()));
        }
        let models = bundled_models();
        for id in models.ids() {
            let model = AsteroidShape::model(id, models.get(id).unwrap(), 5.0);
            let fragment = cut(&model, &models, Vec2::new(-0.5, 0.2), Vec2::new(-1.0, 0.4));
            rocks.push((model, models.clone()));
            rocks.push((fragment, models.clone()));
        }
        rocks
    }

    #[test]
    fn footprint_agrees_with_a_ray_cast_against_the_mesh() {
        for (shape, models) in rocks() {
            let mesh = RockMesh::new(&shape, &models, None).unwrap();
            let caster = mesh.shadow_caster();
            let solid = trimesh(&mesh);
            for azimuth in [0.0, 1.3, 2.5, 4.4] {
                let star = star(azimuth);
                let footprint = caster.footprint(star);
                let (mut shadowed, mut disagreeing, mut tested) = (0, 0, 0);
                for point in grid(40.0, 0.25) {
                    let ray = Ray::new(point.extend(0.0), star);
                    let hit = solid.intersects_local_ray(&ray, 100.0);
                    let in_footprint = footprint.contains(point);
                    assert_eq!(caster.shades(point, star), in_footprint);
                    tested += 1;
                    shadowed += usize::from(hit);
                    disagreeing += usize::from(hit != in_footprint);
                }
                assert!(shadowed > 100, "{:?}: casts a shadow", shape.source);
                // Rays grazing a triangle's edge may slip through either test.
                assert!(
                    disagreeing * 2000 <= tested,
                    "{:?} from {azimuth}: {disagreeing} of {shadowed} shadowed points disagree",
                    shape.source
                );
            }
        }
    }

    #[test]
    fn cross_section_agrees_with_the_mesh_at_the_plane() {
        for (shape, models) in rocks() {
            let mesh = RockMesh::new(&shape, &models, None).unwrap();
            let section = mesh.cross_section().unwrap();
            for part in section.parts() {
                assert!(is_convex(part), "{:?}: convex parts", shape.source);
            }
            let solid = trimesh(&mesh);
            let (mut inside, mut disagreeing, mut tested) = (0, 0, 0);
            for point in grid(15.0, 0.1) {
                let in_mesh = solid.contains_local_point(point.extend(0.0));
                let in_section = section.contains(point);
                tested += 1;
                inside += usize::from(in_mesh);
                disagreeing += usize::from(in_mesh != in_section);
            }
            assert!(inside > 100, "{:?}: has a section", shape.source);
            assert!(
                disagreeing * 2000 <= tested,
                "{:?}: {disagreeing} of {inside} points disagree",
                shape.source
            );
        }
    }

    #[test]
    fn a_procedural_rock_cuts_the_plane_along_its_outline() {
        let shape = worn_rock(20);
        let mesh = RockMesh::new(&shape, &AsteroidModels::default(), None).unwrap();
        let section = mesh.cross_section().unwrap();
        assert_eq!(section.parts().len(), 1, "convex like the outline");
        assert!((section.area() - shape.area()).abs() < 0.02 * shape.area());
    }

    #[test]
    #[ignore = "scratch"]
    fn scratch() {
        for family in RockFamily::ALL {
            for radius in [0.6f32, 2.0, 5.0, 12.0] {
                let mut worst = (0.0f32, 0.0f32, 0);
                for seed in 0..25 {
                    let (positions, triangles) = crate::procedural_rock::procedural_rock(family, seed, radius);
                    let plan = crate::procedural_rock::RockPlan::new(family, seed, radius);
                    let seen: f32 = triangles.iter().map(|&[a, b, c]| {
                        let corner = |index: u32| positions[index as usize].truncate();
                        (corner(b) - corner(a)).perp_dot(corner(c) - corner(a)).abs() * 0.5
                    }).sum();
                    let area = polygon_area(&plan.outline);
                    let section = CrossSection::of_mesh(&positions, &triangles).unwrap();
                    worst.0 = worst.0.max((seen / area - 2.0).abs());
                    worst.1 = worst.1.max((section.area() / area - 1.0).abs());
                    worst.2 = worst.2.max(section.parts().len());
                }
                println!("{family:?} {radius}: seen {} section {} parts {} verts {}", worst.0, worst.1, worst.2, crate::procedural_rock::procedural_rock(family, 1, radius).0.len());
            }
        }
        for family in RockFamily::ALL {
            let models = AsteroidModels::default();
            let (mut wrong, mut open) = (0, 0);
            for seed in 0..60 {
                let rock = AsteroidShape::procedural(family, seed, 6.0);
                let fragment = rock.cut(&models, Vec2::new(0.5, 0.0), Vec2::new(1.0, 0.3)).swap_remove(0).shape;
                let mesh = RockMesh::new(&fragment, &models, None).unwrap();
                let section = mesh.cross_section().unwrap();
                let solid = trimesh(&mesh);
                let bad = grid(12.0, 0.5).filter(|p| solid.contains_local_point(p.extend(0.0)) != section.contains(*p)).count();
                wrong += usize::from(bad > 5);
                let mut edges = std::collections::HashMap::<(u32, u32), i32>::new();
                for t in mesh.triangles() {
                    for i in 0..3 {
                        let (a, b) = (t[i], t[(i + 1) % 3]);
                        *edges.entry((a.min(b), a.max(b))).or_default() += if a < b { 1 } else { -1 };
                    }
                }
                open += usize::from(edges.values().any(|&n| n != 0));
            }
            println!("disagree {family:?}: contains wrong {wrong}, open {open} of 60");
        }
        for (shape, models) in rocks() {
            let mesh = RockMesh::new(&shape, &models, None).unwrap();
            let section = mesh.cross_section().unwrap();
            let solid = trimesh(&mesh);
            let at = |z: f32| grid(15.0, 0.1).filter(|p| solid.contains_local_point(p.extend(z)) != section.contains(*p)).count();
            println!("{:?} cuts {}: area {} outline {} disagree {} {}", shape.source, shape.cuts.len(), section.area(), shape.area(), at(0.0), at(0.01));
        }
    }

    /// The surface is where solid ends: its edges have rock on their left and none on
    /// their right, also along a cut and across the seams between parts.
    #[test]
    fn the_surface_runs_between_rock_and_space() {
        for (shape, models) in rocks() {
            let section = RockMesh::new(&shape, &models, None)
                .and_then(|mesh| mesh.cross_section())
                .unwrap();
            for &[start, end] in section.surface() {
                if start.distance(end) < 0.05 {
                    continue;
                }
                let left = (end - start).perp().normalize() * 0.005;
                let middle = start.midpoint(end);
                assert!(section.contains(middle + left), "{:?}", shape.source);
                assert!(!section.contains(middle - left), "{:?}", shape.source);
            }
            let around: f32 = section
                .surface()
                .iter()
                .map(|[start, end]| start.perp_dot(*end) * 0.5)
                .sum();
            assert!(
                (around - section.area()).abs() < 1e-2 * section.area(),
                "{:?}: goes all the way round",
                shape.source
            );
        }
    }

    #[test]
    fn same_shape_same_slices() {
        let star = star(2.5);
        for (shape, models) in rocks() {
            let slices = || {
                let mesh = RockMesh::new(&shape, &models, None).unwrap();
                (
                    mesh.cross_section().unwrap(),
                    mesh.shadow_caster().footprint(star),
                )
            };
            assert_eq!(slices(), slices(), "{:?}", shape.source);
        }
    }

    #[test]
    fn a_prism_shadow_is_as_long_as_its_height() {
        let square = [
            Vec2::new(-1.0, -1.0),
            Vec2::new(1.0, -1.0),
            Vec2::ONE,
            Vec2::new(-1.0, 1.0),
        ];
        let caster = ShadowCaster::prism(&square, 4.0);
        let star = star(0.0);
        let length = 2.0 * star.truncate().length() / star.z;
        assert!(caster.shades(Vec2::new(-1.0 - length + 0.05, 0.0), star));
        assert!(!caster.shades(Vec2::new(-1.0 - length - 0.05, 0.0), star));
        assert!(caster.shades(Vec2::new(-2.0, 0.99), star));
        assert!(!caster.shades(Vec2::new(-2.0, 1.01), star));
        assert!(
            !caster.shades(Vec2::new(1.5, 0.0), star),
            "not towards the star"
        );
        assert_eq!(CrossSection::convex(&square).area(), 4.0);
    }

    /// Cost of building a rock's mesh and slices, and of the star test near it:
    /// `cargo test --workspace --release slice_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing, run by hand"]
    fn slice_cost() {
        let models = AsteroidModels::default();
        let rocks: Vec<AsteroidShape> = (0..40)
            .map(|seed| {
                AsteroidShape::procedural(
                    RockFamily::Boulder,
                    seed,
                    0.6 + 11.4 * (seed as f32 / 40.0).powi(2),
                )
            })
            .collect();
        let start = std::time::Instant::now();
        let meshes: Vec<RockMesh> = rocks
            .iter()
            .map(|shape| RockMesh::new(shape, &models, None).unwrap())
            .collect();
        let built = start.elapsed() / rocks.len() as u32;
        let start = std::time::Instant::now();
        let casters: Vec<ShadowCaster> = meshes
            .iter()
            .map(|mesh| {
                std::hint::black_box(mesh.cross_section());
                mesh.shadow_caster()
            })
            .collect();
        let sliced = start.elapsed() / rocks.len() as u32;
        let star = star(2.5);
        let start = std::time::Instant::now();
        for caster in &casters {
            std::hint::black_box(caster.footprint(star));
        }
        let footprint = start.elapsed() / rocks.len() as u32;
        // Points in and near the shadow of the biggest rock, and far from it.
        let caster = casters.last().unwrap();
        let near: Vec<Vec2> = grid(20.0, 0.5)
            .map(|point| point - star.truncate() * 12.0)
            .collect();
        let start = std::time::Instant::now();
        for &point in &near {
            std::hint::black_box(caster.shades(point, star));
        }
        let shades_near = start.elapsed() / near.len() as u32;
        let start = std::time::Instant::now();
        for &point in &near {
            std::hint::black_box(caster.shades(point + Vec2::splat(100.0), star));
        }
        let shades_far = start.elapsed() / near.len() as u32;
        println!(
            "per rock: mesh {built:?}, slices {sliced:?}, footprint {footprint:?} ({} triangles in the biggest); star test near a big rock {shades_near:?}, far {shades_far:?}",
            casters.last().unwrap().footprint(star).parts().len()
        );
    }
}
