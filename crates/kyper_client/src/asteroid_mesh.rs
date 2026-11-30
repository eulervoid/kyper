//! 3D asteroid meshes. Every fragment is rebuilt from its source (procedural rock or custom
//! model) by applying its cuts as vertical planes, so pieces look like they came out of the
//! rock they were cut from. The result is squashed vertically to the fragment's height, so
//! thin pieces come out low like the sim's shadows. The top-down footprint matches the sim
//! outline (exactly for convex meshes, within the outline for concave ones).

use std::f32::consts::FRAC_PI_2;

use bevy::{asset::RenderAssetUsages, mesh::PrimitiveTopology, prelude::*};
use kyper_sim::asteroid::procedural_outline;
use kyper_sim::prelude::*;
use noise::{Fbm, NoiseFn, Perlin};
use parry3d::query::SplitResult;
use parry3d::shape::{TriMesh, TriMeshFlags};

/// Rock surface; the colour of the shared asteroid material.
pub const SURFACE_COLOR: Color = Color::srgb(0.45, 0.42, 0.4);
/// Freshly exposed rock on cut faces.
const INTERIOR_COLOR: Color = Color::srgb(0.62, 0.56, 0.5);

/// Distance below which a vertex counts as lying on a cut plane (m).
const PLANE_EPSILON: f32 = 1e-4;

/// Render mesh for an asteroid, in its local frame, carved from scratch. `None` if the
/// source mesh is missing (unknown model id) or the cuts left nothing (rounding).
#[cfg(test)]
fn fragment_mesh(shape: &AsteroidShape, models: &AsteroidModels) -> Option<Mesh> {
    CarvedRock::new(shape, models, None)?.render_mesh(shape, models)
}

/// The source mesh of an asteroid with its cuts applied, kept on the entity so a chip only
/// needs its own cut: carving from scratch costs a few milliseconds once a rock has a
/// dozen cuts, carving one more a fraction of that. The result is the same, as the cuts
/// a chip drops from the shape no longer touch the rock.
#[derive(Component)]
pub struct CarvedRock {
    mesh: TriMesh,
    cuts: Vec<Cut>,
}

impl CarvedRock {
    /// Carves `shape`, starting from `previous` (the same rock before its latest chips) if
    /// given. `None` if the source mesh is missing (unknown model id) or the cuts left
    /// nothing (rounding); callers fall back to a prism.
    pub fn new(
        shape: &AsteroidShape,
        models: &AsteroidModels,
        previous: Option<&CarvedRock>,
    ) -> Option<Self> {
        let mesh = match previous {
            Some(previous) => {
                let new_cuts: Vec<Cut> = shape
                    .cuts
                    .iter()
                    .filter(|cut| !previous.cuts.contains(cut))
                    .copied()
                    .collect();
                carve(previous.mesh.clone(), &new_cuts)?
            }
            None => carve(source_trimesh(&shape.source, models)?, &shape.cuts)?,
        };
        Some(Self {
            mesh,
            cuts: shape.cuts.clone(),
        })
    }

