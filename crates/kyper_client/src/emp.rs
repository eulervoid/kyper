//! What an EMP looks like (PLAN §3.4): the lightning of its pulse, which `crate::explosion`
//! shows like any explosion, and the arcs that crackle over a ship while its controls are
//! disabled, with a notice for its pilot. A ship whose engines an ion shot slowed (PLAN §4)
//! has the same arcs, in the ion cannon's colour and fainter.

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::{prelude::*, ship_stats::ShipStats};

use crate::GameState;
use crate::glimpse::shines_by_itself;
use crate::hud::HudNotice;
use crate::lighting::{
    LightPool, SceneBuffers, SceneMaterial, SightFog, additive_glow, scene_material,
};
use crate::random::decoration_random;
use crate::render::{EMP_COLOR, ION_CANNON_COLOR};

/// How often (Hz) the arcs over a ship jump.
const ARC_HZ: f32 = 14.0;
/// Height (m) of the arcs, over the ship's models.
const ARC_Z: f32 = 1.4;
/// How many shapes the arcs jump between.
const ARC_SHAPES: u32 = 4;

pub fn plugin(app: &mut App) {
    app.init_resource::<ArcAssets>()
        .add_message::<EnginesSlowed>()
        .add_systems(
            Update,
            (show_ship_faults, crackle)
                .chain()
                .run_if(in_state(GameState::Match)),
        );
}

#[derive(Resource)]
struct ArcAssets {
    /// Arcs over a ship whose hull reaches 1 m.
    shapes: Vec<Handle<Mesh>>,
    controls_disabled: Handle<SceneMaterial>,
    engines_slowed: Handle<SceneMaterial>,
}

impl FromWorld for ArcAssets {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let shapes = (1..=ARC_SHAPES)
            .map(|seed| meshes.add(hull_arcs(seed)))
            .collect();
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        let mut glowing = |fault: ShipFault| {
            materials.add(scene_material(
                &scene_buffers,
                additive_glow(fault.color().to_linear() * fault.arc_brightness()),
                SightFog::Covered,
            ))
        };
        Self {
            shapes,
            controls_disabled: glowing(ShipFault::ControlsDisabled),
            engines_slowed: glowing(ShipFault::EnginesSlowed),
        }
    }
}

/// What a ship's electrics suffer from for a moment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ShipFault {
    /// By an EMP.
    ControlsDisabled,
    /// By an ion shot.
    EnginesSlowed,
}

impl ShipFault {
    const ALL: [Self; 2] = [Self::ControlsDisabled, Self::EnginesSlowed];

    fn color(self) -> Color {
        match self {
            Self::ControlsDisabled => EMP_COLOR,
            Self::EnginesSlowed => ION_CANNON_COLOR,
        }
    }

    fn arc_brightness(self) -> f32 {
        match self {
            Self::ControlsDisabled => 3.0,
            Self::EnginesSlowed => 2.0,
        }
    }

    /// The light of the arcs at its brightest.
    fn light(self) -> LightPool {
        match self {
            Self::ControlsDisabled => LightPool {
                radius: 5.0,
                brightness: 1.2,
                color: LinearRgba::rgb(0.3, 1.4, 1.8),
            },
            Self::EnginesSlowed => LightPool {
                radius: 4.0,
                brightness: 0.8,
                color: LinearRgba::rgb(0.5, 0.9, 2.0),
            },
        }
    }

    fn notice(self) -> &'static str {
        match self {
            Self::ControlsDisabled => "EMP: CONTROLS DISABLED",
            Self::EnginesSlowed => "ION HIT: ENGINES WEAKENED",
        }
    }
}

/// An ion shot slowed the engines of a ship at `at`.
#[derive(Message, Debug, Clone, Copy)]
pub struct EnginesSlowed {
    pub ship: Entity,
    pub at: Vec2,
}

/// The arcs over a ship with this fault, a child of it.
#[derive(Component)]
struct FaultArcs(ShipFault);

/// Ships with a fault get arcs, and their pilots a notice; the arcs go with the fault.
fn show_ship_faults(
    ships: Query<
        (
            Entity,
            &ShipControls,
            &Ionization,
            &ShipStats,
            &Transform,
            Has<ShipInactive>,
        ),
        With<Ship>,
    >,
    arcs: Query<(Entity, &FaultArcs, &ChildOf)>,
    assets: Res<ArcAssets>,
    mut notices: MessageWriter<HudNotice>,
    mut slowed: MessageWriter<EnginesSlowed>,
    mut commands: Commands,
) {
    for (ship, controls, ionization, stats, transform, inactive) in &ships {
        for fault in ShipFault::ALL {
            let shown = arcs
                .iter()
                .find(|(_, arcs, parent)| parent.0 == ship && arcs.0 == fault);
            let has_fault = !inactive
                && match fault {
                    ShipFault::ControlsDisabled => {
                        matches!(controls, ShipControls::Disabled { .. })
                    }
                    ShipFault::EnginesSlowed => matches!(ionization, Ionization::Slowed { .. }),
                };
            match (has_fault, shown) {
                (true, None) => {
                    notices.write(HudNotice {
                        ship,
                        text: fault.notice().into(),
                        color: fault.color(),
                    });
                    let material = match fault {
                        ShipFault::ControlsDisabled => &assets.controls_disabled,
                        ShipFault::EnginesSlowed => {
                            slowed.write(EnginesSlowed {
                                ship,
                                at: transform.translation.truncate(),
                            });
                            &assets.engines_slowed
                        }
                    };
                    commands.spawn((
                        Name::new("Fault arcs"),
                        FaultArcs(fault),
                        Mesh3d(assets.shapes[0].clone()),
                        MeshMaterial3d(material.clone()),
                        Transform::from_xyz(0.0, 0.0, ARC_Z).with_scale(Vec3::new(
                            stats.hull_reach(),
                            stats.hull_reach(),
                            1.0,
                        )),
                        fault.light(),
                        shines_by_itself(),
                        ChildOf(ship),
                    ));
                }
                (false, Some((arcs, ..))) => commands.entity(arcs).despawn(),
                (true, Some(_)) | (false, None) => {}
            }
        }
    }
}

