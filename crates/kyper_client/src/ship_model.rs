//! Ship models, built from the modules (`docs/PLAN.md` §11.4): each module's CAD model
//! (`tools/cad/kyper_cad/modules.py`) where the sim's [`ShipStats`] lays it out, with its
//! livery, its glowing parts and the fill strips on the cargo pods; a pair of jet pods on
//! each jet mount; and the thruster layout at the engines, the bow and the stern.

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology, VertexAttributeValues},
    prelude::*,
};
use kyper_sim::fitting::{Bow, Core, Engine, Jets, Module};
use kyper_sim::prelude::*;
use kyper_sim::ship_stats::{BreakablePart, EngineWing, JetMount, nozzle_swing};

use crate::assets::AssetFiles;
use crate::lighting::{
    Finish, ModelTexture, PreviewMaterial, SceneBuffers, SceneMaterial, SightFog,
    model_scene_material, preview_material,
};
use crate::models::{CargoFill, ModuleModelMeshes, load_module_model};
use crate::render::SUBSTANCE_COLOR;
use crate::thruster::Thruster;

pub fn plugin(app: &mut App) {
    app.init_resource::<ShipModelAssets>();
}

/// Models and materials every ship shares: lit by the match's lighting, or (the base
/// station's preview) by Bevy's.
#[derive(Resource)]
pub struct ShipModelAssets<M: Material = SceneMaterial> {
    /// Team paint on a ship without a livery.
    paint: Handle<M>,
    engine_glow: Handle<M>,
    core_glow: Handle<M>,
    cargo_fill: Handle<M>,
    /// White, for the models' vertex colours; their vertices bring their finishes too.
    model_body: Handle<M>,
    /// What glows on a ship, gone dark.
    unlit_glow: Handle<M>,
    /// All of a broken part: burnt nearly black, its glow out.
    pub scorched: Handle<M>,
    /// In [`Module::ALL`]'s order; `None` where a model failed to load: a plain prism of
    /// the module's outline stands in.
    models: [Option<ModuleModel>; Module::ALL.len()],
    /// The left and the right flank's engine wing, from the frame at `x = 0` to the engine's
    /// centre 1 m out.
    engine_wings: [Option<ModuleModel>; 2],
}

const ENGINE_WING_FILES: [&str; 2] = ["engine_wing_left.glb", "engine_wing_right.glb"];

/// A module's CAD model, uploaded.
struct ModuleModel {
    body: Handle<Mesh>,
    team_paint: Option<Handle<Mesh>>,
    glow: Option<Handle<Mesh>>,
    /// Kept on the CPU: each ship's strips are baked into its own frame, where they grow.
    cargo_fill: Option<Mesh>,
}

impl ModuleModel {
    fn load(asset_files: &AssetFiles, file_name: &str, meshes: &mut Assets<Mesh>) -> Option<Self> {
        let ModuleModelMeshes {
            body,
            team_paint,
            glow,
            cargo_fill,
        } = load_module_model(asset_files, file_name)?;
        Some(Self {
            body: meshes.add(body),
            team_paint: team_paint.map(|mesh| meshes.add(mesh)),
            glow: glow.map(|mesh| meshes.add(mesh)),
            cargo_fill,
        })
    }
}

fn file_name(module: Module) -> &'static str {
    match module {
        Module::Bow(Bow::Basic) => "bow_basic.glb",
        Module::Bow(Bow::Ram) => "bow_ram.glb",
        Module::Bow(Bow::Scanner) => "bow_scanner.glb",
        Module::Bow(Bow::Salvage) => "bow_salvage.glb",
        Module::Core(Core::Basic) => "core_basic.glb",
        Module::Core(Core::Large) => "core_large.glb",
        Module::Core(Core::Fusion) => "core_fusion.glb",
        Module::Frame => "frame.glb",
        Module::CargoPod => "cargo_pod.glb",
        Module::Stern => "stern.glb",
        Module::Engine(Engine::Small) => "engine_small.glb",
        Module::Engine(Engine::Large) => "engine_large.glb",
        Module::Engine(Engine::Double) => "engine_double.glb",
        Module::Engine(Engine::Vectored) => "engine_vectored.glb",
        Module::Jets(Jets::Basic) => "jets_basic.glb",
        Module::Jets(Jets::Strong) => "jets_strong.glb",
        Module::Jets(Jets::Vectored) => "jets_vectored.glb",
    }
}

