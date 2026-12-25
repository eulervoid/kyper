//! Draws the megastructure (`kyper_sim::megastructure`): each segment's slabs as
//! flat-shaded meshes, the same boxes the sim slices, tinted by what each slab is: rich in
//! shape, with relief cut into their faces (`fittings.rs`), under a quiet surface of few,
//! close shades. On top of that hazard stripes along the edges of the tops that cross the
//! plane (the outline that blocks ships), amber navigation lamps on the ribs and red warning
//! lamps on the arches.
//!
//! Below the plane every scene material fades into the haze (`lighting/plane_depth.wesl`),
//! so the truss and keel read as far away. An arch's span and legs are an overhang: drawn
//! apart, cut away around what the view draws under them.
//!
//! The lamps, lit windows and embers are unlit glows, not lights: the sim knows nothing of
//! them, so they mustn't light anything (PLAN §7.4).

mod fittings;
mod relief;

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::prelude::*;
use rand::SeedableRng;
use rand_chacha::ChaCha8Rng;

use fittings::{DeckPlans, Relief, SegmentGlows};
use relief::{Face, SlabSide};

use crate::lighting::{
    Finish, SceneBuffers, SceneMaterial, SightFog, overhang, plating_scene_material, scene_material,
};
use crate::render::rect_corners;

pub fn plugin(app: &mut App) {
    app.init_resource::<MegastructureMaterials>()
        .add_observer(add_segment_visuals)
        .add_systems(Update, flicker_embers);
}

/// Weathered plating, by slab: the girder lighter where the star rakes its top, the truss
/// and keel below the plane darker, plates torn off at the breaks rusty, the arches a
/// little bluer, like newer steel.
fn slab_color(kind: SlabKind) -> Vec3 {
    match kind {
        SlabKind::Girder => Vec3::new(0.19, 0.20, 0.22),
        SlabKind::Rib => Vec3::new(0.15, 0.15, 0.16),
        SlabKind::Shard => Vec3::new(0.20, 0.15, 0.12),
        SlabKind::Truss => Vec3::new(0.14, 0.14, 0.15),
        SlabKind::Keel => Vec3::new(0.10, 0.105, 0.115),
        SlabKind::ArchSpan | SlabKind::ArchLeg => Vec3::new(0.17, 0.19, 0.22),
    }
}

/// Whether a slab is an overhang, drawn cut away around what the view draws under it.
fn is_overhang(kind: SlabKind) -> bool {
    match kind {
        SlabKind::ArchSpan | SlabKind::ArchLeg => true,
        SlabKind::Girder | SlabKind::Rib | SlabKind::Shard | SlabKind::Truss | SlabKind::Keel => {
            false
        }
    }
}

/// A navigation lamp's glow: a warm amber, easy to tell from the ships' cool white.
const NAVIGATION_LAMP_COLOR: LinearRgba = LinearRgba::rgb(6.0, 2.6, 0.6);
/// An arch's warning lamps: red, marking what hangs over the plane.
const WARNING_LAMP_COLOR: LinearRgba = LinearRgba::rgb(7.0, 0.5, 0.35);
/// Width (m) of a lamp, an octagonal lens.
const LAMP_SIZE: f32 = 0.45;
/// Every this many ribs carries a pair of lamps.
const LAMP_RIB_INTERVAL: usize = 3;

#[derive(Resource)]
struct MegastructureMaterials {
    plating: Handle<SceneMaterial>,
    overhang_plating: Handle<SceneMaterial>,
    navigation_lamp: Handle<SceneMaterial>,
    warning_lamp: Handle<SceneMaterial>,
    /// Glows whose vertices bring their colours.
    windows: Handle<SceneMaterial>,
    embers: Handle<SceneMaterial>,
    lamp_mesh: Handle<Mesh>,
}

impl FromWorld for MegastructureMaterials {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let plating = plating_scene_material(
            &scene_buffers,
            Finish::HULL.apply(StandardMaterial {
                // The vertices bring their colours and finishes ([`Coat`]).
                base_color: Color::WHITE,
                ..default()
            }),
        );
        let glow = |color: LinearRgba| {
            scene_material(
                &scene_buffers,
                // Unlit scene materials draw their base colour.
                StandardMaterial {
                    base_color: color.into(),
                    unlit: true,
                    ..default()
                },
                SightFog::Unfogged,
            )
        };
        let navigation_lamp = glow(NAVIGATION_LAMP_COLOR);
        let warning_lamp = overhang(glow(WARNING_LAMP_COLOR));
        let [windows, embers] = [glow(LinearRgba::WHITE), glow(LinearRgba::WHITE)];
        let lamp_mesh = world.resource_mut::<Assets<Mesh>>().add(
            Cylinder::new(LAMP_SIZE / 2.0, LAMP_SIZE * 0.6)
                .mesh()
                .resolution(8)
                .build()
                .rotated_by(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
        );
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        Self {
            overhang_plating: materials.add(overhang(plating.clone())),
            plating: materials.add(plating),
            navigation_lamp: materials.add(navigation_lamp),
            warning_lamp: materials.add(warning_lamp),
            windows: materials.add(windows),
            embers: materials.add(embers),
            lamp_mesh,
        }
    }
}

