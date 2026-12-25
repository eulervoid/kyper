//! One material for everything drawn in the world (PLAN §7.4): Bevy's `StandardMaterial`,
//! lit by Bevy's lights and shadow maps, extended with the game's rules: the lamps blocked by
//! the cross-sections in the plane, every light dimmed by the fog clouds it crosses
//! (`scene_lighting.wesl`), fog of war, glimpse fading, the detail of
//! rock (`rock_surface.wesl`) and of the CAD models (`model_surface.wesl`),
//! the haze below the plane and overhangs cut away above what the view draws (`plane_depth.wesl`).

use bevy::{
    asset::{embedded_asset, embedded_path},
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::{
        render_resource::{AsBindGroup, ShaderType},
        storage::ShaderBuffer,
    },
    shader::ShaderRef,
};

use super::materials::shader;
use super::{ModelTexture, RockTextures, SceneBuffers};
use crate::glimpse::GlimpseLooks;
use crate::substances::VeinLooks;
use kyper_sim::substance::DepositKind;

/// Everything drawn in the world: ships, hazards, pickups, projectiles, rocks, derelicts
/// and their glowing bits (lamps, lenses, beams). Make one with [`scene_material`] or
/// [`rock_scene_material`].
pub type SceneMaterial = ExtendedMaterial<StandardMaterial, SceneExtension>;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "scene_material.wesl");
    embedded_asset!(app, "scene_prepass.wesl");
    app.add_plugins(MaterialPlugin::<SceneMaterial>::default())
        .add_systems(PostUpdate, update_scene_materials);
}

/// `base`, drawn by the game's rules. Glimpsed things fade by their `MeshTag`
/// (`crate::glimpse`), whatever `sight_fog` says.
pub fn scene_material(
    scene_buffers: &SceneBuffers,
    base: StandardMaterial,
    sight_fog: SightFog,
) -> SceneMaterial {
    ExtendedMaterial {
        base,
        extension: SceneExtension {
            params: SceneParams {
                glimpse: GlimpseLooks::default().shader_params(),
                sight_fog: sight_fog.shader_value(),
                surface: SceneSurface::Plain.shader_value(),
                cutaway: Cutaway::Never.shader_value(),
                veins: VeinParams::new(RockVeins::None, &VeinLooks::default()),
            },
            rock_grain: None,
            rock_cells: None,
            rock_cell_slopes: None,
            rock_nodules: None,
            model_texture: None,
            slice_lamps: scene_buffers.slice_lamps.clone(),
            slice_rows: scene_buffers.slice_rows.clone(),
            fog_clouds: scene_buffers.fog_clouds.clone(),
            cutaway: scene_buffers.cutaway.clone(),
        },
    }
}

/// What shows on a rock's surface of the substance that runs through it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RockVeins {
    None,
    /// `richness` times as much as `VeinLooks` says.
    Of {
        kind: DepositKind,
        richness: f32,
    },
}

/// [`RockVeins`] and the [`VeinLooks`] they are drawn with, as the shader reads them. Must
/// match `VeinParams` in `vein_surface.wesl`.
#[derive(ShaderType, Clone, PartialEq)]
struct VeinParams {
    /// 0 for none, or which substance.
    kind: u32,
    /// How much of it there is, against the looks below.
    richness: f32,
    width: f32,
    coverage: f32,
    shard_share: f32,
    sheen: f32,
}

impl VeinParams {
    fn new(veins: RockVeins, looks: &VeinLooks) -> Self {
        let (kind, richness) = match veins {
            RockVeins::None => (0, 0.0),
            RockVeins::Of { kind, richness } => {
                let kind = match kind {
                    DepositKind::Brack => 1,
                    DepositKind::Halcene => 2,
                    DepositKind::Morvane => 3,
                };
                (kind, richness)
            }
        };
        Self {
            kind,
            richness,
            width: looks.width,
            coverage: looks.coverage,
            shard_share: looks.shard_share,
            sheen: looks.sheen,
        }
    }

    /// The same veins, drawn with `looks`.
    fn with_looks(&self, looks: &VeinLooks) -> Self {
        Self {
            kind: self.kind,
            richness: self.richness,
            ..Self::new(RockVeins::None, looks)
        }
    }
}