impl<M: Material> ShipModelAssets<M> {
    /// With materials made by `material` from a base colour and a glow.
    fn new(
        world: &mut World,
        mut material: impl FnMut(&mut Assets<M>, Color, LinearRgba) -> Handle<M>,
    ) -> Self {
        let asset_files = world.resource::<AssetFiles>().clone();
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let models = Module::ALL
            .map(|module| ModuleModel::load(&asset_files, file_name(module), &mut meshes));
        let engine_wings = ENGINE_WING_FILES
            .map(|file_name| ModuleModel::load(&asset_files, file_name, &mut meshes));
        let mut materials = world.resource_mut::<Assets<M>>();
        let mut glowing = |color: Color| {
            let glow = color.to_linear() * GLOW_BRIGHTNESS;
            material(&mut materials, Color::BLACK, glow)
        };
        let engine_glow = glowing(ENGINE_GLOW_COLOR);
        let core_glow = glowing(CORE_GLOW_COLOR);
        let cargo_fill = glowing(SUBSTANCE_COLOR);
        let paint = Color::srgb(0.62, 0.64, 0.68);
        Self {
            paint: material(&mut materials, paint, LinearRgba::BLACK),
            engine_glow,
            core_glow,
            cargo_fill,
            unlit_glow: material(&mut materials, UNLIT_GLOW_COLOR, LinearRgba::BLACK),
            model_body: material(&mut materials, Color::WHITE, LinearRgba::BLACK),
            scorched: material(&mut materials, SCORCHED_COLOR, LinearRgba::BLACK),
            models,
            engine_wings,
        }
    }

    fn model(&self, module: Module) -> Option<&ModuleModel> {
        let index = Module::ALL
            .iter()
            .position(|&candidate| candidate == module)
            .expect("every module is in ALL");
        self.models[index].as_ref()
    }

    /// What the glowing pieces of `module` are made of on a ship that is flown.
    fn glow(&self, module: Module) -> &Handle<M> {
        match module {
            Module::Core(_) => &self.core_glow,
            Module::Bow(_)
            | Module::Frame
            | Module::CargoPod
            | Module::Stern
            | Module::Engine(_)
            | Module::Jets(_) => &self.engine_glow,
        }
    }

    fn paint<'a>(&'a self, finish: ShipFinish<'a, M>) -> &'a Handle<M> {
        match finish {
            ShipFinish::Livery(livery) => livery,
            ShipFinish::Derelict => &self.paint,
        }
    }

    /// Puts `module`'s model on `entity` as children at `transform`, to be
    /// scorched when `part` of the ship breaks. Not its cargo fill: only a ship has a hold to
    /// show.
    fn insert_module(
        &self,
        entity: &mut EntityCommands,
        module: Module,
        finish: ShipFinish<M>,
        transform: Transform,
        part: Option<usize>,
    ) {
        if let Some(model) = self.model(module) {
            self.insert_model(entity, model, self.glow(module), finish, transform, part);
        }
    }

    fn insert_model(
        &self,
        entity: &mut EntityCommands,
        model: &ModuleModel,
        glow_material: &Handle<M>,
        finish: ShipFinish<M>,
        transform: Transform,
        part: Option<usize>,
    ) {
        entity.with_children(|parent| {
            let mut spawn_part = |mesh: &Handle<Mesh>, material: &Handle<M>| {
                let mut child = parent.spawn((
                    ShipModelPart,
                    Mesh3d(mesh.clone()),
                    MeshMaterial3d(material.clone()),
                    transform,
                ));
                if let Some(part) = part {
                    child.insert(BreakablePartModel {
                        part,
                        whole: material.clone(),
                    });
                }
            };
            spawn_part(&model.body, &self.model_body);
            if let Some(team_paint) = &model.team_paint {
                spawn_part(team_paint, self.paint(finish));
            }
            if let Some(glow) = &model.glow {
                let glow_material = match finish {
                    ShipFinish::Livery(_) => glow_material,
                    ShipFinish::Derelict => &self.unlit_glow,
                };
                spawn_part(glow, glow_material);
            }
        });
    }
}

