//! Materials that read the light textures by world XY, and what they share.

use bevy::{
    asset::{AssetPath, embedded_asset, embedded_path},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};

use super::{
    FIELD_SIZE, LightFieldFrame, LightFieldTextures, MAX_LIGHT_SOURCES, update_light_field_frame,
};
use crate::camera::MAX_VIEWS;
use crate::glimpse::GlimpseLooks;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "visibility.wesl");
    embedded_asset!(app, "glow_material.wesl");
    app.add_plugins(MaterialPlugin::<GlowMaterial>::default())
        .init_resource::<SharedShaders>()
        .add_systems(
            PostUpdate,
            update_glow_materials.after(update_light_field_frame),
        );
}

/// Shader modules other shaders import (`visibility.wesl`), kept loaded: Bevy only loads
/// the imports of embedded shaders that something holds.
#[derive(Resource)]
struct SharedShaders(#[allow(dead_code)] Vec<Handle<Shader>>);

impl FromWorld for SharedShaders {
    fn from_world(world: &mut World) -> Self {
        let assets = world.resource::<AssetServer>();
        Self(vec![assets.load(
            AssetPath::from_path_buf(embedded_path!("visibility.wesl")).with_source("embedded"),
        )])
    }
}

/// Where each layer of the light textures is centred, so a material samples the layer of
/// the field around the view drawing it: the one whose centre is nearest the view's
/// camera. Must match `LightLayers` in `visibility.wesl`.
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct LightLayers {
    /// xy = centre of each layer's field.
    centers: [Vec4; MAX_VIEWS],
    count: u32,
}

impl LightLayers {
    pub(super) fn of(frame: &LightFieldFrame) -> Self {
        let count = frame.fields.len() as u32;
        let mut centers = [Vec4::ZERO; MAX_VIEWS];
        // With one field there is nothing to pick from. Its centre stays out of the
        // materials, which would otherwise change (and re-upload) whenever the camera moves.
        if count > 1 {
            for (center, field_center) in centers.iter_mut().zip(frame.field_centers()) {
                *center = field_center.extend(0.0).extend(0.0);
            }
        }
        Self { centers, count }
    }
}

/// Where the light sources of one layer of the light textures are. The light texture says
/// how much light arrives, not from where, so surfaces use these to shade by which way
/// they face the lights. Must match `LightSourceSpots` in `scene_material.wesl`.
#[derive(ShaderType, Clone, Copy, Debug, PartialEq)]
pub(super) struct LightSourceSpots {
    count: u32,
    /// xy = position, in the order of the layer's field.
    spots: [Vec4; MAX_LIGHT_SOURCES],
}

impl Default for LightSourceSpots {
    fn default() -> Self {
        Self {
            count: 0,
            spots: [Vec4::ZERO; MAX_LIGHT_SOURCES],
        }
    }
}

impl LightSourceSpots {
    /// Per layer, the light sources its field traced.
    pub(super) fn of(frame: &LightFieldFrame) -> [Self; MAX_VIEWS] {
        let mut layers = [Self::default(); MAX_VIEWS];
        for (layer, field) in layers.iter_mut().zip(&frame.fields) {
            layer.count = field.light_source_count;
            for (spot, pose) in layer.spots.iter_mut().zip(&field.light_source_poses) {
                *spot = pose.truncate().truncate().extend(0.0).extend(0.0);
            }
        }
        layers
    }
}

pub(super) fn shader(path: std::path::PathBuf) -> ShaderRef {
    ShaderRef::Path(AssetPath::from_path_buf(path).with_source("embedded"))
}

/// Keep the glow materials' light layers on the fields traced this frame.
fn update_glow_materials(
    frame: Res<LightFieldFrame>,
    looks: Res<GlimpseLooks>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    let light_layers = LightLayers::of(&frame);
    let glimpse = looks.shader_params();
    if materials.iter().all(|(_, material)| {
        material.params.light_layers == light_layers && material.params.glimpse == glimpse
    }) {
        return;
    }
    for (_, material) in materials.iter_mut() {
        material.params.light_layers = light_layers;
        material.params.glimpse = glimpse;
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
    #[texture(4, dimension = "2d_array")]
    sight: Handle<Image>,
    #[texture(5, dimension = "2d_array")]
    cloud_shade: Handle<Image>,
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
    light_layers: LightLayers,
    /// `GlimpseLooks::shader_params`: how faintly glimpsed things are drawn.
    glimpse: Vec4,
}

impl GlowMaterial {
    pub fn new(
        textures: &LightFieldTextures,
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
                light_layers: LightLayers::default(),
                glimpse: GlimpseLooks::default().shader_params(),
            },
            star_light: textures.star_light.clone(),
            source_light: textures.source_light.clone(),
            sight: textures.sight.clone(),
            cloud_shade: textures.cloud_shade.clone(),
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