/// The embers in the breaches smoulder: they swell and fade slowly, and falter briefly now
/// and then.
fn flicker_embers(
    time: Res<Time>,
    looks: Res<MegastructureMaterials>,
    mut materials: ResMut<Assets<SceneMaterial>>,
) {
    let Some(mut material) = materials.get_mut(&looks.embers) else {
        return;
    };
    let seconds = time.elapsed_secs_wrapped();
    let swell = 0.85 + 0.15 * (seconds * 0.9).sin();
    let faltering = (seconds * 0.37).sin() * (seconds * 0.23).sin() > 0.8;
    let falter = if faltering {
        0.8 + 0.2 * (seconds * 23.0).sin()
    } else {
        1.0
    };
    material.base.base_color = (LinearRgba::WHITE * (swell * falter)).into();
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
    let SegmentMeshes {
        body,
        overhang,
        glows,
    } = segment_meshes(segment);
    let mesh = meshes.add(body.into_mesh());
    let overhang_mesh = (!overhang.positions.is_empty()).then(|| meshes.add(overhang.into_mesh()));
    let navigation_lamps: Vec<Vec3> = segment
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
    let glows = [
        (glows.windows, &materials.windows),
        (glows.embers, &materials.embers),
    ]
    .into_iter()
    .filter(|(glow, _)| !glow.positions.is_empty())
    .map(|(glow, material)| (meshes.add(glow.into_mesh()), material))
    .collect::<Vec<_>>();
    // On the four top corners of each span.
    let warning_lamps: Vec<Vec3> = segment
        .slabs
        .iter()
        .filter(|slab| slab.kind == SlabKind::ArchSpan)
        .flat_map(|slab| {
            [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)].map(|(x, y)| {
                let inset = Vec3::new(-x * LAMP_SIZE, -y * LAMP_SIZE, LAMP_SIZE / 2.0);
                slab.center + slab.rotation * (slab.half_size * Vec3::new(x, y, 1.0) + inset)
            })
        })
        .collect();
    commands
        .entity(insert.entity)
        .despawn_related::<Children>()
        .insert((Mesh3d(mesh), MeshMaterial3d(materials.plating.clone())))
        .with_children(|parent| {
            if let Some(overhang_mesh) = overhang_mesh {
                parent.spawn((
                    Name::new("Megastructure overhang"),
                    Mesh3d(overhang_mesh),
                    MeshMaterial3d(materials.overhang_plating.clone()),
                ));
            }
            for (glow, material) in glows {
                parent.spawn((
                    Name::new("Megastructure glow"),
                    Mesh3d(glow),
                    MeshMaterial3d(material.clone()),
                ));
            }
            let lamps = navigation_lamps
                .into_iter()
                .map(|lamp| (lamp, &materials.navigation_lamp))
                .chain(
                    warning_lamps
                        .into_iter()
                        .map(|lamp| (lamp, &materials.warning_lamp)),
                );
            for (lamp, material) in lamps {
                parent.spawn((
                    Name::new("Megastructure lamp"),
                    Mesh3d(materials.lamp_mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::from_translation(lamp),
                ));
            }
        });
}

/// Panels (m) the long faces are cut into, each barely lighter or darker, and the seams
/// between them, darker.
const PANEL_LENGTH: f32 = 8.0;
const SEAM_WIDTH: f32 = 0.14;
const SEAM_SHADE: f32 = 0.5;
/// The hazard stripes along the edges of a top that crosses the plane: the band's width, a
/// stripe's length, how far it slants, its colours (paint and the dark between), and how far above the top
/// they are drawn so they don't fight with it.
const HAZARD_BAND: f32 = 0.55;
const HAZARD_DASH: f32 = 1.3;
const HAZARD_SLANT: f32 = 0.45;
const HAZARD_PAINT: Coat = Coat::new(Vec3::new(0.27, 0.18, 0.045), Finish::PAINT);
const HAZARD_DARK: Coat = Coat::new(Vec3::new(0.05, 0.048, 0.045), Finish::PAINT);
const HAZARD_LIFT: f32 = 0.03;

