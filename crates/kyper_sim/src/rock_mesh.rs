//! 3D asteroid meshes (PLAN §6.1, §7.4). Every fragment is rebuilt from its source
//! (procedural rock or custom model) by applying its cuts as vertical planes, so pieces
//! look like they came out of the rock they were cut from. The result is squashed
//! vertically to the fragment's height, so thin pieces come out low.
//!
//! The mesh is the truth: the client draws it, and the sim plays on its slices
//! ([`crate::slice`]). Server and clients build it from the replicated
//! [`AsteroidShape`], so they derive the same slices.

use std::f32::consts::{FRAC_PI_2, TAU};

use ::noise::{Fbm, MultiFractal, NoiseFn, Perlin};
use bevy::prelude::*;
use parry3d::query::SplitResult;
use parry3d::shape::{TriMesh, TriMeshFlags};
use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha8Rng;

use crate::asteroid::{AsteroidShape, AsteroidSource, Cut, procedural_outline};
use crate::asteroid_model::AsteroidModels;
use crate::slice::{CrossSection, ShadowCaster};

/// Distance below which a vertex counts as lying on a cut plane (m).
const PLANE_EPSILON: f32 = 1e-4;

/// The 3D mesh of an asteroid: its source mesh with its cuts applied. Kept on the entity
/// so a chip only needs its own cut: carving from scratch costs a few milliseconds once a
/// rock has a dozen cuts, carving one more a fraction of that. The result is the same, as
/// the cuts a chip drops from the shape no longer touch the rock.
#[derive(Component)]
pub struct RockMesh {
    /// In source space, at the source's height.
    carved: TriMesh,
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
    /// Carves `shape`, starting from `previous` (the same rock before its latest chips) if
    /// given. `None` if the source mesh is missing (unknown model id) or the cuts left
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
                    carve(previous.carved.clone(), &new_cuts)?,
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
            carved,
            cuts: shape.cuts.clone(),
            source_section,
            source_offset: shape.source_offset,
        })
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
        AsteroidSource::Procedural { seed, radius } => procedural_rock(seed, radius),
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
        match mesh.local_split(normal, bias, PLANE_EPSILON) {
            SplitResult::Pair(_negative, positive) => mesh = positive,
            SplitResult::Positive => {}
            SplitResult::Negative => return None,
        }
    }
    Some(mesh)
}

/// About how long (m) the edges of a procedural rock's triangles are: the icosahedron it
/// starts from is subdivided more the bigger the rock, so facets have straighter edges on
/// big rocks and small rocks stay cheap. Up to `ROCK_MAX_SUBDIVISIONS`.
const ROCK_EDGE_LENGTH: f32 = 0.8;
/// 10 (n + 1)² + 2 vertices, so about 1500 on the biggest rocks: their chips stay below
/// a millisecond to carve.
const ROCK_MAX_SUBDIVISIONS: usize = 11;
/// Latitude band (sine of the angle) around the equator that forms the rock's side: its
/// vertices sit on the outline, so the silhouette is the outline.
const ROCK_SIDE_BAND: f32 = 0.2;

/// A rock over the procedural outline: an icosphere stretched to the outline sideways and
/// to the rock's height vertically, swollen by a few broad lumps and sliced by facets. A
/// band around its equator lies on the outline, with a vertex on each corner, so seen from
/// above its silhouette is the outline; the lumps and facets above and below only ever
/// dent inwards.
///
/// The star sits only 7° above the plane, so every bump on a rock's top throws a shadow
/// several times its height: the shape keeps to a few broad swells and flat facets, and
/// the client draws the finer detail, which throws none.
fn procedural_rock(seed: u64, radius: f32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let outline = procedural_outline(seed, radius);
    let half_height = AsteroidShape::procedural_height(radius) * 0.5;
    let lumps = Fbm::<Perlin>::new(seed as u32).set_octaves(2);
    let mut rng = ChaCha8Rng::seed_from_u64(seed ^ FACET_SEED);
    let facets = [
        Facet::cap(&mut rng, radius, half_height),
        Facet::cap(&mut rng, radius, half_height),
    ];
    let blend = FACET_BLEND * half_height;
    // An icosahedron's edge spans about 1.1 radians, split into `subdivisions + 1`.
    let subdivisions =
        ((1.1 * radius / ROCK_EDGE_LENGTH).ceil() as usize).clamp(4, ROCK_MAX_SUBDIVISIONS + 1) - 1;
    let (directions, triangles) = unit_icosphere(subdivisions);

    let mut positions: Vec<Vec3> = directions
        .iter()
        .map(|&direction| {
            let across = direction.truncate();
            let latitude = direction.z.abs();
            // Full width throughout the side band, then narrowing like a sphere from its
            // equator, so the side turns into the top without a ledge.
            let band_angle = ROCK_SIDE_BAND.asin();
            let angle_above_band =
                (latitude.asin() - band_angle).max(0.0) / (FRAC_PI_2 - band_angle) * FRAC_PI_2;
            let width = angle_above_band.cos();
            // Lumps and facets fade in away from the side band, which stays on the outline.
            let lumpiness = smoothstep(ROCK_SIDE_BAND, ROCK_SIDE_BAND + 0.35, latitude);
            let lump = lumps.get((direction * 0.9).as_dvec3().to_array()) as f32;
            let dent = 1.0 - 0.12 * lumpiness * (lump * 0.5 + 0.5);
            let xy = match Dir2::new(across) {
                Ok(heading) => *heading * outline_reach(&outline, heading) * width * dent,
                Err(_) => Vec2::ZERO,
            };
            let swollen = latitude * half_height * (1.0 + 0.35 * lumpiness * lump);
            let cap = &facets[usize::from(direction.z < 0.0)];
            let faceted = smooth_min(
                cap.height_at(xy, radius, half_height, blend),
                swollen,
                blend,
            );
            let height =
                (swollen + (faceted - swollen) * lumpiness).max(latitude * half_height * 0.45);
            xy.extend(height.copysign(direction.z))
        })
        .collect();

    // The vertex on the side band nearest each corner moves onto it, so the silhouette's
    // corners are sharp instead of cut off between two vertices.
    let on_side: Vec<usize> = (0..directions.len())
        .filter(|&index| directions[index].z.abs() <= ROCK_SIDE_BAND)
        .collect();
    for &corner in &outline {
        let nearest = on_side.iter().copied().max_by(|&a, &b| {
            let alignment = |index: usize| {
                directions[index]
                    .truncate()
                    .normalize_or_zero()
                    .dot(corner.normalize_or_zero())
            };
            alignment(a).total_cmp(&alignment(b))
        });
        if let Some(index) = nearest {
            positions[index] = corner.extend(positions[index].z);
        }
    }
    (positions, triangles)
}

