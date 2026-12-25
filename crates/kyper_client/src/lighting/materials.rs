//! The glow material, and what the materials share.

use bevy::{
    asset::{AssetPath, embedded_asset, embedded_path},
    prelude::*,
    render::{
        render_resource::{AsBindGroup, ShaderType},
        storage::ShaderBuffer,
    },
    shader::ShaderRef,
};

use super::{MediaGrid, SceneBuffers};
use crate::glimpse::GlimpseLooks;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "visibility.wesl");
    embedded_asset!(app, "slice_visibility.wesl");
    embedded_asset!(app, "scene_lighting.wesl");
    // Registered here, before `SharedShaders` loads it below.
    embedded_asset!(app, "plane_depth.wesl");
    embedded_asset!(app, "rock_surface.wesl");
    embedded_asset!(app, "vein_surface.wesl");
    embedded_asset!(app, "model_surface.wesl");
    embedded_asset!(app, "glow_material.wesl");
    app.add_plugins(MaterialPlugin::<GlowMaterial>::default())
        .init_resource::<SharedShaders>()
        .add_systems(PostUpdate, update_glow_materials);
}

/// Shader modules other shaders import (`visibility.wesl`, `slice_visibility.wesl`,
/// `scene_lighting.wesl`, `media.wesl`, `fog_shade.wesl`, `plane_depth.wesl`,
/// `rock_surface.wesl`, `vein_surface.wesl`, `model_surface.wesl`), kept loaded: Bevy only loads the
/// imports of embedded shaders that something holds.
#[derive(Resource)]
struct SharedShaders(#[allow(dead_code)] Vec<Handle<Shader>>);

impl FromWorld for SharedShaders {
    fn from_world(world: &mut World) -> Self {
        let assets = world.resource::<AssetServer>();
        let load = |path| assets.load(AssetPath::from_path_buf(path).with_source("embedded"));
        Self(vec![
            load(embedded_path!("visibility.wesl")),
            load(embedded_path!("slice_visibility.wesl")),
            load(embedded_path!("scene_lighting.wesl")),
            load(embedded_path!("media.wesl")),
            load(embedded_path!("plane_depth.wesl")),
            load(embedded_path!("fog_shade.wesl")),
            load(embedded_path!("rock_surface.wesl")),
            load(embedded_path!("vein_surface.wesl")),
            load(embedded_path!("model_surface.wesl")),
        ])
    }
}

pub(super) fn shader(path: std::path::PathBuf) -> ShaderRef {
    ShaderRef::Path(AssetPath::from_path_buf(path).with_source("embedded"))
}

/// Keep the glow materials on the glimpse looks (F2).
fn update_glow_materials(looks: Res<GlimpseLooks>, mut materials: ResMut<Assets<GlowMaterial>>) {
    if !looks.is_changed() {
        return;
    }
    let glimpse = looks.shader_params();
    for (_, material) in materials.iter_mut() {
        if material.params.glimpse != glimpse {
            material.params.glimpse = glimpse;
        }
    }
}

/// Faint additive surfaces and specks (the dust, its motes, the grid, explosion glows):
/// glow where light reaches them, and fade in sight shadow. Lit like the media
/// (`media.wesl`): the lamps' light and the star's in the haze (`HazeLooks`), both from
/// the media grid.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct GlowMaterial {
    #[uniform(0)]
    params: GlowParams,
    /// `SceneBuffers`: which view draws it, what its ship sees, and the fog clouds.
    #[storage(120, read_only)]
    slice_lamps: Handle<ShaderBuffer>,
    #[storage(121, read_only)]
    slice_rows: Handle<ShaderBuffer>,
    #[storage(122, read_only)]
    fog_clouds: Handle<ShaderBuffer>,
    /// `MediaGrid`.
    #[texture(123, dimension = "2d_array")]
    #[sampler(124)]
    media_grid: Handle<Image>,
}

/// What a glow material draws (`GLOW_*` in `glow_material.wesl`).
#[derive(Clone, Copy)]
enum GlowKind {
    /// Surfaces, as their mesh is.
    Surface = 0,
    /// See [`GlowMaterial::into_ground`].
    Ground = 1,
    /// See [`GlowMaterial::into_specks`].
    Specks = 2,
    /// See [`GlowMaterial::into_effect`].
    Effect = 3,
}

#[derive(ShaderType, Clone)]
struct GlowParams {
    /// Shown regardless of light.
    unlit_color: LinearRgba,
    /// Added where the star reaches.
    star_color: LinearRgba,
    /// Multiplies the lamps' light where it reaches.
    lamp_color: LinearRgba,
    /// How many times as strongly it takes the lamps' light as a surface, before that light
    /// is eased into its brightest (`media_lamp_light`).
    lamp_gain: f32,
    /// `GlowKind`.
    kind: u32,
    /// `GlimpseLooks::shader_params`: how faintly glimpsed things are drawn.
    glimpse: Vec4,
}

impl GlowMaterial {
    pub fn new(
        grid: &MediaGrid,
        scene_buffers: &SceneBuffers,
        unlit_color: Color,
        star_color: Color,
        lamp_color: Color,
    ) -> Self {
        Self {
            params: GlowParams {
                unlit_color: unlit_color.to_linear(),
                star_color: star_color.to_linear(),
                lamp_color: lamp_color.to_linear(),
                lamp_gain: 1.0,
                kind: GlowKind::Surface as u32,
                glimpse: GlimpseLooks::default().shader_params(),
            },
            slice_lamps: scene_buffers.slice_lamps.clone(),
            slice_rows: scene_buffers.slice_rows.clone(),
            fog_clouds: scene_buffers.fog_clouds.clone(),
            media_grid: grid.light.clone(),
        }
    }

    /// Take the lamps' light `lamp_gain` times as strongly as a surface: brighter where they
    /// are weak, but hardly brighter close to them.
    pub fn with_lamp_gain(mut self, lamp_gain: f32) -> Self {
        self.params.lamp_gain = lamp_gain;
        self
    }

    /// The ground the fog of war is drawn on (the dust): out of sight, it hides part of
    /// what lies behind (the stars) and shows the `OcclusionLooks`' style, so it reads as
    /// not knowing, not as darkness. Every glow material dims and desaturates there.
    pub fn into_ground(mut self) -> Self {
        self.params.kind = GlowKind::Ground as u32;
        self
    }

    /// Specks finer than a pixel (the dust motes): quads whose UVs are the offset from the
    /// speck's centre in its radii, reaching well past it. Each is drawn as a soft dot at
    /// least about a pixel wide, and dimmed by as much as that widens it: drawn at its own
    /// size, it would pop in and out as TAA's jittered samples hit and miss it.
    pub fn into_specks(mut self) -> Self {
        self.params.kind = GlowKind::Specks as u32;
        self
    }

    /// What something that happens throws out (an EMP's pulse, bits of rock): not drawn at all
    /// out of sight, like `SightFog::Covered`.
    pub fn into_effect(mut self) -> Self {
        self.params.kind = GlowKind::Effect as u32;
        self
    }

    pub fn set_unlit_color(&mut self, color: LinearRgba) {
        self.params.unlit_color = color;
    }

    pub fn set_star_color(&mut self, color: LinearRgba) {
        self.params.star_color = color;
    }

    pub fn set_lamp_color(&mut self, color: LinearRgba) {
        self.params.lamp_color = color;
    }
}

impl Material for GlowMaterial {
    fn fragment_shader() -> ShaderRef {
        shader(embedded_path!("glow_material.wesl"))
    }

    /// Premultiplied, so alpha 0 adds the colour; only the fog's cover has alpha above 0.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }
}
