//! One material for everything drawn in the world (PLAN §7.4): Bevy's `StandardMaterial`,
//! lit by Bevy's lights and shadow maps, extended with the game's rules: the lamps blocked by
//! the cross-sections in the plane and as faint as their owners are drawn, every light dimmed
//! by the fog clouds it crosses (`scene_lighting.wesl`), fog of war, glimpse fading, the detail of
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
use crate::crystals::CrystalLooks;
use crate::glimpse::GlimpseLooks;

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
                crystals: CrystalParams::new(RockCrystals::None, &CrystalLooks::default()),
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

/// The crystals that show all over a rock's surface.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RockCrystals {
    None,
    /// Glowing in this colour, `strength` times as richly as `CrystalLooks` says.
    Glowing {
        color: LinearRgba,
        strength: f32,
    },
}

/// [`RockCrystals`] and the [`CrystalLooks`] they are drawn with, as the shader reads them. Must
/// match `CrystalParams` in `scene_material.wesl`.
#[derive(ShaderType, Clone, PartialEq)]
struct CrystalParams {
    color: Vec3,
    /// 1 if there are any.
    present: u32,
    crack_width: f32,
    coverage: f32,
    fleck_share: f32,
    glow: f32,
    halo: f32,
    /// How richly they grow and glow, against the looks above.
    strength: f32,
}

impl CrystalParams {
    fn new(crystals: RockCrystals, looks: &CrystalLooks) -> Self {
        let (color, present, strength) = match crystals {
            RockCrystals::None => (Vec3::ZERO, 0, 0.0),
            RockCrystals::Glowing { color, strength } => (color.to_vec3(), 1, strength),
        };
        Self {
            color,
            present,
            crack_width: looks.crack_width,
            coverage: looks.coverage,
            fleck_share: looks.fleck_share,
            glow: looks.glow,
            halo: looks.halo,
            strength,
        }
    }

    /// The same crystals, drawn with `looks`.
    fn with_looks(&self, looks: &CrystalLooks) -> Self {
        Self {
            color: self.color,
            present: self.present,
            strength: self.strength,
            ..Self::new(RockCrystals::None, looks)
        }
    }
}

/// `base` with a rock's surface (`SceneSurface::Rock`), never fogged: for asteroids.
pub fn rock_scene_material(
    scene_buffers: &SceneBuffers,
    base: StandardMaterial,
    rock_textures: &RockTextures,
    crystals: RockCrystals,
) -> SceneMaterial {
    let mut material = scene_material(scene_buffers, base, SightFog::Unfogged);
    material.extension.params.surface = SceneSurface::Rock.shader_value();
    material.extension.params.crystals = CrystalParams::new(crystals, &CrystalLooks::default());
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

/// Whether a thing is fogged in sight shadow.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SightFog {
    /// Things in the plane (ships, hazards, pickups, effects) fog like the ground they are
    /// on.
    Fogged,
    /// Solid bodies (asteroids, derelicts) are always visible, so never fogged.
    Unfogged,
}

impl SightFog {
    /// Must match the constants in `scene_material.wesl`.
    fn shader_value(self) -> u32 {
        match self {
            SightFog::Fogged => 0,
            SightFog::Unfogged => 1,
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
    /// `SightFog` as the shader reads it.
    sight_fog: u32,
    /// `SceneSurface` as the shader reads it.
    surface: u32,
    /// `Cutaway` as the shader reads it. `scene_prepass.wesl` reads it too.
    cutaway: u32,
    /// The crystals in a rock.
    crystals: CrystalParams,
}

impl MaterialExtension for SceneExtension {
    fn fragment_shader() -> ShaderRef {
        shader(embedded_path!("scene_material.wesl"))
    }

    fn prepass_fragment_shader() -> ShaderRef {
        shader(embedded_path!("scene_prepass.wesl"))
    }
}

/// Keep the materials on the glimpse and crystal looks (F2).
fn update_scene_materials(
    glimpse_looks: Res<GlimpseLooks>,
    crystal_looks: Res<CrystalLooks>,
    mut materials: ResMut<Assets<SceneMaterial>>,
) {
    if !glimpse_looks.is_changed() && !crystal_looks.is_changed() {
        return;
    }
    let glimpse = glimpse_looks.shader_params();
    // Only touch the assets when needed: changing them re-uploads their bind groups.
    for (_, material) in materials.iter_mut() {
        if material.extension.params.glimpse != glimpse {
            material.extension.params.glimpse = glimpse;
        }
        let crystals = &material.extension.params.crystals;
        let tuned = crystals.with_looks(&crystal_looks);
        if crystals.present != 0 && *crystals != tuned {
            material.extension.params.crystals = tuned;
        }
    }
}