/// The arcs jump between their shapes, and their light flickers with them.
fn crackle(
    time: Res<Time>,
    assets: Res<ArcAssets>,
    mut arcs: Query<(Entity, &FaultArcs, &mut Mesh3d, &mut LightPool)>,
) {
    let step = (time.elapsed_secs() * ARC_HZ) as u32;
    for (entity, FaultArcs(fault), mut mesh, mut light) in &mut arcs {
        let mut random = decoration_random(entity.index_u32() ^ step.wrapping_mul(0x2545_F491) | 1);
        let shape = &assets.shapes[(random() * ARC_SHAPES as f32) as usize % assets.shapes.len()];
        if mesh.0 != *shape {
            mesh.0 = shape.clone();
        }
        light.brightness = fault.light().brightness * (0.3 + 0.7 * random());
    }
}

/// Short bolts across a hull that reaches 1 m fore and aft, about a third as wide.
fn hull_arcs(seed: u32) -> Mesh {
    let mut random = decoration_random(seed.wrapping_mul(0x9e37_79b9) | 1);
    let bolts: Vec<Vec<Vec2>> = (0..6)
        .map(|_| {
            let mut on_hull = || Vec2::new((random() - 0.5) * 0.8, (random() - 0.5) * 1.8);
            let (start, end) = (on_hull(), on_hull());
            bolt(
                start,
                start + (end - start).clamp_length_max(0.8),
                6,
                &mut random,
            )
        })
        .collect();
    ribbons(&bolts, 0.018)
}

/// The lightning of a pulse that reaches 1 m: bolts from its middle out to its edge, some
/// forking.
pub(crate) fn pulse_lightning(seed: u32) -> Mesh {
    const BOLTS: u32 = 11;
    let mut random = decoration_random(seed | 1);
    let mut bolts = Vec::new();
    for index in 0..BOLTS {
        let angle = (index as f32 + random() * 0.8) / BOLTS as f32 * std::f32::consts::TAU;
        let main = bolt(
            Vec2::from_angle(angle) * 0.06,
            Vec2::from_angle(angle) * (0.75 + 0.23 * random()),
            10,
            &mut random,
        );
        if random() < 0.7 {
            let fork = main[main.len() / 2];
            let end = fork + Vec2::from_angle(angle + (random() - 0.5) * 1.6) * 0.3;
            bolts.push(bolt(fork, end, 5, &mut random));
        }
        bolts.push(main);
    }
    ribbons(&bolts, 0.007)
}

/// A jagged line from `start` to `end`.
fn bolt(start: Vec2, end: Vec2, segments: u32, random: &mut impl FnMut() -> f32) -> Vec<Vec2> {
    let across = (end - start).perp() / segments as f32;
    (0..=segments)
        .map(|index| {
            let along = start.lerp(end, index as f32 / segments as f32);
            let jag = if index == 0 || index == segments {
                0.0
            } else {
                (random() - 0.5) * 2.2
            };
            along + across * jag
        })
        .collect()
}

/// `lines` as flat ribbons in the plane, `half_width` to each side at their start, tapering
/// to a point.
fn ribbons(lines: &[Vec<Vec2>], half_width: f32) -> Mesh {
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    for line in lines {
        let first = positions.len() as u32;
        for (index, point) in line.iter().enumerate() {
            let before = line[index.saturating_sub(1)];
            let after = line[(index + 1).min(line.len() - 1)];
            let taper = 1.0 - index as f32 / (line.len() - 1) as f32;
            let side = (after - before).normalize_or_zero().perp() * half_width * taper;
            positions.push((point + side).extend(0.0).to_array());
            positions.push((point - side).extend(0.0).to_array());
        }
        for segment in 0..line.len() as u32 - 1 {
            let left = first + segment * 2;
            indices.extend([left, left + 1, left + 2, left + 1, left + 3, left + 2]);
        }
    }
    let normals = vec![[0.0, 0.0, 1.0]; positions.len()];
    let uvs = vec![[0.0, 0.0]; positions.len()];
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, uvs)
    .with_inserted_indices(Indices::U32(indices))
}