/// `base` with a rock's surface (`SceneSurface::Rock`), never fogged: for asteroids.
pub fn rock_scene_material(
    scene_buffers: &SceneBuffers,
    base: StandardMaterial,
    rock_textures: &RockTextures,
    veins: RockVeins,
) -> SceneMaterial {
    let mut material = scene_material(scene_buffers, base, SightFog::Unfogged);
    material.extension.params.surface = SceneSurface::Rock.shader_value();
    material.extension.params.veins = VeinParams::new(veins, &VeinLooks::default());
    material.extension.rock_grain = Some(rock_textures.grain.clone());
    material.extension.rock_cells = Some(rock_textures.cells.clone());
    material.extension.rock_cell_slopes = Some(rock_textures.cell_slopes.clone());
    material.extension.rock_nodules = Some(rock_textures.nodules.clone());
    material
}

/// `base` with a CAD model's surface (`SceneSurface::Model`), whose vertices bring their own
/// finish.
pub fn model_scene_material(
    scene_buffers: &SceneBuffers,
    base: StandardMaterial,
    model_texture: &ModelTexture,
    sight_fog: SightFog,
) -> SceneMaterial {
    let mut material = scene_material(scene_buffers, base, sight_fog);
    material.extension.params.surface = SceneSurface::Model.shader_value();
    material.extension.model_texture = Some(model_texture.0.clone());
    material
}

/// `base` with the megastructure's plating (`SceneSurface::Plating`), whose vertices
/// bring their own finish: a line where it crosses the plane.
pub fn plating_scene_material(
    scene_buffers: &SceneBuffers,
    base: StandardMaterial,
) -> SceneMaterial {
    let mut material = scene_material(scene_buffers, base, SightFog::Unfogged);
    material.extension.params.surface = SceneSurface::Plating.shader_value();
    material
}

/// `material` for an overhang: cut away around what the view draws in the plane under it
/// (`Cutaway::AroundDrawn`).
pub fn overhang(mut material: SceneMaterial) -> SceneMaterial {
    material.extension.params.cutaway = Cutaway::AroundDrawn.shader_value();
    material
}

/// A faint glow added to what lies behind it (engine flames, shield shimmer): `color`,
/// unlit.
pub fn additive_glow(color: LinearRgba) -> StandardMaterial {
    StandardMaterial {
        base_color: color.into(),
        unlit: true,
        alpha_mode: AlphaMode::Add,
        ..default()
    }
}

/// What becomes of a thing out of sight of the view's ship.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SightFog {
    /// Things in the plane (ships, hazards, pickups) fog like the ground they are
    /// on.
    Fogged,
    /// Solid bodies (asteroids, derelicts) are always visible, so never fogged.
    Unfogged,
    /// What shines by itself (flames, flashes, shots, beams): not drawn at all out of sight,
    /// however hidden what it belongs to is within it (PLAN §7.3).
    Covered,
}

impl SightFog {
    /// Must match the constants in `scene_material.wesl`.
    fn shader_value(self) -> u32 {
        match self {
            SightFog::Fogged => 0,
            SightFog::Unfogged => 1,
            SightFog::Covered => 2,
        }
    }
}

/// Whether a thing is cut away where it would hide what the view draws in the plane under
/// it (`lighting::cutaway`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cutaway {
    /// Most things: they lie in the plane or below it, or block it anyway.
    Never,
    /// Overhangs: their pixels above the plane are dithered away in a circle around each
    /// point the view draws, where the view ray through them meets the plane.
    AroundDrawn,
}

impl Cutaway {
    /// Must match the constants in `plane_depth.wesl`.
    fn shader_value(self) -> u32 {
        match self {
            Cutaway::Never => 0,
            Cutaway::AroundDrawn => 1,
        }
    }
}

