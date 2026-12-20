//! Draws the megastructure (`kyper_sim::megastructure`): each segment's slabs as one
//! flat-shaded mesh, the same boxes the sim slices, tinted by what each slab is, with a few
//! navigation lamps on the ribs.
//!
//! The lamps are unlit glows, not lights: the sim knows nothing of them, so they mustn't
//! light anything (PLAN §7.4).

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::megastructure::BOX_TRIANGLES;
use kyper_sim::prelude::*;

use crate::lighting::{Finish, SceneBuffers, SceneMaterial, SightFog, scene_material};

pub fn plugin(app: &mut App) {
    app.init_resource::<MegastructureMaterials>()
        .add_observer(add_segment_visuals);
}

/// Weathered plating, by slab: the girder lighter where the star rakes its top, the keel
/// below the plane darker, plates torn off at the breaks rusty.
fn slab_color(kind: SlabKind) -> Vec3 {
    match kind {
        SlabKind::Girder => Vec3::new(0.19, 0.20, 0.22),
        SlabKind::Keel => Vec3::new(0.10, 0.105, 0.115),
        SlabKind::Rib => Vec3::new(0.15, 0.15, 0.16),
        SlabKind::Shard => Vec3::new(0.17, 0.15, 0.14),
        SlabKind::Stringer => Vec3::new(0.13, 0.13, 0.14),
    }
}

/// A navigation lamp's glow: a warm amber, easy to tell from the ships' cool white and the
/// sentries' red.
const LAMP_COLOR: LinearRgba = LinearRgba::rgb(6.0, 2.6, 0.6);
/// Side (m) of a lamp's cube.
const LAMP_SIZE: f32 = 0.45;
/// Every this many ribs carries a pair of lamps.
const LAMP_RIB_INTERVAL: usize = 3;

#[derive(Resource)]
struct MegastructureMaterials {
    plating: Handle<SceneMaterial>,
    lamp: Handle<SceneMaterial>,
    lamp_mesh: Handle<Mesh>,
}

impl FromWorld for MegastructureMaterials {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let plating = scene_material(
            &scene_buffers,
            Finish::HULL.apply(StandardMaterial {
                // The vertex colours tint it.
                base_color: Color::WHITE,
                ..default()
            }),
            SightFog::Unfogged,
        );
        let lamp = scene_material(
            &scene_buffers,
            StandardMaterial {
                base_color: Color::BLACK,
                emissive: LAMP_COLOR,
                unlit: true,
                ..default()
            },
            SightFog::Unfogged,
        );
        let lamp_mesh = world
            .resource_mut::<Assets<Mesh>>()
            .add(Cuboid::from_length(LAMP_SIZE));
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        Self {
            plating: materials.add(plating),
            lamp: materials.add(lamp),
            lamp_mesh,
        }
    }
}

fn add_segment_visuals(
    insert: On<Insert<MegastructureSegment>>,
    segments: Query<&MegastructureSegment>,
    materials: Res<MegastructureMaterials>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    let Ok(segment) = segments.get(insert.entity) else {
        return;
    };
    let mesh = meshes.add(segment_mesh(segment));
    let lamps: Vec<Vec3> = segment
        .slabs
        .iter()
        .filter(|slab| slab.kind == SlabKind::Rib)
        .step_by(LAMP_RIB_INTERVAL)
        .flat_map(|slab| {
            [-1.0, 1.0].map(|side| {
                let top_end = slab.half_size * Vec3::new(0.0, side, 1.0)
                    + Vec3::new(0.0, -side * LAMP_SIZE, LAMP_SIZE / 2.0);
                slab.center + slab.rotation * top_end
            })
        })
        .collect();
    commands
        .entity(insert.entity)
        .despawn_related::<Children>()
        .insert((Mesh3d(mesh), MeshMaterial3d(materials.plating.clone())))
        .with_children(|segment| {
            for lamp in lamps {
                segment.spawn((
                    Name::new("Megastructure lamp"),
                    Mesh3d(materials.lamp_mesh.clone()),
                    MeshMaterial3d(materials.lamp.clone()),
                    Transform::from_translation(lamp),
                ));
            }
        });
}

/// Panels (m) the long faces are cut into, each a little lighter or darker.
const PANEL_LENGTH: f32 = 4.5;

/// The slabs with a flat normal per face and a colour per slab, a little different from
/// slab to slab, and their long faces cut into panels of different shades, so the plating
/// reads as panels. The cuts only split faces: the shape stays the sim's.
fn segment_mesh(segment: &MegastructureSegment) -> Mesh {
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut colors: Vec<[f32; 4]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for (index, slab) in segment.slabs.iter().enumerate() {
        let corners = slab.corners();
        // A fixed shade per slab: 0.85..1.15.
        let shade = 0.85 + 0.3 * ((index as f32 * 0.618_034).fract());
        let color = (slab_color(slab.kind) * shade).extend(1.0).to_array();
        // `BOX_TRIANGLES` comes in pairs, one face (a, b, c), (a, c, d) each.
        for face in BOX_TRIANGLES.chunks(2) {
            let [a, b, c] = face[0];
            let d = face[1][2];
            let quad = [a, b, c, d].map(|corner| corners[corner as usize]);
            let normal = (quad[1] - quad[0])
                .cross(quad[2] - quad[0])
                .normalize_or_zero();
            // Cut along the face's longer pair of edges, a–b / d–c or b–c / a–d.
            let (start, end, across) = if quad[0].distance(quad[1]) >= quad[1].distance(quad[2]) {
                ((quad[0], quad[3]), (quad[1], quad[2]), false)
            } else {
                ((quad[0], quad[1]), (quad[3], quad[2]), true)
            };
            let length = start.0.distance(end.0);
            let panels = ((length / PANEL_LENGTH).round() as usize).max(1);
            for panel in 0..panels {
                let (from, to) = (
                    panel as f32 / panels as f32,
                    (panel + 1) as f32 / panels as f32,
                );
                let edge = |t: f32| (start.0.lerp(end.0, t), start.1.lerp(end.1, t));
                let ((a0, a1), (b0, b1)) = (edge(from), edge(to));
                // Counter-clockwise as the face: a0, b0, b1, a1 (or mirrored).
                let points = if across {
                    [a0, a1, b1, b0]
                } else {
                    [a0, b0, b1, a1]
                };
                let panel_shade =
                    0.88 + 0.24 * ((panel as f32 * 0.754_877 + index as f32 * 0.31).fract());
                let panel_color = [
                    color[0] * panel_shade,
                    color[1] * panel_shade,
                    color[2] * panel_shade,
                    1.0,
                ];
                let base = positions.len() as u32;
                for point in points {
                    positions.push(point.to_array());
                    normals.push(normal.to_array());
                    colors.push(panel_color);
                }
                indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
            }
        }
    }
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, colors)
    .with_inserted_indices(Indices::U32(indices))
}
