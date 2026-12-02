//! How asteroids are drawn: the sim's [`RockMesh`] (carved from its source and squashed to
//! its height, in shared code so the sim's slices come from the same mesh) as a Bevy mesh.

use bevy::{asset::RenderAssetUsages, mesh::PrimitiveTopology, prelude::*};
use kyper_sim::prelude::*;

/// Rock surface; the colour of the shared asteroid material.
pub const SURFACE_COLOR: Color = Color::srgb(0.45, 0.42, 0.4);
/// Freshly exposed rock on cut faces.
const INTERIOR_COLOR: Color = Color::srgb(0.62, 0.56, 0.5);

/// The render mesh of a rock, in its local frame. The rock surface is smooth-shaded; cut
/// faces stay flat, so the cut edges read as sharp breaks. Vertex colours tint the
/// material: white on the surface, lighter on cut faces so they read as interior rock.
pub fn render_mesh(rock: &RockMesh) -> Mesh {
    let vertices = rock.vertices();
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