/// What a surface is like, finer than its mesh.
#[derive(Clone, Copy)]
enum SceneSurface {
    /// Plain colour.
    Plain,
    /// Rock (`RockTextures`): the structure, relief and finish of its kind of stone, read at the
    /// mesh's source-space position (UV 0 = x, y; UV 1 = z and the kind, see `asteroid_mesh`),
    /// and a faint sky light from above, so tops turned away from the low star still show their
    /// shape. Meshes without both UVs are drawn plain.
    Rock,
    /// The megastructure's plating: plain, as the CAD models' wear is far too fine for faces this
    /// large, with a thin lit line where it crosses the plane (its waterline), outlining the
    /// cross-section that blocks ships. UV 0 as for `Model`.
    Plating,
    /// A CAD model (`ModelTexture`): brushed metal, worn and scratched paint, read at the
    /// position in the model's own space. UV 0 = the metallic and the roughness of each
    /// vertex's material (`models`); meshes without it take the scene material's.
    Model,
}

impl SceneSurface {
    /// Must match the constants in `scene_material.wesl`.
    fn shader_value(self) -> u32 {
        match self {
            SceneSurface::Plain => 0,
            SceneSurface::Rock => 1,
            SceneSurface::Plating => 2,
            SceneSurface::Model => 3,
        }
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct SceneExtension {
    #[uniform(100)]
    params: SceneParams,
    /// `RockTextures`, for `SceneSurface::Rock`, all read with the same sampler.
    #[texture(104, dimension = "3d")]
    #[sampler(105)]
    rock_grain: Option<Handle<Image>>,
    #[texture(106, dimension = "3d")]
    rock_cells: Option<Handle<Image>>,
    #[texture(109, dimension = "3d")]
    rock_cell_slopes: Option<Handle<Image>>,
    #[texture(110, dimension = "3d")]
    rock_nodules: Option<Handle<Image>>,
    /// `ModelTexture`, for `SceneSurface::Model`.
    #[texture(107, dimension = "3d")]
    #[sampler(108)]
    model_texture: Option<Handle<Image>>,
    /// `SceneBuffers`: where each lamp's and each view's row lies, the rows, and the fog
    /// clouds.
    #[storage(120, read_only)]
    slice_lamps: Handle<ShaderBuffer>,
    #[storage(121, read_only)]
    slice_rows: Handle<ShaderBuffer>,
    #[storage(122, read_only)]
    fog_clouds: Handle<ShaderBuffer>,
    /// `SceneBuffers::cutaway`: what each view draws in the plane.
    #[storage(123, read_only)]
    cutaway: Handle<ShaderBuffer>,
}

/// Must match `SceneParams` in `scene_material.wesl`.
#[derive(ShaderType, Clone)]
struct SceneParams {
    /// `GlimpseLooks::shader_params`: how faintly glimpsed things are drawn.
    glimpse: Vec4,
    /// `SightFog` as the shader reads it. `scene_prepass.wesl` reads it too.
    sight_fog: u32,
    /// `SceneSurface` as the shader reads it.
    surface: u32,
    /// `Cutaway` as the shader reads it. `scene_prepass.wesl` reads it too.
    cutaway: u32,
    /// What runs through a rock.
    #[shader(align(16))]
    veins: VeinParams,
}

impl MaterialExtension for SceneExtension {
    fn fragment_shader() -> ShaderRef {
        shader(embedded_path!("scene_material.wesl"))
    }

    fn prepass_fragment_shader() -> ShaderRef {
        shader(embedded_path!("scene_prepass.wesl"))
    }
}

/// Keep the materials on the glimpse and vein looks (F2).
fn update_scene_materials(
    glimpse_looks: Res<GlimpseLooks>,
    vein_looks: Res<VeinLooks>,
    mut materials: ResMut<Assets<SceneMaterial>>,
) {
    if !glimpse_looks.is_changed() && !vein_looks.is_changed() {
        return;
    }
    let glimpse = glimpse_looks.shader_params();
    // Only touch the assets when needed: changing them re-uploads their bind groups.
    for (_, material) in materials.iter_mut() {
        if material.extension.params.glimpse != glimpse {
            material.extension.params.glimpse = glimpse;
        }
        let veins = &material.extension.params.veins;
        let tuned = veins.with_looks(&vein_looks);
        if veins.kind != 0 && *veins != tuned {
            material.extension.params.veins = tuned;
        }
    }
}