    pub fn render_mesh(&self, shape: &AsteroidShape, models: &AsteroidModels) -> Option<Mesh> {
        let vertical_scale = shape.height / shape.source.height(models)?;
        Some(render_mesh(&self.mesh, shape, vertical_scale))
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

/// Mesh shifted into the fragment's local frame and scaled vertically by `vertical_scale`,
/// which leaves the footprint and the vertical cut planes alone. The rock surface is smooth-shaded; cut
/// faces stay flat, so the cut edges read as sharp breaks. Vertex colours tint the
/// material: white on the surface, lighter on cut faces so they read as interior rock.
fn render_mesh(mesh: &TriMesh, shape: &AsteroidShape, vertical_scale: f32) -> Mesh {
    let scale = Vec3::new(1.0, 1.0, vertical_scale);
    let vertices: Vec<Vec3> = mesh
        .vertices()
        .iter()
        .map(|&vertex| vertex * scale)
        .collect();
    let face_normal =
        |corners: &[Vec3; 3]| (corners[1] - corners[0]).cross(corners[2] - corners[0]);
    let faces: Vec<([Vec3; 3], [u32; 3], bool)> = mesh
        .indices()
        .iter()
        .map(|&indices| {
            let corners = indices.map(|index| vertices[index as usize]);
            let is_cut = is_cut_face(
                &corners,
                face_normal(&corners).normalize_or_zero(),
                &shape.cuts,
            );
            (corners, indices, is_cut)
        })
        .collect();

    // Area-weighted average of the adjacent surface faces (the cross product's length is
    // twice the area). Split vertices are shared between triangles, so indices suffice.
    let mut smooth_normals = vec![Vec3::ZERO; vertices.len()];
    for (corners, indices, is_cut) in &faces {
        if !is_cut {
            for index in indices {
                smooth_normals[*index as usize] += face_normal(corners);
            }
        }
    }

    let vertex_count = faces.len() * 3;
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(vertex_count);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(vertex_count);
    let mut colors: Vec<[f32; 4]> = Vec::with_capacity(vertex_count);
    let offset = shape.source_offset.extend(0.0);
    let interior_tint = (INTERIOR_COLOR.to_linear().to_vec3()
        / SURFACE_COLOR.to_linear().to_vec3())
    .extend(1.0)
    .to_array();

    for (corners, indices, is_cut) in &faces {
        let flat_normal = face_normal(corners).normalize_or_zero();
        let color = if *is_cut { interior_tint } else { [1.0; 4] };
        for (corner, index) in corners.iter().zip(indices) {
            let normal = if *is_cut {
                flat_normal
            } else {
                smooth_normals[*index as usize].normalize_or(flat_normal)
            };
            positions.push((*corner - offset).to_array());
            normals.push(normal.to_array());
            colors.push(color);
        }
    }

    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
}

/// A cap lies on a cut plane and faces away from the kept side.
fn is_cut_face(corners: &[Vec3; 3], normal: Vec3, cuts: &[Cut]) -> bool {
    cuts.iter().any(|cut| {
        let cut_normal = cut.normal.extend(0.0);
        let bias = cut_normal.dot(cut.point.extend(0.0));
        normal.dot(cut_normal) < -0.99
            && corners
                .iter()
                .all(|corner| (corner.dot(cut_normal) - bias).abs() < 1e-3)
    })
}

/// Subdivisions of the icosahedron a procedural rock starts from: 10 (n + 1)² + 2
/// vertices, so about 1000 here.
const ROCK_SUBDIVISIONS: u32 = 9;
/// Latitude band (sine of the angle) around the equator that forms the rock's side: its
/// vertices sit on the outline, so the silhouette is the outline.
const ROCK_SIDE_BAND: f32 = 0.2;

/// A lumpy, pebble-shaped rock over the procedural outline: an icosphere stretched to the
/// outline sideways and to the rock's height vertically, then roughened with noise. A
/// band around its equator lies on the outline, with a vertex on each corner, so seen from
/// above its silhouette is the outline; the lumps above and below only ever dent inwards.
fn procedural_rock(seed: u64, radius: f32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let outline = procedural_outline(seed, radius);
    // Must match the sim, which casts shadows from this height.
    let half_height = AsteroidShape::procedural_height(radius) * 0.5;
    let noise = Fbm::<Perlin>::new(seed as u32);
    let (directions, triangles) = unit_icosphere(ROCK_SUBDIVISIONS);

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
            // Lumps fade in away from the side band, which stays on the outline.
            let lumpiness = smoothstep(ROCK_SIDE_BAND, ROCK_SIDE_BAND + 0.35, latitude);
            let bump = noise.get((direction * 2.2).as_dvec3().to_array()) as f32;
            let dent = 1.0 - 0.18 * lumpiness * (bump * 0.5 + 0.5);
            let xy = match Dir2::new(across) {
                Ok(heading) => *heading * outline_reach(&outline, heading) * width * dent,
                Err(_) => Vec2::ZERO,
            };
            let height = (latitude * half_height * (1.0 + 0.3 * lumpiness * bump))
                .max(latitude * half_height * 0.5);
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

/// Vertices on the unit sphere, poles on ±Z, and outward-facing triangles of a subdivided
/// icosahedron.
fn unit_icosphere(subdivisions: u32) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let mesh = Sphere::new(1.0)
        .mesh()
        .ico(subdivisions)
        .expect("few enough subdivisions");
    let Some(bevy::mesh::VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        unreachable!("an icosphere has positions")
    };
    // Bevy's poles are on ±Y; turning a quarter about X puts them on ±Z and keeps the winding.
    let directions = positions
        .iter()
        .map(|&[x, y, z]| Vec3::new(x, -z, y).normalize())
        .collect();
    let indices: Vec<u32> = mesh
        .indices()
        .expect("an icosphere is indexed")
        .iter()
        .map(|index| index as u32)
        .collect();
    let triangles = indices
        .chunks_exact(3)
        .map(|triangle| [triangle[0], triangle[1], triangle[2]])
        .collect();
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

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use kyper_sim::geometry::polygon_area;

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
        polygon_area(&kyper_sim::geometry::convex_hull(&points))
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
        let shape = AsteroidShape::procedural(11, 5.0);
        let (first, _) = shape
            .cut(Vec2::new(0.3, 0.0), Vec2::new(1.0, 0.4).normalize())
            .unwrap();
        let (second, _) = first
            .cut(Vec2::new(0.0, 0.5), Vec2::new(-0.3, 1.0).normalize())
            .unwrap();

        let source = source_trimesh(&second.source, &AsteroidModels::default()).unwrap();
        let source_volume = volume(&source);
        let carved = carve(source, &second.cuts).unwrap();
        let carved_volume = volume(&carved);
        assert!(carved_volume > 0.0 && carved_volume < source_volume);
        // Capped pieces are closed, so their volume is well defined: the complementary
        // piece of the last cut must add up to the parent.
        let parent = carve(
            source_trimesh(&first.source, &AsteroidModels::default()).unwrap(),
            &first.cuts,
        )
        .unwrap();
        let mut flipped = second.cuts.clone();
        let last = flipped.last_mut().unwrap();
        last.normal = -last.normal;
        let other = carve(
            source_trimesh(&first.source, &AsteroidModels::default()).unwrap(),
            &flipped,
        )
        .unwrap();
        assert!((volume(&parent) - carved_volume - volume(&other)).abs() < 1e-2 * volume(&parent));

        assert!((footprint_area(&carved) - second.area()).abs() < 1e-2 * second.area());
    }

    #[test]
    fn thin_fragment_mesh_is_squashed_to_its_height() {
        let shape = AsteroidShape::procedural(11, 6.0);
        let edge = shape.vertices.iter().map(|v| v.x).fold(f32::MIN, f32::max);
        let (sliver, _) = shape.cut(Vec2::new(edge - 0.8, 0.0), Vec2::X).unwrap();
        let mesh = fragment_mesh(&sliver, &AsteroidModels::default()).unwrap();
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(positions)) =
            mesh.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("positions")
        };
        let top = positions.iter().map(|p| p[2]).fold(f32::MIN, f32::max);
        assert!(
            top <= sliver.height * 0.5 * 1.3,
            "top {top} for height {}",
            sliver.height
        );
        assert!(sliver.height < shape.height * 0.5);
    }

    /// A big rock chipped all around, the way gun hits wear it down.
    fn worn_rock(hits: usize) -> AsteroidShape {
        let config = kyper_sim::asteroid::AsteroidFieldConfig::default();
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
        let carved = carve(
            source_trimesh(&shape.source, &AsteroidModels::default()).unwrap(),
            &shape.cuts,
        )
        .unwrap();
        let footprint: Vec<Vec2> = carved
            .vertices()
            .iter()
            .map(|v| v.truncate() - shape.source_offset)
            .collect();
        let hull = kyper_sim::geometry::convex_hull(&footprint);
        assert!((polygon_area(&hull) - shape.area()).abs() < 1e-2 * shape.area());
        assert!(fragment_mesh(&shape, &AsteroidModels::default()).is_some());
    }

    #[test]
    fn carving_one_chip_at_a_time_matches_carving_from_scratch() {
        let models = AsteroidModels::default();
        let before = worn_rock(30);
        let after = worn_rock(31);
        assert_ne!(before.cuts, after.cuts);
        let previous = CarvedRock::new(&before, &models, None).unwrap();
        let incremental = CarvedRock::new(&after, &models, Some(&previous)).unwrap();
        let scratch = CarvedRock::new(&after, &models, None).unwrap();
        assert!(
            (volume(&incremental.mesh) - volume(&scratch.mesh)).abs()
                < 1e-3 * volume(&scratch.mesh)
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
                std::hint::black_box(fragment_mesh(&shape, &models));
            }
            let scratch = start.elapsed() / runs;
            let previous =
                CarvedRock::new(&worn_rock(hits.saturating_sub(1)), &models, None).unwrap();
            let start = std::time::Instant::now();
            for _ in 0..runs {
                let carved = CarvedRock::new(&shape, &models, Some(&previous)).unwrap();
                std::hint::black_box(carved.render_mesh(&shape, &models));
            }
            let incremental = start.elapsed() / runs;
            println!(
                "{hits} hits: {} cuts, {} outline vertices, {scratch:?} from scratch, {incremental:?} for the last chip",
                shape.cuts.len(),
                shape.vertices.len()
            );
        }
    }

    #[test]
    fn bundled_model_loads_and_cuts() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/asteroids");
        let models = AsteroidModels::load_dir(&dir);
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
        assert!(render_mesh(&carved, &fragment, 1.0).count_vertices() > 0);
    }
}
