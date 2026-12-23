//! Custom asteroid meshes, loaded from glTF files.
//!
//! Cuts and health go by a model's outline from above, and its collider is its
//! cross-section, so it may be concave. The rock's mesh is built from the same triangles on
//! the server and the clients ([`crate::rock_mesh`]).

use std::path::{Path, PathBuf};

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use parry3d::shape::{TriMesh, TriMeshFlags};

use crate::geometry::{convex_hull, polygon_area, polygon_centroid};
use crate::slice::CrossSection;

/// Index into [`AsteroidModels`]. Server and clients load the same directory in the same
/// (sorted) order, so ids agree across the network.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct AsteroidModelId(u16);

/// A closed triangle mesh in "model space": Z up, centred on the centroid of its outline
/// and at half height, scaled so the outline's furthest vertex is at distance 1.
#[derive(Debug, Clone)]
pub struct AsteroidModel {
    pub name: String,
    pub positions: Vec<Vec3>,
    /// Counter-clockwise (outward facing) triangles.
    pub triangles: Vec<[u32; 3]>,
    /// Convex, counter-clockwise footprint of the mesh, centred on its centroid.
    pub outline: Vec<Vec2>,
    /// Where the mesh crosses the plane, bays and all.
    pub section: CrossSection,
    /// Vertical extent in model space.
    pub height: f32,
}

#[derive(Debug, thiserror::Error)]
pub enum AsteroidModelError {
    #[error("could not read glTF: {0}")]
    Gltf(#[from] gltf::Error),
    #[error("the default scene has no triangle meshes")]
    NoTriangles,
    #[error("the footprint has no area (mesh is flat or a line seen from above)")]
    DegenerateFootprint,
}

impl AsteroidModel {
    /// Normalises a Z-up triangle mesh into model space.
    pub fn from_triangles(
        name: impl Into<String>,
        positions: Vec<Vec3>,
        triangles: Vec<[u32; 3]>,
    ) -> Result<Self, AsteroidModelError> {
        if triangles.is_empty() {
            return Err(AsteroidModelError::NoTriangles);
        }
        let footprint: Vec<Vec2> = positions.iter().map(|p| p.truncate()).collect();
        let hull = convex_hull(&footprint);
        if hull.len() < 3 || polygon_area(&hull) < 1e-6 {
            return Err(AsteroidModelError::DegenerateFootprint);
        }
        let centroid = polygon_centroid(&hull);
        let radius = hull
            .iter()
            .map(|v| v.distance(centroid))
            .fold(0.0, f32::max);
        let (min_z, max_z) = positions.iter().fold((f32::MAX, f32::MIN), |(lo, hi), p| {
            (lo.min(p.z), hi.max(p.z))
        });
        let center = centroid.extend((min_z + max_z) * 0.5);

        let positions: Vec<Vec3> = positions.iter().map(|&p| (p - center) / radius).collect();
        let outline: Vec<Vec2> = hull.iter().map(|&v| (v - centroid) / radius).collect();
        // glTF splits vertices along normal and UV seams; the section needs them merged.
        let section = TriMesh::with_flags(
            positions.clone(),
            triangles.clone(),
            TriMeshFlags::MERGE_DUPLICATE_VERTICES,
        )
        .ok()
        .and_then(|mesh| CrossSection::of_mesh(mesh.vertices(), mesh.indices()))
        .unwrap_or_else(|| CrossSection::convex(&outline));

        Ok(Self {
            name: name.into(),
            positions,
            triangles,
            outline,
            section,
            height: (max_z - min_z) / radius,
        })
    }

