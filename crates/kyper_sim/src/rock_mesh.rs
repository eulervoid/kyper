//! 3D asteroid meshes (PLAN §6.1, §7.4). Every fragment is rebuilt from its source
//! (procedural rock or custom model) by applying its cuts as vertical planes, so pieces
//! look like they came out of the rock they were cut from. The result is squashed
//! vertically to the fragment's height, so thin pieces come out low.
//!
//! The mesh is the truth: the client draws it, and the sim plays on its slices
//! ([`crate::slice`]). Server and clients build it from the replicated
//! [`AsteroidShape`], so they derive the same slices.

use std::sync::Arc;

use bevy::prelude::*;
use parry3d::query::SplitResult;
use parry3d::shape::{TriMesh, TriMeshFlags};

use crate::asteroid::{AsteroidShape, AsteroidSource, Cut};
use crate::asteroid_model::AsteroidModels;
use crate::procedural_rock::procedural_rock;
use crate::slice::{CrossSection, ShadowCaster};

/// Distance below which a vertex counts as lying on a cut plane (m).
const PLANE_EPSILON: f32 = 1e-4;

/// How far every vertex off a cut plane is kept beyond the epsilon of the cut (m), see
/// [`cut_epsilon`]. Far more than the rounding errors of distances within a rock: `f32`s
/// are 2e-6 m apart at 30 m.
const PLANE_EPSILON_MARGIN: f32 = 1e-4;

/// How far a piece's outline may stick out of the rock it was cut from, by rounding (m).
const OUTLINE_TOLERANCE: f32 = 1e-2;

/// The 3D mesh of an asteroid: its source mesh with its cuts applied. Kept on the entity
/// so a chip, or a piece breaking off, only needs its own cuts: carving from scratch costs
/// many milliseconds once a rock has a dozen cuts, carving one more a fraction of that. The
/// result is the same, as the cuts a chip or piece drops from the shape no longer touch it.
#[derive(Component, Clone)]
pub struct RockMesh {
    source: AsteroidSource,
    /// In source space, at the source's height. Shared, so a clone is cheap.
    carved: Arc<TriMesh>,
    cuts: Vec<Cut>,
    /// The carved mesh in the asteroid's local frame, squashed to its height.
    vertices: Vec<Vec3>,
    /// Counter-clockwise (outward facing) triangles.
    triangles: Vec<[u32; 3]>,
    /// The cuts as local-frame lines (point, normal), to tell cut faces apart.
    local_cuts: Vec<(Vec2, Vec2)>,
    /// Where the uncut source mesh crosses the plane, in source space. The cuts are
    /// vertical, so the carved mesh's section is this one cut by them: built that way, it
    /// doesn't depend on whether the mesh was carved at once or chip by chip, nor on the
    /// cracks repeated splits can leave in it.
    source_section: Option<CrossSection>,
    /// Where the local origin lies in source space.
    source_offset: Vec2,
}

impl RockMesh {
    /// Carves `shape`, starting from `previous` (the same rock before its latest chips, or a
    /// rock it was cut from, see [`RockMesh::contains`]) if given. `None` if the source mesh is missing (unknown model id) or the cuts left
    /// nothing (rounding); callers fall back to a prism.
    pub fn new(
        shape: &AsteroidShape,
        models: &AsteroidModels,
        previous: Option<&RockMesh>,
    ) -> Option<Self> {
        let (carved, source_section) = match previous {
            Some(previous) => {
                let new_cuts: Vec<Cut> = shape
                    .cuts
                    .iter()
                    .filter(|cut| !previous.cuts.contains(cut))
                    .copied()
                    .collect();
                (
                    carve(TriMesh::clone(&previous.carved), &new_cuts)?,
                    previous.source_section.clone(),
                )
            }
            None => {
                let source = source_trimesh(&shape.source, models)?;
                let section = CrossSection::of_mesh(source.vertices(), source.indices());
                (carve(source, &shape.cuts)?, section)
            }
        };
        let vertical_scale = shape.height / shape.source.height(models)?;
        let scale = Vec3::new(1.0, 1.0, vertical_scale);
        let offset = shape.source_offset.extend(0.0);
        Some(Self {
            vertices: carved
                .vertices()
                .iter()
                .map(|&vertex| (vertex - offset) * scale)
                .collect(),
            triangles: carved.indices().to_vec(),
            local_cuts: shape
                .cuts
                .iter()
                .map(|cut| (cut.point - shape.source_offset, cut.normal))
                .collect(),
            source: shape.source.clone(),
            carved: Arc::new(carved),
            cuts: shape.cuts.clone(),
            source_section,
            source_offset: shape.source_offset,
        })
    }