/// Salts a rock's seed for its facets, so they don't follow its outline's random numbers.
const FACET_SEED: u64 = 0x5eed_fac7;

/// How far (as a share of the half height) facets round off into each other and into the
/// cap: their meeting edges are broad bends rather than creases.
const FACET_BLEND: f32 = 0.35;
/// How much a facet bows out, as a share of the half height at the rock's radius: enough
/// that its shading varies across it (a dead flat face in shadow reads as flat shading),
/// too little to throw shadows of its own.
const FACET_BOW: f32 = 0.25;

/// Faces cut into a rock's top or bottom, like the cleavage faces of a broken stone:
/// gently bowed planes whose heights the cap may not rise above.
struct Facet {
    planes: Vec<FacetPlane>,
}

/// A plane over the rock's top: `level` high over its middle, falling by `slope` per
/// metre (a gradient in the plane).
struct FacetPlane {
    level: f32,
    slope: Vec2,
}

impl Facet {
    /// Four to seven tilted faces around the cap, each falling towards one side, and
    /// sometimes a flat table over the middle.
    fn cap(rng: &mut ChaCha8Rng, radius: f32, half_height: f32) -> Self {
        let count = rng.random_range(4..=7);
        let turn = rng.random_range(0.0..TAU);
        let mut planes: Vec<FacetPlane> = (0..count)
            .map(|index| {
                let angle =
                    turn + (index as f32 + rng.random_range(-0.3..0.3)) / count as f32 * TAU;
                // Through the cap's middle at `level`, down to `edge` of the height at
                // 0.9 of the radius on its side.
                let level = half_height * rng.random_range(0.85..1.1);
                let edge = half_height * rng.random_range(-0.1..0.5);
                FacetPlane {
                    level,
                    slope: Vec2::from_angle(angle) * (level - edge) / (0.9 * radius),
                }
            })
            .collect();
        if rng.random_bool(0.5) {
            planes.push(FacetPlane {
                level: half_height * rng.random_range(0.7..0.9),
                slope: Vec2::from_angle(rng.random_range(0.0..TAU)) * 0.04,
            });
        }
        Self { planes }
    }

    /// The highest the cap may rise over `xy`, the planes blended into each other over
    /// about `blend`.
    fn height_at(&self, xy: Vec2, radius: f32, half_height: f32, blend: f32) -> f32 {
        let bow = FACET_BOW * half_height * xy.length_squared() / (radius * radius);
        self.planes
            .iter()
            .map(|plane| plane.level - plane.slope.dot(xy) - bow)
            .fold(f32::INFINITY, |lowest, height| {
                smooth_min(lowest, height, blend)
            })
    }
}

/// Vertices on the unit sphere, poles on ±Z, and outward-facing triangles of a subdivided
/// icosahedron (the same one as Bevy's `Sphere::mesh().ico()`).
fn unit_icosphere(subdivisions: usize) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let sphere = hexasphere::shapes::IcoSphere::new(subdivisions, |_| ());
    // Hexasphere's poles are on ±Y; turning a quarter about X puts them on ±Z and keeps
    // the winding.
    let directions = sphere
        .raw_points()
        .iter()
        .map(|point| Vec3::new(point.x, -point.z, point.y).normalize())
        .collect();
    let mut indices = Vec::with_capacity(sphere.indices_per_main_triangle() * 20);
    for main_triangle in 0..20 {
        sphere.get_indices(main_triangle, &mut indices);
    }
    let triangles = indices.as_chunks::<3>().0.to_vec();
    (directions, triangles)
}

