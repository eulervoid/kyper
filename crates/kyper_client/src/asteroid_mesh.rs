//! How asteroids are drawn: the sim's [`RockMesh`] (carved from its source and squashed to
//! its height, in shared code so the sim's slices come from the same mesh) as a Bevy mesh.

use bevy::{asset::RenderAssetUsages, mesh::PrimitiveTopology, prelude::*};
use kyper_sim::prelude::*;

/// Rock surface; the colour of the shared asteroid material.
pub const SURFACE_COLOR: Color = Color::srgb(0.45, 0.42, 0.4);
/// Freshly exposed rock on cut faces.
const INTERIOR_COLOR: Color = Color::srgb(0.62, 0.56, 0.5);

/// Faces meeting at a sharper angle than this (cosine, about 23°) keep a hard edge
/// between them: the rock's facets and ridges read as breaks, its swells stay smooth.
const CREASE_COSINE: f32 = 0.92;

/// The render mesh of a rock, in its local frame. The rock surface is smooth-shaded except
/// across creases (`CREASE_COSINE`); cut faces stay flat, so the cut edges read as sharp
/// breaks. Vertex colours tint the material: white on the surface, lighter on cut faces so
/// they read as interior rock.
pub fn render_mesh(rock: &RockMesh) -> Mesh {
    let vertices = rock.vertices();
    // The cross product's length is twice the area, so sums of these are area-weighted.
    let face_normal =
        |corners: &[Vec3; 3]| (corners[1] - corners[0]).cross(corners[2] - corners[0]);
    let faces: Vec<([Vec3; 3], [u32; 3], bool)> = rock
        .triangles()
        .iter()
        .map(|&indices| {
            let corners = indices.map(|index| vertices[index as usize]);
            (corners, indices, rock.is_cut_face(indices))
        })
        .collect();
    let unit_normals: Vec<Vec3> = faces
        .iter()
        .map(|(corners, ..)| face_normal(corners).normalize_or_zero())
        .collect();
    // The surface faces around each vertex. Split vertices are shared between triangles,
    // so indices suffice.
    let mut faces_at = vec![Vec::new(); vertices.len()];
    for (face, (_, indices, is_cut)) in faces.iter().enumerate() {
        if !is_cut {
            for index in indices {
                faces_at[*index as usize].push(face);
            }
        }
    }

    let vertex_count = faces.len() * 3;
    let mut positions: Vec<[f32; 3]> = Vec::with_capacity(vertex_count);
    let mut normals: Vec<[f32; 3]> = Vec::with_capacity(vertex_count);
    let mut colors: Vec<[f32; 4]> = Vec::with_capacity(vertex_count);
    let interior_tint = (INTERIOR_COLOR.to_linear().to_vec3()
        / SURFACE_COLOR.to_linear().to_vec3())
    .extend(1.0)
    .to_array();

    for (face, (corners, indices, is_cut)) in faces.iter().enumerate() {
        let flat_normal = unit_normals[face];
        let color = if *is_cut { interior_tint } else { [1.0; 4] };
        for (corner, index) in corners.iter().zip(indices) {
            let normal = if *is_cut {
                flat_normal
            } else {
                // Averaged over the faces around this corner on the same side of every
                // crease.
                faces_at[*index as usize]
                    .iter()
                    .filter(|&&other| unit_normals[other].dot(flat_normal) > CREASE_COSINE)
                    .map(|&other| face_normal(&faces[other].0))
                    .sum::<Vec3>()
                    .normalize_or(flat_normal)
            };
            positions.push(corner.to_array());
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundled_model_renders() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/asteroids");
        let models = AsteroidModels::load_dir(&dir);
        let id = models.ids().next().expect("a bundled model");
        let shape = AsteroidShape::model(id, models.get(id).unwrap(), 6.0);
        let (fragment, _) = shape.cut(Vec2::new(0.5, 0.0), Vec2::X).unwrap();
        let rock = RockMesh::new(&fragment, &models, None).unwrap();
        let mesh = render_mesh(&rock);
        assert_eq!(mesh.count_vertices(), rock.triangles().len() * 3);
        assert!(
            rock.triangles()
                .iter()
                .any(|&triangle| rock.is_cut_face(triangle)),
            "the cut face is tinted"
        );
    }
}
