//! One material for everything drawn in the world (PLAN §7.4): Bevy's `StandardMaterial`,
//! lit by Bevy's lights and shadow maps, extended with the game's rules: fog of war, glimpse
//! fading, rock surface detail and, until they are Bevy lights, the lamps' light from the 2D
//! light field.

use bevy::{
    asset::{embedded_asset, embedded_path},
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};

use super::materials::{LightLayers, LightSourceSpots, shader};
use super::{
    FIELD_SIZE, LightFieldFrame, LightFieldTextures, RockTexture, update_light_field_frame,
};
use crate::camera::MAX_VIEWS;
use crate::glimpse::GlimpseLooks;

/// Everything drawn in the world: ships, hazards, pickups, projectiles, rocks, derelicts
/// and their glowing bits (lamps, lenses, beams). Make one with [`scene_material`] or
/// [`rock_scene_material`].
pub type SceneMaterial = ExtendedMaterial<StandardMaterial, SceneExtension>;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "scene_material.wesl");
    embedded_asset!(app, "scene_prepass.wesl");
    app.add_plugins(MaterialPlugin::<SceneMaterial>::default())
        .add_systems(
            PostUpdate,
            update_scene_materials.after(update_light_field_frame),
        );
}

/// `base`, drawn by the game's rules. Glimpsed things fade by their `MeshTag`
/// (`crate::glimpse`), whatever `sight_fog` says.
pub fn scene_material(
    textures: &LightFieldTextures,
    base: StandardMaterial,
    sight_fog: SightFog,
) -> SceneMaterial {
    ExtendedMaterial {
        base,
        extension: SceneExtension {
            params: SceneParams {
                glimpse: GlimpseLooks::default().shader_params(),
                light_layers: LightLayers::default(),
                sight_fog: sight_fog.shader_value(),
                surface: SceneSurface::Plain.shader_value(),
                field_size: FIELD_SIZE,
                light_source_spots: [LightSourceSpots::default(); MAX_VIEWS],
            },
            source_light: textures.source_light.clone(),
            sight: textures.sight.clone(),
            rock_texture: None,
        },
    }
}

/// `base` with a rock's surface (`SceneSurface::Rock`), never fogged: for asteroids.
pub fn rock_scene_material(
    textures: &LightFieldTextures,
    base: StandardMaterial,
    rock_texture: &RockTexture,
) -> SceneMaterial {
    let mut material = scene_material(textures, base, SightFog::Unfogged);
    material.extension.params.surface = SceneSurface::Rock.shader_value();
    material.extension.rock_texture = Some(rock_texture.0.clone());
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

/// What a surface is like, finer than its mesh.
#[derive(Clone, Copy)]
enum SceneSurface {
    /// Plain colour.
    Plain,
    /// Rock (`RockTexture`): detail normals, pits and cracks, a slight colour variation,
    /// read at the mesh's source-space position (UV 0 = x, y; UV 1 = z, see
    /// `asteroid_mesh`), and a faint sky light from above, so tops turned away from the
    /// low star still show their shape. Meshes without both UVs are drawn plain.
    Rock,
}

impl SceneSurface {
    /// Must match the constants in `scene_material.wesl`.
    fn shader_value(self) -> u32 {
        match self {
            SceneSurface::Plain => 0,
            SceneSurface::Rock => 1,
        }
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct SceneExtension {
    #[uniform(100)]
    params: SceneParams,
    #[texture(101, dimension = "2d_array")]
    #[sampler(102)]
    source_light: Handle<Image>,
    #[texture(103, dimension = "2d_array")]
    sight: Handle<Image>,
    /// `RockTexture`, for `SceneSurface::Rock`.
    #[texture(104, dimension = "3d")]
    #[sampler(105)]
    rock_texture: Option<Handle<Image>>,
}

/// Must match `SceneParams` in `scene_material.wesl`.
#[derive(ShaderType, Clone)]
struct SceneParams {
    /// `GlimpseLooks::shader_params`: how faintly glimpsed things are drawn. First, with
    /// `light_layers`, as `scene_prepass.wesl` reads only these two.
    glimpse: Vec4,
    light_layers: LightLayers,
    /// `SightFog` as the shader reads it.
    sight_fog: u32,
    /// `SceneSurface` as the shader reads it.
    surface: u32,
    field_size: f32,
    /// Where the light sources of each layer are, so surfaces can be shaded by which way
    /// they face them.
    light_source_spots: [LightSourceSpots; MAX_VIEWS],
}

impl MaterialExtension for SceneExtension {
    fn fragment_shader() -> ShaderRef {
        shader(embedded_path!("scene_material.wesl"))
    }

    fn prepass_fragment_shader() -> ShaderRef {
        shader(embedded_path!("scene_prepass.wesl"))
    }
}

/// Keep the materials on the light sources the light pass traced this frame, and the light
/// layers on its fields.
fn update_scene_materials(
    frame: Res<LightFieldFrame>,
    looks: Res<GlimpseLooks>,
    mut materials: ResMut<Assets<SceneMaterial>>,
) {
    let glimpse = looks.shader_params();
    let spots = LightSourceSpots::of(&frame);
    let light_layers = LightLayers::of(&frame);
    // Only touch the assets when needed: changing them re-uploads their bind groups. Light
    // sources move, so with any on, that is every frame, for the shared materials.
    let up_to_date = |params: &SceneParams| {
        params.glimpse == glimpse
            && params.light_source_spots == spots
            && params.light_layers == light_layers
    };
    if materials
        .iter()
        .all(|(_, material)| up_to_date(&material.extension.params))
    {
        return;
    }
    for (_, material) in materials.iter_mut() {
        let params = &mut material.extension.params;
        params.glimpse = glimpse;
        params.light_source_spots = spots;
        params.light_layers = light_layers;
    }
}