/// What a face is coated with: its colour (linear) and how it takes the light. Times a number,
/// it is that much lighter.
#[derive(Clone, Copy)]
struct Coat {
    color: Vec3,
    finish: Finish,
}

impl Coat {
    const fn new(color: Vec3, finish: Finish) -> Self {
        Self { color, finish }
    }
}

impl std::ops::Mul<f32> for Coat {
    type Output = Self;

    fn mul(self, shade: f32) -> Self {
        Self {
            color: self.color * shade,
            ..self
        }
    }
}

/// A flat-shaded mesh being built: one normal per face, a colour and a finish per vertex.
#[derive(Default)]
struct FlatMesh {
    positions: Vec<[f32; 3]>,
    normals: Vec<[f32; 3]>,
    colors: Vec<[f32; 4]>,
    /// Metallic and perceptual roughness (`SceneSurface::Plating`).
    finishes: Vec<[f32; 2]>,
    indices: Vec<u32>,
}

impl FlatMesh {
    /// A quad, counter-clockwise seen from where `normal` points.
    fn quad(&mut self, points: [Vec3; 4], normal: Vec3, coat: Coat) {
        self.polygon(&points.map(|point| (point, coat)), normal);
    }

    /// A flat convex polygon, counter-clockwise like a quad, each corner with a coat of its
    /// own, blending between them.
    fn polygon(&mut self, corners: &[(Vec3, Coat)], normal: Vec3) {
        let base = self.positions.len() as u32;
        for &(point, coat) in corners {
            self.vertex(point, normal, coat);
        }
        for corner in 2..corners.len() as u32 {
            self.indices
                .extend([base, base + corner - 1, base + corner]);
        }
    }

    fn vertex(&mut self, point: Vec3, normal: Vec3, coat: Coat) {
        self.positions.push(point.to_array());
        self.normals.push(normal.to_array());
        self.colors.push(coat.color.extend(1.0).to_array());
        self.finishes
            .push([coat.finish.metallic, coat.finish.perceptual_roughness]);
    }

    /// The corners of its triangles.
    #[cfg(test)]
    fn triangles(&self) -> impl Iterator<Item = [Vec3; 3]> {
        let (triangles, _) = self.indices.as_chunks::<3>();
        triangles
            .iter()
            .map(|triangle| triangle.map(|index| Vec3::from(self.positions[index as usize])))
    }

    fn into_mesh(self) -> Mesh {
        Mesh::new(
            PrimitiveTopology::TriangleList,
            RenderAssetUsages::RENDER_WORLD,
        )
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, self.positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, self.normals)
        .with_inserted_attribute(Mesh::ATTRIBUTE_COLOR, self.colors)
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, self.finishes)
        .with_inserted_indices(Indices::U32(self.indices))
    }
}

/// The coat of a segment's `index`th slab: its kind's colour in a shade of its own, a little
/// different from slab to slab (0.94..1.06).
fn slab_coat(index: usize, kind: SlabKind) -> Coat {
    let shade = 0.94 + 0.12 * ((index as f32 * 0.618_034).fract());
    Coat::new(slab_color(kind) * shade, Finish::HULL)
}

/// A segment's meshes, by the materials that draw them.
#[derive(Default)]
struct SegmentMeshes {
    body: FlatMesh,
    /// What hangs over the plane, drawn cut away.
    overhang: FlatMesh,
    glows: SegmentGlows,
}

/// The slabs with a flat normal per face: their relief (`fittings.rs`) or else large panels
/// with dark seams between them, and hazard stripes along the tops that cross the plane. The
/// shape stays the sim's: relief goes into a face or rises a little off it, the stripes lie a
/// hair above the top. It follows from the segment alone, so every client sees the same.
fn segment_meshes(segment: &MegastructureSegment) -> SegmentMeshes {
    let mut meshes = SegmentMeshes::default();
    let seed = segment.slabs.iter().fold(0u64, |seed, slab| {
        seed.rotate_left(5) ^ u64::from(slab.half_size.x.to_bits())
    });
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
    let plans = DeckPlans::of(segment, &mut rng);
    // The slabs that cross the plane: a dash on an edge one of them covers is inside the
    // cross-section, not on its outline.
    let crossing: Vec<&Slab> = segment
        .slabs
        .iter()
        .filter(|slab| crosses_plane(slab))
        .collect();
    for (index, slab) in segment.slabs.iter().enumerate() {
        let mesh = if is_overhang(slab.kind) {
            &mut meshes.overhang
        } else {
            &mut meshes.body
        };
        let coat = slab_coat(index, slab.kind);
        for side in SlabSide::ALL {
            match Relief::of(slab, side) {
                Some(relief) => fittings::build(
                    relief,
                    mesh,
                    &mut meshes.glows,
                    segment,
                    (index, side),
                    &plans,
                    coat,
                    &mut rng,
                ),
                None => {
                    let face = Face::of(slab, side);
                    let quad = rect_corners(face.area()).map(|corner| face.at(corner, 0.0));
                    panelled_face(mesh, quad, coat, index);
                }
            }
        }
        if crosses_plane(slab) {
            hazard_dashes(mesh, slab, &crossing);
        }
    }
    meshes
}

