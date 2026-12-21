//! Ship models, built from the modules (`docs/PLAN.md` §11.4): a placeholder box per
//! module (the bow a wedge) where the sim's [`ShipStats`] lays it out, or its CAD model
//! where it has one (the ram bow, `tools/cad/kyper_cad/bow.py`); glowing engine cores,
//! fill strips on the cargo pods, and the thruster layout at the engines, the bow and the
//! stern.

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::fitting::{Bow, Core, Engine, Jets, Module};
use kyper_sim::prelude::*;

use crate::lighting::{Finish, SceneBuffers, SceneMaterial, SightFog, scene_material};
use crate::models::{CargoFill, ModuleModelMeshes, load_module_model};
use crate::render::CRYSTAL_COLOR;
use crate::thruster::Thruster;

pub fn plugin(app: &mut App) {
    app.init_resource::<ShipModelAssets>();
}

/// Materials every ship model shares: lit by the match's lighting, or (the base station's
/// preview) by Bevy's.
#[derive(Resource)]
pub struct ShipModelAssets<M: Material = SceneMaterial> {
    paint: Handle<M>,
    engine_glow: Handle<M>,
    cargo_fill: Handle<M>,
    /// White, for the CAD models' vertex colours.
    model_body: Handle<M>,
    /// `None` if it failed to load: the placeholder wedge stands in.
    ram_bow: Option<ModuleModel>,
}

/// A module's CAD model, uploaded.
struct ModuleModel {
    body: Handle<Mesh>,
    team_paint: Option<Handle<Mesh>>,
}

impl ModuleModel {
    fn load(file_name: &str, meshes: &mut Assets<Mesh>) -> Option<Self> {
        let ModuleModelMeshes { body, team_paint } = load_module_model(file_name)?;
        Some(Self {
            body: meshes.add(body),
            team_paint: team_paint.map(|mesh| meshes.add(mesh)),
        })
    }
}

/// The footprint (m) `tools/cad/kyper_cad/bow.py` builds the ram bow to: the default
/// `ModuleConfig::ram_bow` size. Placed, it is stretched to the spec's size.
const RAM_BOW_MODEL_SIZE: Vec2 = Vec2::new(1.2, 0.9);
const RAM_BOW_FILE: &str = "ram_bow.glb";

impl FromWorld for ShipModelAssets<StandardMaterial> {
    fn from_world(world: &mut World) -> Self {
        let ram_bow = ModuleModel::load(RAM_BOW_FILE, &mut world.resource_mut::<Assets<Mesh>>());
        let mut materials = world.resource_mut::<Assets<StandardMaterial>>();
        let mut emissive = |emissive: LinearRgba| {
            materials.add(StandardMaterial {
                base_color: Color::BLACK,
                emissive,
                ..default()
            })
        };
        Self {
            engine_glow: emissive(
                Color::srgb(1.0, 0.55, 0.25).to_linear() * ENGINE_GLOW_BRIGHTNESS,
            ),
            cargo_fill: emissive(CRYSTAL_COLOR.to_linear() * CARGO_FILL_BRIGHTNESS),
            paint: materials.add(Finish::HULL.apply(Color::srgb(0.62, 0.64, 0.68).into())),
            model_body: materials.add(Finish::HULL.apply(Color::WHITE.into())),
            ram_bow,
        }
    }
}

impl FromWorld for ShipModelAssets {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let ram_bow = ModuleModel::load(RAM_BOW_FILE, &mut world.resource_mut::<Assets<Mesh>>());
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        let mut lit = |base_color: Color, emissive: LinearRgba| {
            let base = Finish::HULL.apply(StandardMaterial {
                base_color,
                emissive,
                ..default()
            });
            materials.add(scene_material(&scene_buffers, base, SightFog::Fogged))
        };
        Self {
            paint: lit(Color::srgb(0.62, 0.64, 0.68), LinearRgba::BLACK),
            engine_glow: lit(
                Color::BLACK,
                Color::srgb(1.0, 0.55, 0.25).to_linear() * ENGINE_GLOW_BRIGHTNESS,
            ),
            cargo_fill: lit(
                Color::BLACK,
                CRYSTAL_COLOR.to_linear() * CARGO_FILL_BRIGHTNESS,
            ),
            model_body: lit(Color::WHITE, LinearRgba::BLACK),
            ram_bow,
        }
    }
}