/// Distance from the origin to the convex `outline` (which contains it) along `heading`.
fn outline_reach(outline: &[Vec2], heading: Dir2) -> f32 {
    (0..outline.len())
        .filter_map(|i| {
            let (a, b) = (outline[i], outline[(i + 1) % outline.len()]);
            let edge = b - a;
            let denominator = heading.perp_dot(edge);
            if denominator.abs() < 1e-9 {
                return None;
            }
            // Solve heading * reach = a + edge * along.
            let reach = a.perp_dot(edge) / denominator;
            let along = a.perp_dot(*heading) / denominator;
            (reach > 0.0 && (-1e-4..=1.0 + 1e-4).contains(&along)).then_some(reach)
        })
        .min_by(f32::total_cmp)
        .unwrap_or(0.0)
}

/// The lower of `a` and `b`, rounded off where they are within `blend` of each other (the
/// polynomial smooth minimum); never above either.
fn smooth_min(a: f32, b: f32, blend: f32) -> f32 {
    if blend <= 0.0 || !a.is_finite() || !b.is_finite() {
        return a.min(b);
    }
    let overlap = (blend - (a - b).abs()).max(0.0) / blend;
    a.min(b) - overlap * overlap * blend * 0.25
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::asteroid::AsteroidFieldConfig;
    use crate::geometry::{convex_hull, polygon_area};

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

    #[test]
    fn procedural_rock_is_closed_and_outward_facing() {
        let (positions, triangles) = procedural_rock(3, 4.0);
        let mesh = TriMesh::with_flags(
            positions,
            triangles,
            TriMeshFlags::HALF_EDGE_TOPOLOGY | TriMeshFlags::ORIENTED,
        )
        .unwrap();
        assert!(
            volume(&mesh) > 0.0,
            "positive volume means outward-facing triangles"
        );
        let outline_area = polygon_area(&procedural_outline(3, 4.0));
        assert!(
            (footprint_area(&mesh) - outline_area).abs() < 1e-3,
            "silhouette matches the sim outline"
        );
    }

    #[test]
    fn repeated_cuts_stay_closed_and_match_the_sim_outline() {
        let models = AsteroidModels::default();
        let shape = AsteroidShape::procedural(11, 5.0);
        let (first, _) = shape
            .cut(Vec2::new(0.3, 0.0), Vec2::new(1.0, 0.4).normalize())
            .unwrap();
        let (second, _) = first
            .cut(Vec2::new(0.0, 0.5), Vec2::new(-0.3, 1.0).normalize())
            .unwrap();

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
        let shape = AsteroidShape::procedural(11, 6.0);
        let edge = shape.vertices.iter().map(|v| v.x).fold(f32::MIN, f32::max);
        let (sliver, _) = shape.cut(Vec2::new(edge - 0.8, 0.0), Vec2::X).unwrap();
        let mesh = RockMesh::new(&sliver, &AsteroidModels::default(), None).unwrap();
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
        let config = AsteroidFieldConfig::default();
        let mut shape = AsteroidShape::procedural(5, 12.0);
        for hit in 0..hits {
            let direction = Vec2::from_angle(hit as f32 * 2.4);
            let damage = if hit % 5 == 0 { 120.0 } else { 10.0 };
            let Some((point, normal)) = config.chip_line(&shape, direction * 20.0, damage) else {
                continue;
            };
            if let Some(chipped) = shape.chip(point, normal) {
                shape = chipped.rest;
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

    /// Rebuild cost of a worn rock's mesh: `cargo test --workspace rebuild_cost -- --ignored --nocapture`.
    #[test]
    #[ignore = "timing, run by hand"]
    fn rebuild_cost_with_many_chips() {
        let models = AsteroidModels::default();
        for hits in [0, 20, 80, 200] {
            let shape = worn_rock(hits);
            let runs = 20;
            let start = std::time::Instant::now();
            for _ in 0..runs {
                std::hint::black_box(RockMesh::new(&shape, &models, None));
            }
            let scratch = start.elapsed() / runs;
            let previous =
                RockMesh::new(&worn_rock(hits.saturating_sub(1)), &models, None).unwrap();
            let start = std::time::Instant::now();
            for _ in 0..runs {
                std::hint::black_box(RockMesh::new(&shape, &models, Some(&previous)));
            }
            let incremental = start.elapsed() / runs;
            println!(
                "{hits} hits: {} cuts, {} outline vertices, {scratch:?} from scratch, {incremental:?} for the last chip",
                shape.cuts.len(),
                shape.vertices.len()
            );
        }
    }

    /// The models the client ships with.
    pub(crate) fn bundled_models() -> AsteroidModels {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../kyper_client/assets/asteroids");
        AsteroidModels::load_dir(&dir)
    }

    #[test]
    fn bundled_model_loads_and_cuts() {
        let models = bundled_models();
        let id = models.ids().next().expect("a bundled model");
        let shape = AsteroidShape::model(id, models.get(id).unwrap(), 6.0);
        let (fragment, _) = shape.cut(Vec2::new(0.5, 0.0), Vec2::X).unwrap();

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