    /// Whether `piece` lies inside this rock, so that its mesh can be carved from this one.
    pub(crate) fn contains(&self, piece: &AsteroidShape) -> bool {
        self.source == piece.source
            && self.cuts.iter().all(|cut| {
                piece.vertices.iter().all(|&corner| {
                    (corner + piece.source_offset - cut.point).dot(cut.normal) > -OUTLINE_TOLERANCE
                })
            })
    }

    /// How many cuts went into it.
    pub(crate) fn cut_count(&self) -> usize {
        self.cuts.len()
    }

    /// Where the rock crosses the plane, in its local frame, or `None` if it doesn't.
    pub fn cross_section(&self) -> Option<CrossSection> {
        let mut section = self
            .source_section
            .as_ref()?
            .translated(-self.source_offset);
        for &(point, normal) in &self.local_cuts {
            section = section.clipped(point, normal)?;
        }
        Some(section)
    }

    /// The part of the rock above the plane, which casts its star shadow.
    pub fn shadow_caster(&self) -> ShadowCaster {
        ShadowCaster::of_mesh(&self.vertices, &self.triangles)
    }

    /// Vertices in the asteroid's local frame.
    pub fn vertices(&self) -> &[Vec3] {
        &self.vertices
    }

    /// [`RockMesh::vertices`] where they lie in the uncut source, unsquashed: the same
    /// point of rock has the same source position in every fragment cut from it.
    pub fn source_vertices(&self) -> &[Vec3] {
        self.carved.vertices()
    }

    /// Counter-clockwise (outward facing) triangles, indexing [`RockMesh::vertices`].
    pub fn triangles(&self) -> &[[u32; 3]] {
        &self.triangles
    }

    /// Whether a triangle lies on one of the cuts, facing away from the kept side: freshly
    /// exposed rock rather than the source's surface.
    pub fn is_cut_face(&self, triangle: [u32; 3]) -> bool {
        let corners = triangle.map(|index| self.vertices[index as usize]);
        let normal = (corners[1] - corners[0])
            .cross(corners[2] - corners[0])
            .normalize_or_zero();
        self.local_cuts.iter().any(|&(point, cut_normal)| {
            let cut_normal = cut_normal.extend(0.0);
            normal.dot(cut_normal) < -0.99
                && corners
                    .iter()
                    .all(|corner| (corner - point.extend(0.0)).dot(cut_normal).abs() < 1e-3)
        })
    }

    /// The carved mesh in source space, at the source's height.
    #[cfg(test)]
    pub(crate) fn carved(&self) -> &TriMesh {
        &self.carved
    }
}

/// The uncut asteroid as a closed, outward-facing triangle mesh in source space.
fn source_trimesh(source: &AsteroidSource, models: &AsteroidModels) -> Option<TriMesh> {
    let (positions, triangles) = match *source {
        AsteroidSource::Procedural {
            family,
            seed,
            radius,
        } => procedural_rock(family, seed, radius),
        AsteroidSource::Model { model, scale } => {
            let model = models.get(model)?;
            (
                model.positions.iter().map(|&p| p * scale).collect(),
                model.triangles.clone(),
            )
        }
    };
    // Merging matters for glTF input, which splits vertices along normal/UV seams; the
    // split's cap triangulation needs the mesh to be closed.
    TriMesh::with_flags(
        positions,
        triangles,
        TriMeshFlags::ORIENTED | TriMeshFlags::MERGE_DUPLICATE_VERTICES,
    )
    .ok()
}