/// A child of a ship (or derelict ship) that is part of its model, so it can be rebuilt
/// when the ship's modules change.
#[derive(Component)]
pub struct ShipModelPart;

const ENGINE_GLOW_BRIGHTNESS: f32 = 2.5;
const CARGO_FILL_BRIGHTNESS: f32 = 2.5;

/// How tall (m) a module's box stands. The core is as tall as the turret's seat
/// (`models::SHIP_TURRET_SEAT`), which sits on it.
fn height(module: Module) -> f32 {
    match module {
        Module::Core(_) => 0.24,
        Module::CargoPod => 0.3,
        Module::Bow(_) | Module::Stern => 0.2,
        Module::Frame => 0.16,
        Module::Engine(_) => 0.22,
        Module::Jets(_) => 0.14,
    }
}

/// Puts the modules' meshes on `entity` as children. The bow and the core wear `livery`
/// (the player's colour) if there is one.
pub fn insert_ship_model<M: Material>(
    entity: &mut EntityCommands,
    stats: &ShipStats,
    modules: &ModuleConfig,
    assets: &ShipModelAssets<M>,
    livery: Option<&Handle<M>>,
    meshes: &mut Assets<Mesh>,
) {
    entity.insert_if_new(Visibility::default());
    let pods = stats
        .modules
        .iter()
        .filter(|placed| placed.module == Module::CargoPod)
        .count();
    let mut pod_index = 0;
    for placed in &stats.modules {
        let height = height(placed.module);
        let model = match placed.module {
            Module::Bow(Bow::Ram) => assets
                .ram_bow
                .as_ref()
                .map(|model| (model, RAM_BOW_MODEL_SIZE)),
            Module::Bow(Bow::Basic)
            | Module::Core(_)
            | Module::Frame
            | Module::CargoPod
            | Module::Stern
            | Module::Engine(_)
            | Module::Jets(_) => None,
        };
        let livery_or_paint = match (placed.module, livery) {
            (Module::Bow(_) | Module::Core(_), Some(livery)) => livery,
            _ => &assets.paint,
        };
        match model {
            Some((model, built_size)) => {
                let transform = Transform::from_translation(placed.centre.extend(0.0))
                    .with_scale((placed.size / built_size).extend(1.0));
                entity.with_child((
                    ShipModelPart,
                    Mesh3d(model.body.clone()),
                    MeshMaterial3d(assets.model_body.clone()),
                    transform,
                ));
                if let Some(team_paint) = &model.team_paint {
                    entity.with_child((
                        ShipModelPart,
                        Mesh3d(team_paint.clone()),
                        MeshMaterial3d(livery_or_paint.clone()),
                        transform,
                    ));
                }
            }
            None => {
                let outline: Vec<Vec2> = placed
                    .outline(modules)
                    .into_iter()
                    .map(|corner| corner - placed.centre)
                    .collect();
                entity.with_child((
                    ShipModelPart,
                    Mesh3d(meshes.add(prism(&outline, height))),
                    MeshMaterial3d(livery_or_paint.clone()),
                    Transform::from_translation(placed.centre.extend(0.0)),
                ));
            }
        }
        match placed.module {
            Module::Engine(_) => {
                // The core, glowing in the nozzle at its aft end.
                let size = Vec3::new(placed.size.x * 0.6, 0.06, height * 0.6);
                let at = placed.centre - Vec2::Y * (placed.size.y / 2.0 + size.y / 2.0);
                entity.with_child((
                    ShipModelPart,
                    Mesh3d(meshes.add(Cuboid::from_size(size))),
                    MeshMaterial3d(assets.engine_glow.clone()),
                    Transform::from_translation(at.extend(height / 2.0)),
                ));
            }
            Module::CargoPod => {
                // A strip across the pod's top, in ship space: it grows from its left end.
                let half = Vec3::new(placed.size.x * 0.4, placed.size.y * 0.15, 0.01);
                let centre = placed.centre.extend(height + half.z);
                let strip = Mesh::from(Cuboid::from_size(half * 2.0)).translated_by(centre);
                entity.with_child((
                    ShipModelPart,
                    CargoFill::new(pod_index, pods, centre - half, centre + half),
                    Mesh3d(meshes.add(strip)),
                    MeshMaterial3d(assets.cargo_fill.clone()),
                    Visibility::Hidden,
                ));
                pod_index += 1;
            }
            Module::Core(Core::Large | Core::Fusion) => {
                // Reactor vents glowing along both flanks, clear of the turret on top.
                let size = Vec3::new(0.12, placed.size.y * 0.7, 0.02);
                let offset = placed.size.x / 2.0 - size.x;
                for side in [-1.0, 1.0] {
                    let at = placed.centre + Vec2::X * side * offset;
                    entity.with_child((
                        ShipModelPart,
                        Mesh3d(meshes.add(Cuboid::from_size(size))),
                        MeshMaterial3d(assets.engine_glow.clone()),
                        Transform::from_translation(at.extend(height + size.z / 2.0)),
                    ));
                }
            }
            Module::Bow(_)
            | Module::Core(Core::Basic)
            | Module::Frame
            | Module::Stern
            | Module::Jets(_) => {}
        }
    }
    // Strong jets stand out as a pod on each flank of their mount, vectored ones as a
    // round gimbal; basic ones sit flush.
    let pod_height = height(Module::Stern);
    for mount in &stats.jet_mounts {
        let pod = match mount.jets {
            Jets::Basic => continue,
            Jets::Strong => Mesh::from(Cuboid::new(JET_POD.x, JET_POD.y, pod_height)),
            Jets::Vectored => Cylinder::new(JET_POD.x / 2.0, pod_height)
                .mesh()
                .build()
                .rotated_by(Quat::from_rotation_x(std::f32::consts::FRAC_PI_2)),
        };
        let pod = meshes.add(pod);
        for side in [-1.0, 1.0] {
            let at = mount.centre + Vec2::X * side * (mount.width + JET_POD.x) / 2.0;
            entity.with_child((
                ShipModelPart,
                Mesh3d(pod.clone()),
                MeshMaterial3d(assets.paint.clone()),
                Transform::from_translation(at.extend(pod_height / 2.0)),
            ));
        }
    }
}

