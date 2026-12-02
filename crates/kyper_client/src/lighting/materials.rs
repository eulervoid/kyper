//! Materials that read the light field's textures by world XY, and what the materials share.

use bevy::{
    asset::{AssetPath, embedded_asset, embedded_path},
    prelude::*,
    render::{
        render_resource::{AsBindGroup, ShaderType},
        storage::ShaderBuffer,
    },
    shader::ShaderRef,
};

use super::{FIELD_SIZE, LightFieldTextures, SliceRows};
use crate::glimpse::GlimpseLooks;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "visibility.wesl");
    embedded_asset!(app, "slice_visibility.wesl");
    embedded_asset!(app, "scene_lighting.wesl");
    embedded_asset!(app, "glow_material.wesl");
    app.add_plugins(MaterialPlugin::<GlowMaterial>::default())
        .init_resource::<SharedShaders>()
        .add_systems(PostUpdate, update_glow_materials);
}

/// Shader modules other shaders import (`visibility.wesl`, `slice_visibility.wesl`,
/// `scene_lighting.wesl`), kept loaded: Bevy only loads
/// the imports of embedded shaders that something holds.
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

/// Faint additive surfaces in the plane (dust, grid): glow where light reaches them, and
/// fade in sight shadow.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct GlowMaterial {
    #[uniform(0)]
    params: GlowParams,
    #[texture(1, dimension = "2d_array")]
    #[sampler(2)]
    star_light: Handle<Image>,
    #[texture(3, dimension = "2d_array")]
    source_light: Handle<Image>,
    #[texture(5, dimension = "2d_array")]
    cloud_shade: Handle<Image>,
    /// `SliceRows`: which view draws it, and what its ship sees.
    #[storage(120, read_only)]
    slice_lamps: Handle<ShaderBuffer>,
    #[storage(121, read_only)]
    slice_rows: Handle<ShaderBuffer>,
}

#[derive(ShaderType, Clone)]
struct GlowParams {
    /// Shown regardless of light.
    unlit_color: LinearRgba,
    /// Added where the star reaches (a hard shadow edge with soft trails).
    star_color: LinearRgba,
    /// Multiplies the light sources' light where it reaches.
    light_source_color: LinearRgba,
    /// In sight shadow, a faint hatching in this colour.
    fog_hatch_color: LinearRgba,
    /// In sight shadow, how much of what lies behind is hidden (0..1).
    fog_cover: f32,
    field_size: f32,
    /// `GlimpseLooks::shader_params`: how faintly glimpsed things are drawn.
    glimpse: Vec4,
}

impl GlowMaterial {
    pub fn new(
        textures: &LightFieldTextures,
        slice_rows: &SliceRows,
        unlit_color: Color,
        star_color: Color,
        light_source_color: Color,
    ) -> Self {
        Self {
            params: GlowParams {
                unlit_color: unlit_color.to_linear(),
                star_color: star_color.to_linear(),
                light_source_color: light_source_color.to_linear(),
                fog_hatch_color: LinearRgba::NONE,
                fog_cover: 0.0,
                field_size: FIELD_SIZE,
                glimpse: GlimpseLooks::default().shader_params(),
            },
            star_light: textures.star_light.clone(),
            source_light: textures.source_light.clone(),
            cloud_shade: textures.cloud_shade.clone(),
            slice_lamps: slice_rows.lamps.clone(),
            slice_rows: slice_rows.rows.clone(),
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

    pub fn set_light_source_color(&mut self, color: LinearRgba) {
        self.params.light_source_color = color;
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