fn crosses_plane(slab: &Slab) -> bool {
    let heights = slab.corners().map(|corner| corner.z);
    heights.iter().any(|&z| z < 0.0) && heights.iter().any(|&z| z > 0.0)
}

/// A face `quad` (counter-clockwise from outside) cut across its longer pair of edges into
/// panels of slightly different shades of `coat`, with a dark seam at the start of each
/// but the first.
fn panelled_face(mesh: &mut FlatMesh, quad: [Vec3; 4], coat: Coat, slab_index: usize) {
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
    let seam = SEAM_WIDTH / length.max(1e-3);
    let edge = |t: f32| (start.0.lerp(end.0, t), start.1.lerp(end.1, t));
    // Counter-clockwise as the face: a0, b0, b1, a1 (or mirrored).
    let strip = |from: f32, to: f32| {
        let ((a0, a1), (b0, b1)) = (edge(from), edge(to));
        if across {
            [a0, a1, b1, b0]
        } else {
            [a0, b0, b1, a1]
        }
    };
    for panel in 0..panels {
        let (from, to) = (
            panel as f32 / panels as f32,
            (panel + 1) as f32 / panels as f32,
        );
        let panel_shade =
            0.96 + 0.08 * ((panel as f32 * 0.754_877 + slab_index as f32 * 0.31).fract());
        let panel_coat = coat * panel_shade;
        if panel > 0 {
            let seam_coat = coat * SEAM_SHADE;
            mesh.quad(strip(from, from + seam), normal, seam_coat);
            mesh.quad(strip(from + seam, to), normal, panel_coat);
        } else {
            mesh.quad(strip(from, to), normal, panel_coat);
        }
    }
}

/// Slanted stripes along the edges of `slab`'s top, in a band just inside them, where no other slab
/// in `crossing` covers the plane past the edge.
fn hazard_dashes(mesh: &mut FlatMesh, slab: &Slab, crossing: &[&Slab]) {
    let corners = slab.corners();
    // The top, counter-clockwise from above: corners 4, 5, 7, 6 (`Slab::corners`).
    let top = [corners[4], corners[5], corners[7], corners[6]];
    let normal = (top[1] - top[0]).cross(top[2] - top[0]).normalize_or_zero();
    let lift = normal * HAZARD_LIFT;
    let centre = top.iter().copied().sum::<Vec3>() / 4.0;
    for edge in 0..4 {
        let (start, end) = (top[edge], top[(edge + 1) % 4]);
        let along = end - start;
        let length = along.length();
        let direction = along / length.max(1e-3);
        let midpoint = (start + end) / 2.0;
        let inward = (centre - midpoint)
            .reject_from(direction)
            .normalize_or_zero();
        // Leave the corners out, where two bands would overlap.
        let usable = length - 2.0 * HAZARD_BAND;
        if usable <= 0.0 {
            continue;
        }
        let dashes = ((usable / HAZARD_DASH).round() as usize).max(1);
        let dash = usable / dashes as f32;
        for index in 0..dashes {
            let from = start + direction * (HAZARD_BAND + index as f32 * dash);
            let to = from + direction * dash;
            let outside = (from + to) / 2.0 - inward * 0.3;
            let covered = crossing
                .iter()
                .any(|other| !std::ptr::eq(*other, slab) && covers(other, outside));
            if covered {
                continue;
            }
            let coat = if index % 2 == 0 {
                HAZARD_PAINT
            } else {
                HAZARD_DARK
            };
            // Slanted: into the corner the band leaves out at the far end.
            let inner = inward * HAZARD_BAND + direction * HAZARD_SLANT;
            mesh.quad(
                [from, to, to + inner, from + inner].map(|point| point + lift),
                normal,
                coat,
            );
        }
    }
}

/// Whether `point` lies over or under `slab`, seen from above (its footprint across its
/// own x and y).
fn covers(slab: &Slab, point: Vec3) -> bool {
    let local = slab.rotation.inverse() * (point - slab.center);
    local.x.abs() <= slab.half_size.x && local.y.abs() <= slab.half_size.y
}