/// Width and length (m) of a jet pod on its mount's flank (a vectored one is round, as
/// wide as this).
const JET_POD: Vec2 = Vec2::new(0.16, 0.3);

/// One module's box (the bow a wedge) on its own, round the origin: a module pickup
/// (`render.rs`) is a small copy of it.
pub fn module_mesh(module: Module, modules: &ModuleConfig) -> Mesh {
    let placed = PlacedModule {
        module,
        centre: Vec2::ZERO,
        size: modules.spec(module).size,
    };
    prism(&placed.outline(modules), height(module))
}

/// The nozzles of a ship: a main nozzle at the aft end of each engine (a vectored one
/// swivels), retros at the bow's nose and side jets on the flanks of the jet mounts, as
/// the sim's thrust comes from them.
pub fn thruster_layout(stats: &ShipStats, modules: &ModuleConfig) -> Vec<Thruster> {
    let mut layout = Vec::new();
    for placed in &stats.modules {
        let half = placed.size / 2.0;
        let spec = modules.spec(placed.module);
        match placed.module {
            Module::Engine(engine) => layout.push(Thruster {
                position: placed.centre - Vec2::Y * half.y,
                exhaust: Vec2::NEG_Y,
                size: match engine {
                    Engine::Small => 0.6,
                    Engine::Large | Engine::Vectored => 1.0,
                },
                gimbal: gimbal(spec.lateral_thrust, spec.forward_thrust),
            }),
            Module::Bow(_) => {
                let nose = half.x * spec.nose;
                layout.extend([-nose, nose].map(|x| Thruster {
                    position: placed.centre + Vec2::new(x, half.y),
                    exhaust: Vec2::Y,
                    size: 0.3,
                    gimbal: 0.0,
                }));
            }
            Module::Core(_)
            | Module::Frame
            | Module::CargoPod
            | Module::Stern
            | Module::Jets(_) => {}
        }
    }
    for mount in &stats.jet_mounts {
        let size = match mount.jets {
            Jets::Basic => 0.35,
            Jets::Strong | Jets::Vectored => 0.6,
        };
        let reach = match mount.jets {
            Jets::Basic => mount.width / 2.0,
            Jets::Strong | Jets::Vectored => mount.width / 2.0 + JET_POD.x,
        };
        let spec = modules.spec(Module::Jets(mount.jets));
        layout.extend([Vec2::NEG_X, Vec2::X].map(|exhaust| Thruster {
            position: mount.centre + exhaust * reach,
            exhaust,
            size,
            gimbal: gimbal(spec.forward_thrust, spec.lateral_thrust),
        }));
    }
    layout
}