/// Keeps the positive side of every cut. Parry caps the cut face when the mesh is flagged
/// as oriented; split results come back without flags, so they are set again per cut.
fn carve(mut mesh: TriMesh, cuts: &[Cut]) -> Option<TriMesh> {
    for cut in cuts {
        let _ = mesh.set_flags(TriMeshFlags::ORIENTED);
        let normal = cut.normal.extend(0.0);
        let bias = normal.dot(cut.point.extend(0.0));
        match mesh.local_split(normal, bias, cut_epsilon(&mesh, normal, bias)) {
            SplitResult::Pair(_negative, positive) => mesh = positive,
            SplitResult::Positive => {}
            SplitResult::Negative => return None,
        }
    }
    Some(mesh)
}

/// The epsilon to split `mesh` with: [`PLANE_EPSILON`], widened to take in the vertices that
/// lie just outside it. Parry compares a vertex's distance to the plane with the epsilon,
/// and then again the distance along each edge the plane crosses. On a vertex barely outside,
/// rounding can make the two disagree, and parry panics.
fn cut_epsilon(mesh: &TriMesh, normal: Vec3, bias: f32) -> f32 {
    let mut epsilon = PLANE_EPSILON;
    // Parry's own formula, so a vertex the epsilon is widened to counts as on the plane.
    while let Some(farthest) = mesh
        .vertices()
        .iter()
        .map(|vertex| (vertex.dot(normal) - bias).abs())
        .filter(|&distance| distance > epsilon && distance <= epsilon + PLANE_EPSILON_MARGIN)
        .reduce(f32::max)
    {
        epsilon = farthest;
    }
    epsilon
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::asteroid::AsteroidFieldConfig;
    use crate::asteroid_model::AsteroidModel;
    use crate::geometry::{convex_hull, polygon_area};
    use crate::procedural_rock::{RockFamily, RockPlan};

    fn volume(mesh: &TriMesh) -> f32 {
        let vertices = mesh.vertices();
        mesh.indices()
            .iter()
            .map(|&[a, b, c]| {
                vertices[a as usize].dot(vertices[b as usize].cross(vertices[c as usize])) / 6.0
            })
            .sum()
    }

    fn footprint_area(mesh: &TriMesh) -> f32 {
        let points: Vec<Vec2> = mesh.vertices().iter().map(|v| v.truncate()).collect();
        polygon_area(&convex_hull(&points))
    }

    /// Every family, at the sizes of the field: closed, outward facing, and seen from above
    /// (as at the plane) exactly its outline, bays and all.
    #[test]
    fn every_family_is_a_closed_mesh_over_its_outline() {
        for family in RockFamily::ALL {
            for seed in 0..25 {
                for radius in [0.6, 2.0, 5.0, 12.0] {
                    let name = format!("{family:?} {seed} of radius {radius}");
                    let (positions, triangles) = procedural_rock(family, seed, radius);
                    assert!(positions.len() <= 1500, "{name}: {}", positions.len());
                    let plan = RockPlan::new(family, seed, radius);
                    // The parts of every triangle seen from above, bottom and top, add up
                    // to twice the outline only if none sticks out or folds over.
                    let seen: f32 = triangles
                        .iter()
                        .map(|&[a, b, c]| {
                            let corner = |index: u32| positions[index as usize].truncate();
                            (corner(b) - corner(a))
                                .perp_dot(corner(c) - corner(a))
                                .abs()
                                * 0.5
                        })
                        .sum();
                    let outline_area = polygon_area(&plan.outline);
                    assert!(
                        (seen - 2.0 * outline_area).abs() < 0.08 * outline_area,
                        "{name}: seen {seen}, outline {outline_area}"
                    );
                    let section = CrossSection::of_mesh(&positions, &triangles).unwrap();
                    assert!(
                        (section.area() - outline_area).abs() < 0.04 * outline_area,
                        "{name}: section {}, outline {outline_area}",
                        section.area()
                    );
                    let mesh = TriMesh::with_flags(
                        positions,
                        triangles,
                        TriMeshFlags::HALF_EDGE_TOPOLOGY | TriMeshFlags::ORIENTED,
                    )
                    .unwrap_or_else(|error| panic!("{name}: {error}"));
                    assert!(volume(&mesh) > 0.0, "{name}: faces outwards");
                }
            }
        }
    }

    /// Cut in two, every family's halves are closed and add up to the whole.
    #[test]
    fn halves_of_every_family_add_up() {
        let models = AsteroidModels::default();
        for family in RockFamily::ALL {
            for seed in 0..8 {
                let rock = AsteroidShape::procedural(family, seed, 6.0);
                let half = |side: f32| {
                    let cut = Cut {
                        point: Vec2::new(0.4, 0.1),
                        normal: Vec2::from_angle(seed as f32) * side,
                    };
                    let source = source_trimesh(&rock.source, &models).unwrap();
                    volume(&carve(source, &[cut]).unwrap())
                };
                let whole = volume(&source_trimesh(&rock.source, &models).unwrap());
                assert!(
                    (half(1.0) + half(-1.0) - whole).abs() < 0.01 * whole,
                    "{family:?} {seed}: {} and {} of {whole}",
                    half(1.0),
                    half(-1.0)
                );
            }
        }
    }

    /// Parry panics if a vertex lies so close outside its epsilon of the plane that rounding
    /// decides whether an edge along the cut's normal crosses it.
    #[test]
    fn cuts_that_barely_miss_a_vertex_carve() {
        let models = AsteroidModels::default();
        for family in RockFamily::ALL {
            let rock = AsteroidShape::procedural(family, 3, 12.0);
            let source = source_trimesh(&rock.source, &models).unwrap();
            let whole = volume(&source);
            let flat_edges = source
                .indices()
                .iter()
                .flat_map(|&[a, b, c]| [[a, b], [b, c], [c, a]])
                .map(|edge| edge.map(|index| source.vertices()[index as usize]))
                .filter(|[start, end]| {
                    let edge = end - start;
                    edge.z.abs() < 0.1 * edge.length()
                });
            for (index, [start, end]) in flat_edges.step_by(5).take(60).enumerate() {
                let normal = (end - start).truncate().normalize();
                let distance = PLANE_EPSILON + (index % 20) as f32 * 1e-7;
                let half = |side: f32| {
                    let cut = Cut {
                        point: end.truncate() - normal * distance,
                        normal: normal * side,
                    };
                    carve(source.clone(), &[cut]).map_or(0.0, |half| volume(&half))
                };
                let halves = half(1.0) + half(-1.0);
                assert!(
                    (halves - whole).abs() < 0.01 * whole,
                    "{family:?}, cut {index}: {halves} of {whole}"
                );
            }
        }
    }

    #[test]
    fn only_twins_and_bitten_rocks_are_concave() {
        for family in RockFamily::ALL {
            for seed in 0..25 {
                let outline = RockPlan::new(family, seed, 5.0).outline;
                let filled = polygon_area(&convex_hull(&outline));
                let bays = 1.0 - polygon_area(&outline) / filled;
                match family {
                    RockFamily::Twin | RockFamily::Bitten => {
                        assert!(bays > 0.07, "{family:?} {seed}: {bays}")
                    }
                    RockFamily::Boulder
                    | RockFamily::Splinter
                    | RockFamily::Slab
                    | RockFamily::Block => assert!(bays < 1e-3, "{family:?} {seed}: {bays}"),
                }
            }
        }
    }

    /// Shot at from all round, every family wears down to a rock in one piece whose mesh
    /// matches its outline.
    #[test]
    fn every_family_wears_down_in_one_piece() {
        let models = AsteroidModels::default();
        for family in RockFamily::ALL {
            for seed in 0..4 {
                let whole = AsteroidShape::procedural(family, seed, 12.0);
                let shape = worn_rock_of(family, seed, 60);
                assert!(shape.area() < 0.95 * whole.area(), "{family:?} {seed}");
                assert!(shape.cuts.len() < 40, "{family:?}: {}", shape.cuts.len());
                let mesh = RockMesh::new(&shape, &models, None).unwrap();
                let section = mesh.cross_section().unwrap();
                assert_eq!(section.island_hulls().len(), 1, "{family:?} {seed}");
                let footprint: Vec<Vec2> = mesh.vertices().iter().map(|v| v.truncate()).collect();
                let hull = polygon_area(&convex_hull(&footprint));
                assert!(
                    (hull - shape.area()).abs() < 0.02 * shape.area(),
                    "{family:?} {seed}: mesh {hull}, outline {}",
                    shape.area()
                );
            }
        }
    }

    #[test]
    fn repeated_cuts_stay_closed_and_match_the_sim_outline() {
        let models = AsteroidModels::default();
        let shape = AsteroidShape::procedural(RockFamily::Boulder, 11, 5.0);
        let cut = |shape: &AsteroidShape, point, normal| {
            shape.cut(&models, point, normal).swap_remove(0).shape
        };
        let first = cut(&shape, Vec2::new(0.3, 0.0), Vec2::new(1.0, 0.4));
        let second = cut(&first, Vec2::new(0.0, 0.5), Vec2::new(-0.3, 1.0));

        let source = source_trimesh(&second.source, &models).unwrap();
        let source_volume = volume(&source);
        let carved = carve(source, &second.cuts).unwrap();
        let carved_volume = volume(&carved);
        assert!(carved_volume > 0.0 && carved_volume < source_volume);
        // Capped pieces are closed, so their volume is well defined: the complementary
        // piece of the last cut must add up to the parent.
        let parent = carve(source_trimesh(&first.source, &models).unwrap(), &first.cuts).unwrap();
        let mut flipped = second.cuts.clone();
        let last = flipped.last_mut().unwrap();
        last.normal = -last.normal;
        let other = carve(source_trimesh(&first.source, &models).unwrap(), &flipped).unwrap();
        assert!((volume(&parent) - carved_volume - volume(&other)).abs() < 1e-2 * volume(&parent));

        assert!((footprint_area(&carved) - second.area()).abs() < 1e-2 * second.area());
    }

    #[test]
    fn thin_fragment_mesh_is_squashed_to_its_height() {
        let shape = AsteroidShape::procedural(RockFamily::Boulder, 11, 6.0);
        let edge = shape.vertices.iter().map(|v| v.x).fold(f32::MIN, f32::max);
        let models = AsteroidModels::default();
        let sliver = shape
            .cut(&models, Vec2::new(edge - 0.8, 0.0), Vec2::X)
            .swap_remove(0)
            .shape;
        let mesh = RockMesh::new(&sliver, &models, None).unwrap();
        let top = mesh.vertices().iter().map(|p| p.z).fold(f32::MIN, f32::max);
        assert!(
            top <= sliver.height * 0.5 * 1.3,
            "top {top} for height {}",
            sliver.height
        );
        assert!(sliver.height < shape.height * 0.5);
    }

    /// A big rock chipped all around, the way gun hits wear it down.
    pub(crate) fn worn_rock(hits: usize) -> AsteroidShape {
        worn_rock_of(RockFamily::Boulder, 5, hits)
    }

    fn worn_rock_of(family: RockFamily, seed: u64, hits: usize) -> AsteroidShape {
        let rock = AsteroidShape::procedural(family, seed, 12.0);
        wear_down(rock, hits, &AsteroidModels::default(), |_| {})
    }

    /// Chips `shape` all around, calling `chipped` with it after every chip.
    fn wear_down(
        mut shape: AsteroidShape,
        hits: usize,
        models: &AsteroidModels,
        mut chipped: impl FnMut(&AsteroidShape),
    ) -> AsteroidShape {
        let config = AsteroidFieldConfig::default();
        for hit in 0..hits {
            let direction = Vec2::from_angle(hit as f32 * 2.4);
            let damage = if hit % 5 == 0 { 120.0 } else { 10.0 };
            let Some((point, normal)) = config.chip_line(&shape, direction * 20.0, damage) else {
                continue;
            };
            if let Some(chip) = shape.chip(models, point, normal) {
                shape = chip.rest;
                chipped(&shape);
            }
        }
        shape
    }

    #[test]
    fn worn_rock_mesh_matches_the_sim_outline() {
        let shape = worn_rock(80);
        let mesh = RockMesh::new(&shape, &AsteroidModels::default(), None).unwrap();
        let footprint: Vec<Vec2> = mesh.vertices().iter().map(|v| v.truncate()).collect();
        let hull = convex_hull(&footprint);
        assert!((polygon_area(&hull) - shape.area()).abs() < 1e-2 * shape.area());
    }

    #[test]
    fn carving_one_chip_at_a_time_matches_carving_from_scratch() {
        let models = AsteroidModels::default();
        let before = worn_rock(30);
        let after = worn_rock(31);
        assert_ne!(before.cuts, after.cuts);
        let previous = RockMesh::new(&before, &models, None).unwrap();
        let incremental = RockMesh::new(&after, &models, Some(&previous)).unwrap();
        let scratch = RockMesh::new(&after, &models, None).unwrap();
        assert!(
            (volume(incremental.carved()) - volume(scratch.carved())).abs()
                < 1e-3 * volume(scratch.carved())
        );
    }

    /// Pieces carved from the mesh of the rock they broke off, itself carved chip by chip,
    /// are the same as carved from scratch, though they dropped many of its cuts.
    #[test]
    fn pieces_carved_from_their_rock_match_carving_from_scratch() {
        let models = bundled_models();
        let mut rocks: Vec<AsteroidShape> = RockFamily::ALL
            .into_iter()
            .flat_map(|family| (0..3).map(move |seed| (family, seed)))
            .map(|(family, seed)| AsteroidShape::procedural(family, seed, 8.0))
            .collect();
        let id = models.ids().next().unwrap();
        rocks.push(AsteroidShape::model(id, models.get(id).unwrap(), 5.0));

        let mut dropped_cuts = 0;
        for (index, rock) in rocks.into_iter().enumerate() {
            let mut mesh = RockMesh::new(&rock, &models, None).unwrap();
            let worn = wear_down(rock, 25, &models, |shape| {
                mesh = RockMesh::new(shape, &models, Some(&mesh)).unwrap();
            });
            let name = format!("{:?}", worn.source);
            let normal = Vec2::from_angle(index as f32);
            // Broken in two, and the halves again.
            let halves = halves(&worn, &models, normal);
            for half in &halves {
                assert!(mesh.contains(half), "{name}");
                let half_mesh = RockMesh::new(half, &models, Some(&mesh)).unwrap();
                for other in halves.iter().filter(|&other| other != half) {
                    assert!(!half_mesh.contains(other), "{name}");
                }
                dropped_cuts += worn
                    .cuts
                    .iter()
                    .filter(|cut| !half.cuts.contains(cut))
                    .count();
                assert_same_rock(half, &half_mesh, &models, &name);
                for quarter in self::halves(half, &models, normal.perp()) {
                    assert!(half_mesh.contains(&quarter), "{name}");
                    let quarter_mesh = RockMesh::new(&quarter, &models, Some(&half_mesh)).unwrap();
                    assert_same_rock(&quarter, &quarter_mesh, &models, &name);
                }
            }
        }
        assert!(dropped_cuts > 0);
    }

    /// The slices the sim plays on have to be equal to the bit, on whatever side they were built.
    fn assert_same_rock(
        shape: &AsteroidShape,
        mesh: &RockMesh,
        models: &AsteroidModels,
        name: &str,
    ) {
        let scratch = RockMesh::new(shape, models, None).unwrap();
        assert_eq!(mesh.cross_section(), scratch.cross_section(), "{name}");
        let (carved, expected) = (volume(mesh.carved()), volume(scratch.carved()));
        assert!(
            (carved - expected).abs() < 2e-3 * expected,
            "{name}: volume {carved}, from scratch {expected}"
        );
        let bounds = |mesh: &RockMesh| {
            mesh.vertices().iter().fold(
                (Vec3::INFINITY, Vec3::NEG_INFINITY),
                |(low, high), &vertex| (low.min(vertex), high.max(vertex)),
            )
        };
        let (low, high) = bounds(mesh);
        let (expected_low, expected_high) = bounds(&scratch);
        assert!(
            low.abs_diff_eq(expected_low, 1e-2) && high.abs_diff_eq(expected_high, 1e-2),
            "{name}: {low} to {high}, from scratch {expected_low} to {expected_high}"
        );
    }

    /// Rebuild cost of a worn rock's mesh: `cargo test --workspace rebuild_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing, run by hand"]
    fn rebuild_cost_with_many_chips() {
        for family in RockFamily::ALL {
            println!("{family:?}");
            rebuild_cost(family);
        }
    }

    fn rebuild_cost(family: RockFamily) {
        let models = AsteroidModels::default();
        let config = AsteroidFieldConfig::default();
        for hits in [0, 20, 80, 200] {
            let shape = worn_rock_of(family, 5, hits);
            let runs = 20;
            let start = std::time::Instant::now();
            for _ in 0..runs {
                std::hint::black_box(RockMesh::new(&shape, &models, None));
            }
            let scratch = start.elapsed() / runs;
            let previous = RockMesh::new(
                &worn_rock_of(family, 5, hits.saturating_sub(1)),
                &models,
                None,
            )
            .unwrap();
            let start = std::time::Instant::now();
            for _ in 0..runs {
                std::hint::black_box(RockMesh::new(&shape, &models, Some(&previous)));
            }
            let incremental = start.elapsed() / runs;
            let hit = Vec2::X * 20.0;
            let start = std::time::Instant::now();
            for _ in 0..runs {
                if let Some((point, normal)) = config.chip_line(&shape, hit, 10.0) {
                    std::hint::black_box(shape.chip(&models, point, normal));
                }
            }
            let cutting = start.elapsed() / runs;
            println!(
                "{hits} hits: {} source vertices, {} cuts, {} outline vertices, {scratch:?} from scratch, {incremental:?} for the last chip, {cutting:?} to work out a chip",
                procedural_rock(family, 5, 12.0).0.len(),
                shape.cuts.len(),
                shape.vertices.len()
            );
        }
    }

    /// Cost of the pieces' meshes when a worn rock breaks in two, for all pieces together:
    /// `cargo test --workspace break_up_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing, run by hand"]
    fn break_up_cost_with_many_chips() {
        let models = AsteroidModels::default();
        for family in RockFamily::ALL {
            for hits in [0, 20, 80, 200] {
                let parent = worn_rock_of(family, 5, hits);
                let parent_mesh = RockMesh::new(&parent, &models, None).unwrap();
                let pieces = halves(&parent, &models, Vec2::from_angle(0.7));
                let time = |previous: Option<&RockMesh>| {
                    // The fastest run, as other programs only ever slow one down.
                    (0..20)
                        .map(|_| {
                            let start = std::time::Instant::now();
                            for piece in &pieces {
                                std::hint::black_box(RockMesh::new(piece, &models, previous));
                            }
                            start.elapsed()
                        })
                        .min()
                        .unwrap()
                };
                println!(
                    "{family:?}, {hits} hits: {} cuts, pieces with {:?}: {:?} from scratch, {:?} from the parent's mesh",
                    parent.cuts.len(),
                    pieces
                        .iter()
                        .map(|piece| piece.cuts.len())
                        .collect::<Vec<_>>(),
                    time(None),
                    time(Some(&parent_mesh)),
                );
            }
        }
    }

    /// All pieces of a rock broken in two through its centroid.
    fn halves(rock: &AsteroidShape, models: &AsteroidModels, normal: Vec2) -> Vec<AsteroidShape> {
        [normal, -normal]
            .into_iter()
            .flat_map(|side| rock.cut(models, rock.centroid(), side))
            .map(|piece| piece.shape)
            .collect()
    }

    /// The models the client ships with.
    pub(crate) fn bundled_models() -> AsteroidModels {
        let file = include_bytes!("../../kyper_client/assets/asteroids/kidney.glb");
        let mut models = AsteroidModels::default();
        models.add(AsteroidModel::from_gltf("kidney", file).unwrap());
        models
    }

    #[test]
    fn bundled_model_loads_and_cuts() {
        let models = bundled_models();
        let id = models.ids().next().expect("a bundled model");
        let shape = AsteroidShape::model(id, models.get(id).unwrap(), 6.0);
        let fragment = shape
            .cut(&models, Vec2::new(0.5, 0.0), Vec2::X)
            .swap_remove(0)
            .shape;

        let source = source_trimesh(&fragment.source, &models).unwrap();
        let source_volume = volume(&source);
        assert!(
            source_volume > 0.0,
            "model is outward facing after the Y-up to Z-up rotation"
        );
        let carved = carve(source, &fragment.cuts).unwrap();
        assert!(
            volume(&carved) > 0.0 && volume(&carved) < source_volume,
            "the cut is capped"
        );
    }
}