impl FromWorld for ShipModelAssets<PreviewMaterial> {
    fn from_world(world: &mut World) -> Self {
        let model_texture = world.resource::<ModelTexture>().clone();
        Self::new(world, |materials, base_color, emissive| {
            let base = Finish::HULL.apply(StandardMaterial {
                base_color,
                emissive,
                ..default()
            });
            materials.add(preview_material(base, &model_texture))
        })
    }
}

impl FromWorld for ShipModelAssets {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let model_texture = world.resource::<ModelTexture>().clone();
        Self::new(world, |materials, base_color, emissive| {
            let base = Finish::HULL.apply(StandardMaterial {
                base_color,
                emissive,
                ..default()
            });
            materials.add(model_scene_material(
                &scene_buffers,
                base,
                &model_texture,
                SightFog::Fogged,
            ))
        })
    }
}

/// How the modules of a ship are finished.
#[derive(Debug)]
pub enum ShipFinish<'a, M: Material = SceneMaterial> {
    /// Team paint in the livery, and engines, jets and reactor glowing.
    Livery(&'a Handle<M>),
    /// Bare paint, and everything dark: nobody flies it any more.
    Derelict,
}

impl<M: Material> Clone for ShipFinish<'_, M> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<M: Material> Copy for ShipFinish<'_, M> {}

/// A child of a ship (or derelict ship) that is part of its model, so it can be rebuilt
/// when the ship's modules change.
#[derive(Component)]
pub struct ShipModelPart;

/// The piece of a ship's model that shows one of its [`ShipStats::breakable_parts`].
#[derive(Component)]
pub struct BreakablePartModel<M: Material = SceneMaterial> {
    pub part: usize,
    /// Its material while the part isn't broken.
    pub whole: Handle<M>,
}

/// How bright engines, reactors and cargo fills glow, in multiples of their colour.
const GLOW_BRIGHTNESS: f32 = 2.5;
const ENGINE_GLOW_COLOR: Color = Color::srgb(1.0, 0.55, 0.25);
/// The glow of a ship's reactor, on its icon too.
pub(crate) const CORE_GLOW_COLOR: Color = Color::srgb(0.4, 1.0, 0.8);

const UNLIT_GLOW_COLOR: Color = Color::srgb(0.03, 0.03, 0.035);
/// Over the models' vertex colours.
const SCORCHED_COLOR: Color = Color::srgb(0.16, 0.14, 0.13);

/// How tall (m) the prism stands that stands in for a module whose model is missing.
const PLACEHOLDER_HEIGHT: f32 = 0.2;

/// What of a ship its model shows, and where: all of it, except at the base station, where a
/// ship is drawn while it lacks parts.
#[derive(Debug, Clone, PartialEq)]
pub struct ShipModelLayout {
    pub modules: Vec<PlacedModule>,
    pub engine_wings: Vec<EngineWing>,
    pub jet_mounts: Vec<JetMount>,
    /// [`ShipStats::breakable_parts`], whose pieces of the model can be scorched.
    pub breakable_parts: Vec<BreakablePart>,
}

impl ShipModelLayout {
    /// Which of the breakable parts the `module` centred at `centre` is.
    fn breakable_part_at(&self, module: Module, centre: Vec2) -> Option<usize> {
        self.breakable_parts
            .iter()
            .position(|part| part.module == module && part.centre == centre)
    }
}

impl From<&ShipStats> for ShipModelLayout {
    fn from(stats: &ShipStats) -> Self {
        Self {
            modules: stats.modules.clone(),
            engine_wings: stats.engine_wings.clone(),
            jet_mounts: stats.jet_mounts.to_vec(),
            breakable_parts: stats.breakable_parts.clone(),
        }
    }
}

