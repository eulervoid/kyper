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
    embedded_asset!(app, "glow_material.wesl");
    app.add_plugins(MaterialPlugin::<GlowMaterial>::default())
        .init_resource::<SharedShaders>()
        .add_systems(PostUpdate, update_glow_materials);
}

/// Shader modules other shaders import (`visibility.wesl`, `slice_visibility.wesl`,
/// `scene_lighting.wesl`, `media.wesl`, `fog_shade.wesl`, `plane_depth.wesl`), kept loaded: Bevy only loads the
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
/// (`media.wesl`): the lamps' light from the media grid, the star from its shadow map.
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

#[derive(ShaderType, Clone)]
struct GlowParams {
    /// Shown regardless of light.
    unlit_color: LinearRgba,
    /// Added where the star reaches.
    star_color: LinearRgba,
    /// Multiplies the lamps' light where it reaches.
    lamp_color: LinearRgba,
    /// In sight shadow, a faint hatching in this colour.
    fog_hatch_color: LinearRgba,
    /// In sight shadow, how much of what lies behind is hidden (0..1).
    fog_cover: f32,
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
                fog_hatch_color: LinearRgba::NONE,
                fog_cover: 0.0,
                glimpse: GlimpseLooks::default().shader_params(),
            },
            slice_lamps: scene_buffers.slice_lamps.clone(),
            slice_rows: scene_buffers.slice_rows.clone(),
            fog_clouds: scene_buffers.fog_clouds.clone(),
            media_grid: grid.light.clone(),
        }
    }

    /// The ground the sight shadows are drawn on (the dust): in them, it hides part of what
    /// lies behind (the stars) and shows a faint hatching, so they read as fog, not as
    /// darkness. Every glow material dims and desaturates there.
    pub fn with_fog(mut self, hatch_color: Color, cover: f32) -> Self {
        self.params.fog_hatch_color = hatch_color.to_linear();
        self.params.fog_cover = cover;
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