/// How far (rad) a nozzle swivels that turns `off_axis` of its `thrust` (N) aside: the angle
/// whose sine is that share. 0 for a fixed nozzle.
fn gimbal(off_axis: f32, thrust: f32) -> f32 {
    (off_axis / thrust.max(1e-6)).clamp(0.0, 1.0).asin()
}

/// A convex `outline` (counter-clockwise, round the origin) raised to `height`: its top
/// and its sides, which is all a top-down view sees.
pub(crate) fn prism(outline: &[Vec2], height: f32) -> Mesh {
    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut indices = Vec::new();
    // Top: a fan.
    for corner in outline {
        positions.push(corner.extend(height).to_array());
        normals.push([0.0, 0.0, 1.0]);
    }
    for index in 1..outline.len().saturating_sub(1) as u32 {
        indices.extend([0, index, index + 1]);
    }
    // Sides: a quad per edge, facing out.
    for (index, &start) in outline.iter().enumerate() {
        let end = outline[(index + 1) % outline.len()];
        let normal = (end - start).perp().normalize_or_zero() * -1.0;
        let base = positions.len() as u32;
        for corner in [
            start.extend(0.0),
            end.extend(0.0),
            end.extend(height),
            start.extend(height),
        ] {
            positions.push(corner.to_array());
            normals.push(normal.extend(0.0).to_array());
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }
    let count = positions.len();
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; count])
    .with_inserted_indices(Indices::U32(indices))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The ram bow's model is built to its module's footprint (armour may stand a little
    /// proud of it).
    #[test]
    fn the_ram_bow_model_fits_its_module() {
        assert_eq!(ModuleConfig::default().ram_bow.size, RAM_BOW_MODEL_SIZE);
        let model = load_module_model(RAM_BOW_FILE).expect("the ram bow model loads");
        assert!(model.team_paint.is_some(), "it wears the player's colour");
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(positions)) =
            model.body.attribute(Mesh::ATTRIBUTE_POSITION)
        else {
            panic!("no positions");
        };
        let (min, max) = positions
            .iter()
            .fold((Vec3::MAX, Vec3::MIN), |(min, max), &p| {
                (min.min(Vec3::from(p)), max.max(Vec3::from(p)))
            });
        let half = RAM_BOW_MODEL_SIZE / 2.0 + Vec2::splat(0.03);
        assert!(
            min.truncate().cmpge(-half).all() && max.truncate().cmple(half).all(),
            "{min} {max}"
        );
        assert!(min.z > -0.05 && max.z < 0.3, "{min} {max}");
    }

    /// The side faces point away from the middle.
    #[test]
    fn prism_sides_face_out() {
        let square = [
            Vec2::new(1.0, 1.0),
            Vec2::new(-1.0, 1.0),
            Vec2::new(-1.0, -1.0),
            Vec2::new(1.0, -1.0),
        ];
        let mesh = prism(&square, 0.5);
        let positions = mesh
            .attribute(Mesh::ATTRIBUTE_POSITION)
            .unwrap()
            .as_float3()
            .unwrap();
        let Some(bevy::mesh::VertexAttributeValues::Float32x3(normals)) =
            mesh.attribute(Mesh::ATTRIBUTE_NORMAL)
        else {
            panic!("normals");
        };
        for (position, normal) in positions.iter().zip(normals).skip(square.len()) {
            let outward = Vec2::new(position[0], position[1]);
            assert!(outward.dot(Vec2::new(normal[0], normal[1])) > 0.0);
        }
    }

    #[test]
    fn every_engine_has_a_main_nozzle() {
        let modules = ModuleConfig::default();
        let stats = ShipStats::new(&StockFitting::Heavy.fitting(), &modules);
        let mains = thruster_layout(&stats, &modules)
            .iter()
            .filter(|thruster| thruster.exhaust == Vec2::NEG_Y)
            .count();
        assert_eq!(mains, 3);
    }
}