/// Puts the modules' models on `entity` as children, in this `finish`.
pub fn insert_ship_model<M: Material>(
    entity: &mut EntityCommands,
    layout: &ShipModelLayout,
    modules: &ModuleConfig,
    assets: &ShipModelAssets<M>,
    finish: ShipFinish<M>,
    meshes: &mut Assets<Mesh>,
) {
    entity.insert_if_new(Visibility::default());
    let built_sizes = ModuleConfig::default();
    let pods = layout
        .modules
        .iter()
        .filter(|placed| placed.module == Module::CargoPod)
        .count();
    let mut pod_index = 0;
    for placed in &layout.modules {
        // The models are built to the default sizes.
        let scale = placed.size / built_sizes.spec(placed.module).size;
        let transform =
            Transform::from_translation(placed.centre.extend(0.0)).with_scale(scale.extend(1.0));
        let Some(model) = assets.model(placed.module) else {
            entity.with_child((
                ShipModelPart,
                Mesh3d(meshes.add(prism(&placed.outline(modules), PLACEHOLDER_HEIGHT))),
                MeshMaterial3d(assets.paint(finish).clone()),
                Transform::default(),
            ));
            continue;
        };
        let part = layout.breakable_part_at(placed.module, placed.centre);
        assets.insert_module(entity, placed.module, finish, transform, part);
        if let Some(fill) = &model.cargo_fill {
            // In ship space: it grows from its left end.
            let strip = fill.clone().transformed_by(transform);
            let (min, max) = mesh_bounds(&strip);
            entity.with_children(|parent| {
                let mut strip = parent.spawn((
                    ShipModelPart,
                    CargoFill::new(pod_index, pods, min, max),
                    Mesh3d(meshes.add(strip)),
                    MeshMaterial3d(assets.cargo_fill.clone()),
                    Visibility::Hidden,
                ));
                if let Some(part) = part {
                    strip.insert(BreakablePartModel {
                        part,
                        whole: assets.cargo_fill.clone(),
                    });
                }
            });
            pod_index += 1;
        }
    }
    for wing in &layout.engine_wings {
        let span = wing.tip.x - wing.root.x;
        let [left, right] = &assets.engine_wings;
        if let Some(model) = if span < 0.0 { left } else { right } {
            let transform = Transform::from_translation(wing.root.extend(0.0))
                .with_scale(Vec3::new(span.abs(), 1.0, 1.0));
            let part = layout
                .modules
                .iter()
                .find(|placed| placed.centre == wing.tip)
                .and_then(|engine| layout.breakable_part_at(engine.module, engine.centre));
            assets.insert_model(entity, model, &assets.engine_glow, finish, transform, part);
        }
    }
    for mount in &layout.jet_mounts {
        insert_jet_pair(
            entity,
            assets,
            mount.jets,
            finish,
            mount.centre,
            mount.width,
            layout.breakable_part_at(Module::Jets(mount.jets), mount.centre),
        );
    }
}

/// A jet pod on each flank of a hull `width` (m) wide at `centre`. The model is the right
/// one; the left one is it turned half round.
fn insert_jet_pair<M: Material>(
    entity: &mut EntityCommands,
    assets: &ShipModelAssets<M>,
    jets: Jets,
    finish: ShipFinish<M>,
    centre: Vec2,
    width: f32,
    part: Option<usize>,
) {
    for (side, turn) in [(1.0, 0.0), (-1.0, std::f32::consts::PI)] {
        let flank = centre + Vec2::X * side * width / 2.0;
        let transform = Transform::from_translation(flank.extend(0.0))
            .with_rotation(Quat::from_rotation_z(turn));
        assets.insert_module(entity, Module::Jets(jets), finish, transform, part);
    }
}

/// Puts one module's model on `entity`, round its origin, its longer side `length` (m)
/// long: what a pickup of it shows. Jets come as their pair, back to back.
pub fn insert_module_pickup(
    entity: &mut EntityCommands,
    module: Module,
    modules: &ModuleConfig,
    assets: &ShipModelAssets,
    livery: &Handle<SceneMaterial>,
    length: f32,
) {
    let scale = length / modules.spec(module).size.max_element();
    entity.insert_if_new(Visibility::default());
    entity.with_children(|parent| {
        let mut model = parent.spawn((
            Transform::from_scale(Vec3::splat(scale)),
            Visibility::default(),
        ));
        match module {
            Module::Jets(jets) => {
                insert_jet_pair(
                    &mut model,
                    assets,
                    jets,
                    ShipFinish::Livery(livery),
                    Vec2::ZERO,
                    0.0,
                    None,
                );
            }
            Module::Bow(_)
            | Module::Core(_)
            | Module::Frame
            | Module::CargoPod
            | Module::Stern
            | Module::Engine(_) => {
                assets.insert_module(
                    &mut model,
                    module,
                    ShipFinish::Livery(livery),
                    Transform::default(),
                    None,
                );
            }
        }
    });
}