    /// Loads every triangle primitive of the default scene, with node transforms applied.
    /// glTF is Y-up; it is rotated so glTF's up becomes our Z (the camera looks down -Z),
    /// which means a rock modelled in Blender looks the same from Blender's top view.
    pub fn load_gltf(path: &Path) -> Result<Self, AsteroidModelError> {
        let (document, buffers, _images) = gltf::import(path)?;
        let scene = document
            .default_scene()
            .or_else(|| document.scenes().next())
            .ok_or(AsteroidModelError::NoTriangles)?;

        let y_up_to_z_up = Mat4::from_rotation_x(std::f32::consts::FRAC_PI_2);
        let mut positions = Vec::new();
        let mut triangles = Vec::new();
        let mut stack: Vec<(gltf::Node, Mat4)> =
            scene.nodes().map(|node| (node, y_up_to_z_up)).collect();

        while let Some((node, parent)) = stack.pop() {
            let transform = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
            stack.extend(node.children().map(|child| (child, transform)));
            let Some(mesh) = node.mesh() else { continue };

            for primitive in mesh.primitives() {
                if primitive.mode() != gltf::mesh::Mode::Triangles {
                    continue;
                }
                let reader = primitive.reader(|buffer| Some(&buffers[buffer.index()]));
                let Some(primitive_positions) = reader.read_positions() else {
                    continue;
                };
                let base = positions.len() as u32;
                positions.extend(
                    primitive_positions.map(|p| transform.transform_point3(Vec3::from_array(p))),
                );
                let vertex_count = positions.len() as u32 - base;
                let indices: Vec<u32> = match reader.read_indices() {
                    Some(indices) => indices.into_u32().collect(),
                    None => (0..vertex_count).collect(),
                };
                // A mirroring node transform flips the winding.
                let flip = transform.determinant() < 0.0;
                triangles.extend(indices.as_chunks::<3>().0.iter().map(|tri| {
                    let (a, b, c) = (base + tri[0], base + tri[1], base + tri[2]);
                    if flip { [a, c, b] } else { [a, b, c] }
                }));
            }
        }

        let name = path
            .file_stem()
            .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
        Self::from_triangles(name, positions, triangles)
    }
}

/// All custom asteroid models of the match. Empty means every asteroid is procedural.
#[derive(Resource, Debug, Default, Clone)]
pub struct AsteroidModels {
    models: Vec<AsteroidModel>,
}

impl AsteroidModels {
    /// Loads all `.glb`/`.gltf` files in `dir`, sorted by file name. Files that fail to
    /// load are skipped with a warning; a missing directory gives an empty set.
    pub fn load_dir(dir: &Path) -> Self {
        let mut paths: Vec<PathBuf> = match std::fs::read_dir(dir) {
            Ok(entries) => entries
                .filter_map(|entry| Some(entry.ok()?.path()))
                .collect(),
            Err(error) => {
                info!("no custom asteroid models in {}: {error}", dir.display());
                return Self::default();
            }
        };
        paths.retain(|path| {
            path.extension().is_some_and(|ext| {
                ext.eq_ignore_ascii_case("glb") || ext.eq_ignore_ascii_case("gltf")
            })
        });
        paths.sort();

        let mut models = Self::default();
        for path in paths {
            match AsteroidModel::load_gltf(&path) {
                Ok(model) => {
                    info!(
                        "loaded asteroid model {:?} ({} triangles)",
                        model.name,
                        model.triangles.len()
                    );
                    models.add(model);
                }
                Err(error) => warn!("skipping asteroid model {}: {error}", path.display()),
            }
        }
        models
    }

    pub fn add(&mut self, model: AsteroidModel) -> AsteroidModelId {
        let id =
            AsteroidModelId(u16::try_from(self.models.len()).expect("too many asteroid models"));
        self.models.push(model);
        id
    }

    pub fn get(&self, id: AsteroidModelId) -> Option<&AsteroidModel> {
        self.models.get(usize::from(id.0))
    }

    pub fn ids(&self) -> impl ExactSizeIterator<Item = AsteroidModelId> + use<> {
        (0..self.models.len() as u16).map(AsteroidModelId)
    }

    pub fn is_empty(&self) -> bool {
        self.models.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalises_into_model_space() {
        // A 4 x 2 x 2 box offset from the origin.
        let positions: Vec<Vec3> = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
            [0.0, 0.0, 2.0],
            [4.0, 0.0, 2.0],
            [4.0, 2.0, 2.0],
            [0.0, 2.0, 2.0],
        ]
        .map(|p| Vec3::from_array(p) + Vec3::new(10.0, -3.0, 5.0))
        .into();
        let model = AsteroidModel::from_triangles("box", positions, vec![[0, 1, 2]]).unwrap();

        let radius = model.outline.iter().map(|v| v.length()).fold(0.0, f32::max);
        assert!((radius - 1.0).abs() < 1e-5);
        let z_range = model
            .positions
            .iter()
            .map(|p| p.z)
            .fold((f32::MAX, f32::MIN), |(lo, hi), z| (lo.min(z), hi.max(z)));
        assert!(
            (z_range.0 + z_range.1).abs() < 1e-5,
            "centred at half height"
        );
        assert!(polygon_centroid(&model.outline).length() < 1e-5);
    }
}
