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
/// breaks. Vertex colours tint the material: a little different from source to source, lighter
/// on cut faces so they read as interior rock. UV 0 and UV 1's x hold each vertex's
/// source-space position (x, y and z), moved by an offset of its own per source, for the rock
/// surface's solid texture (`SceneSurface::Rock`): it sticks to the spinning rock, runs on
/// across cut faces and from one fragment to the next, and differs from rock to rock. UV 1's
/// y holds the source's [`Stone`] and whether the face is cut (`rock_surface.wesl`).
pub fn render_mesh(rock: &RockMesh, source: &AsteroidSource) -> Mesh {
    let vertices = rock.vertices();
    let source_vertices = rock.source_vertices();
    let mut random = source_random(source);
    let offset = Vec3::new(random(), random(), random()) * 100.0;
    let stone = Stone::ALL[(random() * Stone::ALL.len() as f32) as usize % Stone::ALL.len()];
    let surface_tint = rock_tint(&mut random);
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
    let mut texture_xy: Vec<[f32; 2]> = Vec::with_capacity(vertex_count);
    let mut texture_z: Vec<[f32; 2]> = Vec::with_capacity(vertex_count);
    let interior_tint =
        surface_tint * INTERIOR_COLOR.to_linear().to_vec3() / SURFACE_COLOR.to_linear().to_vec3();

    for (face, (corners, indices, is_cut)) in faces.iter().enumerate() {
        let flat_normal = unit_normals[face];
        let tint = if *is_cut { interior_tint } else { surface_tint };
        let color = tint.extend(1.0).to_array();
        let packed_stone = (stone.shader_value() * 2 + u32::from(*is_cut)) as f32;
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
            let in_texture = source_vertices[*index as usize] + offset;
            positions.push(corner.to_array());
            normals.push(normal.to_array());
            colors.push(color);
            texture_xy.push([in_texture.x, in_texture.y]);
            texture_z.push([in_texture.z, packed_stone]);
        }
    }

    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, texture_xy)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_1, texture_z)
}

/// The kind of stone a rock is of. Only a look, so it depends on nothing but the source: it
/// must not hint at what is in the rock.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Stone {
    /// Grey, with pale grains.
    Chondrite,
    /// Dark, with grey dust in its hollows.
    Carbon,
    /// Brown, with patches of rust.
    Rust,
    /// Bands of tan and brown.
    Layered,
    /// Blue-grey, with pale shards set in it.
    Breccia,
}

impl Stone {
    const ALL: [Stone; 5] = [
        Stone::Chondrite,
        Stone::Carbon,
        Stone::Rust,
        Stone::Layered,
        Stone::Breccia,
    ];

    /// Must match the constants in `rock_surface.wesl`.
    fn shader_value(self) -> u32 {
        match self {
            Stone::Chondrite => 0,
            Stone::Carbon => 1,
            Stone::Rust => 2,
            Stone::Layered => 3,
            Stone::Breccia => 4,
        }
    }
}

/// How a rock's colour differs from others of its kind of stone: lighter or darker by up to
/// 15 %, and a little warmer or cooler.
fn rock_tint(random: &mut impl FnMut() -> f32) -> Vec3 {
    let shade = 0.85 + 0.3 * random();
    let warmth = (random() - 0.5) * 0.12;
    Vec3::new(1.0 + warmth, 1.0, 1.0 - warmth) * shade
}

/// Random numbers in 0..1 from a rock's source, which every fragment of it shares and every
/// client has: the same look for all of them. (SplitMix64, so that seeds next to each other
/// differ as much as any.)
fn source_random(source: &AsteroidSource) -> impl FnMut() -> f32 {
    let mut state = match *source {
        AsteroidSource::Procedural { seed, .. } => seed,
        AsteroidSource::Model { model, scale } => {
            let mut hasher = std::hash::DefaultHasher::new();
            std::hash::Hash::hash(&(model, scale.to_bits()), &mut hasher);
            std::hash::Hasher::finish(&hasher)
        }
    };
    move || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut mixed = state;
        mixed = (mixed ^ (mixed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        mixed ^= mixed >> 31;
        (mixed >> 40) as f32 / (1u64 << 24) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::mesh::VertexAttributeValues;

    #[test]
    fn bundled_model_renders() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/asteroids");
        let models = AsteroidModels::load_dir(&dir);
        let id = models.ids().next().expect("a bundled model");
        let shape = AsteroidShape::model(id, models.get(id).unwrap(), 6.0);
        let (fragment, _) = shape.cut(Vec2::new(0.5, 0.0), Vec2::X).unwrap();
        let rock = RockMesh::new(&fragment, &models, None).unwrap();
        let mesh = render_mesh(&rock, &fragment.source);
        assert_eq!(mesh.count_vertices(), rock.triangles().len() * 3);
        assert!(
            rock.triangles()
                .iter()
                .any(|&triangle| rock.is_cut_face(triangle)),
            "the cut face is tinted"
        );
    }

    /// The stone (without the cut flag) and the tints of a rock's mesh.
    fn look(shape: &AsteroidShape) -> (u32, [f32; 4]) {
        let rock = RockMesh::new(shape, &AsteroidModels::default(), None).unwrap();
        let mesh = render_mesh(&rock, &shape.source);
        let surface = (0..rock.triangles().len())
            .find(|&face| !rock.is_cut_face(rock.triangles()[face]))
            .expect("a surface face")
            * 3;
        let Some(VertexAttributeValues::Float32x2(uv)) = mesh.attribute(Mesh::ATTRIBUTE_UV_1)
        else {
            panic!("UV 1");
        };
        let Some(VertexAttributeValues::Float32x4(colors)) = mesh.attribute(Mesh::ATTRIBUTE_COLOR)
        else {
            panic!("vertex colours");
        };
        (uv[surface][1] as u32 / 2, colors[surface])
    }

    #[test]
    fn fragments_keep_their_look_and_rocks_differ() {
        let shape = AsteroidShape::procedural(3, 6.0);
        for side in [Vec2::X, Vec2::NEG_X] {
            let (fragment, _) = shape.cut(Vec2::ZERO, side).unwrap();
            assert_eq!(look(&fragment), look(&shape));
        }
        let stones: std::collections::HashSet<u32> = (0..40)
            .map(|seed| look(&AsteroidShape::procedural(seed, 3.0)).0)
            .collect();
        assert_eq!(stones.len(), Stone::ALL.len(), "every kind turns up");
    }
}