/// The corners of the box round `mesh`.
fn mesh_bounds(mesh: &Mesh) -> (Vec3, Vec3) {
    let Some(VertexAttributeValues::Float32x3(positions)) =
        mesh.attribute(Mesh::ATTRIBUTE_POSITION)
    else {
        return (Vec3::ZERO, Vec3::ZERO);
    };
    positions
        .iter()
        .map(|&position| Vec3::from(position))
        .fold((Vec3::MAX, Vec3::MIN), |(min, max), position| {
            (min.min(position), max.max(position))
        })
}

/// How far (m) strong and vectored jets stand out from their mount's flank (`strong_jets`,
/// `vectored_jets` in `modules.py`); basic ones sit flush.
const JET_REACH: f32 = 0.16;

/// The nozzles of a ship: the main nozzles at the aft end of each engine (two on a
/// double one; a vectored one's swivels), retros at the bow's nose and side jets on the flanks of the jet mounts, as
/// the sim's thrust comes from them.
pub fn thruster_layout(stats: &ShipStats, modules: &ModuleConfig) -> Vec<Thruster> {
    let mut layout = Vec::new();
    for placed in &stats.modules {
        let half = placed.size / 2.0;
        let spec = modules.spec(placed.module);
        match placed.module {
            Module::Engine(_) => {
                let offsets = spec.main_nozzles.offsets().into_iter();
                layout.extend(offsets.map(|x| Thruster {
                    position: placed.centre + Vec2::new(x, -half.y),
                    exhaust: Vec2::NEG_Y,
                    size: spec.main_nozzles.flame(),
                    gimbal: nozzle_swing(spec.lateral_thrust, spec.forward_thrust),
                    part: stats.breakable_part_at(placed.module, placed.centre),
                }));
            }
            Module::Bow(_) => {
                let nose = half.x * spec.nose;
                // The bow's jets feed them.
                let [jets, _] = &stats.jet_mounts;
                let part = stats.breakable_part_at(Module::Jets(jets.jets), jets.centre);
                layout.extend([-nose, nose].map(|x| Thruster {
                    position: placed.centre + Vec2::new(x, half.y),
                    exhaust: Vec2::Y,
                    size: 0.3,
                    gimbal: 0.0,
                    part,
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
            Jets::Strong | Jets::Vectored => mount.width / 2.0 + JET_REACH,
        };
        let spec = modules.spec(Module::Jets(mount.jets));
        layout.extend([Vec2::NEG_X, Vec2::X].map(|exhaust| Thruster {
            position: mount.centre + exhaust * reach,
            exhaust,
            size,
            gimbal: nozzle_swing(spec.forward_thrust, spec.lateral_thrust),
            part: stats.breakable_part_at(Module::Jets(mount.jets), mount.centre),
        }));
    }
    layout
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
    use kyper_sim::fitting::{Segment, Spine};
    use kyper_sim::ship_stats::{EngineWing, FLAME_FLICKER, FLAME_LENGTH, FLAME_WIDTH};

    /// Every module has a model, built to its module's footprint (armour, latches and
    /// nozzles may stand a little proud of it), low enough for the turret to turn over it,
    /// with team paint for the player's colour.
    #[test]
    fn module_models_fit_their_modules() {
        let modules = ModuleConfig::default();
        for module in Module::ALL {
            let model = load_module_model(&AssetFiles::Embedded, file_name(module))
                .expect("the model loads");
            let (min, max) = mesh_bounds(&model.body);
            assert!(min.z > -0.16 && max.z < 0.36, "{module:?}: {min} {max}");
            let glows = matches!(
                module,
                Module::Engine(_) | Module::Jets(_) | Module::Core(Core::Large | Core::Fusion)
            );
            assert_eq!(model.glow.is_some(), glows, "{module:?}'s glow");
            assert_eq!(
                model.cargo_fill.is_some(),
                module == Module::CargoPod,
                "{module:?}'s fill strip"
            );
            if let Module::Jets(_) = module {
                // One pod, from the flank outwards.
                assert!(min.x > -0.01 && max.x < JET_REACH + 0.03, "{min} {max}");
                continue;
            }
            assert!(model.team_paint.is_some(), "{module:?} wears the livery");
            let half = modules.spec(module).size / 2.0;
            let proud = Vec2::splat(0.03);
            assert!(
                min.xy().cmpge(-half - proud).all() && max.xy().cmple(half + proud).all(),
                "{module:?} of {half}: {min} {max}"
            );
            assert!(
                (max.xy() - min.xy())
                    .cmpge(modules.spec(module).size * 0.9)
                    .all(),
                "{module:?} fills its footprint: {min} {max}"
            );
        }
    }

    /// The wings' models reach from the frame to the engine's centre, as the sim outlines
    /// them, so what is hit is what is seen.
    #[test]
    fn engine_wing_models_match_the_sims_outline() {
        for (file_name, side) in ENGINE_WING_FILES.into_iter().zip([-1.0, 1.0]) {
            let model =
                load_module_model(&AssetFiles::Embedded, file_name).expect("the model loads");
            assert!(model.team_paint.is_some(), "{file_name} wears the livery");
            let (min, max) = mesh_bounds(&model.body);
            assert!(min.z > -0.01 && max.z < 0.2, "{file_name}: {min} {max}");
            let outline = EngineWing {
                root: Vec2::ZERO,
                tip: Vec2::X * side,
            }
            .outline();
            let corners = |pick: fn(Vec2, Vec2) -> Vec2| outline.iter().copied().reduce(pick);
            let (low, high) = (corners(Vec2::min).unwrap(), corners(Vec2::max).unwrap());
            assert!(
                (min.xy() - low).abs().max_element() < 0.03
                    && (max.xy() - high).abs().max_element() < 0.03,
                "{file_name}: {min} {max} for {low} {high}"
            );
        }
    }

    /// No engine's flame touches a module at full fire, however its nozzle swings, whatever
    /// sits behind it.
    #[test]
    fn engine_flames_clear_the_ship() {
        let modules = ModuleConfig::default();
        let heavy = StockFitting::Heavy.fitting().spine().clone();
        for engine in Engine::ALL {
            let framed = Segment::frame(Some(engine));
            for (core, aft) in [
                (Core::Basic, vec![]),
                (Core::Basic, vec![Segment::CargoPod, Segment::CargoPod]),
                (Core::Fusion, vec![framed]),
                (Core::Large, vec![framed, framed, Segment::CargoPod]),
            ] {
                let spine = Spine {
                    fore: vec![framed],
                    core,
                    aft,
                    ..heavy.clone()
                };
                let stats = ShipStats::of_spine(&spine, &modules);
                let mains = thruster_layout(&stats, &modules)
                    .into_iter()
                    .filter(|thruster| thruster.exhaust == Vec2::NEG_Y);
                for thruster in mains {
                    let length = thruster.size * FLAME_LENGTH * (1.0 + FLAME_FLICKER);
                    let half_width = thruster.size * FLAME_WIDTH / 2.0;
                    for swing in [-1.0, -0.5, 0.0, 0.5, 1.0] {
                        let turn = Vec2::from_angle(swing * thruster.gimbal);
                        for step in 1..=20 {
                            let along = step as f32 / 20.0;
                            for edge in [-1.0, 1.0] {
                                let across = edge * half_width * (1.0 - along);
                                let point = thruster.position
                                    + turn.rotate(Vec2::new(across, -along * length));
                                // Its own engine is ahead of its nozzle.
                                let hit = stats.modules.iter().find(|placed| {
                                    let area = Rect::from_center_size(placed.centre, placed.size);
                                    area.min.y < thruster.position.y - 1e-3 && area.contains(point)
                                });
                                assert!(hit.is_none(), "{thruster:?} on {spine:?}: {hit:?}");
                            }
                        }
                    }
                }
            }
        }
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
    fn a_double_engine_has_two_main_nozzles() {
        let modules = ModuleConfig::default();
        let mut spine = StockFitting::Light.fitting().spine().clone();
        spine.stern.engine = Some(Engine::Double);
        let layout = thruster_layout(&ShipStats::of_spine(&spine, &modules), &modules);
        let mains: Vec<f32> = layout
            .iter()
            .filter(|thruster| thruster.exhaust == Vec2::NEG_Y)
            .map(|thruster| thruster.position.x)
            .collect();
        assert!(
            matches!(mains[..], [left, right] if left < 0.0 && right == -left),
            "{mains:?}"
        );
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
