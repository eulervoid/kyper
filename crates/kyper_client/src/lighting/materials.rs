//! Materials lit by the light textures, sampled by world XY.

use bevy::{
    asset::{AssetPath, embedded_asset, embedded_path},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};
use kyper_sim::prelude::*;

use super::RockTexture;
use super::{
    AMBIENT_COLOR, FIELD_SIZE, LightFieldFrame, LightFieldTextures, MAX_LIGHT_SOURCES, STAR_COLOR,
    update_light_field_frame,
};
use crate::camera::MAX_VIEWS;
use crate::glimpse::GlimpseLooks;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "lit_material.wesl");
    embedded_asset!(app, "lit_prepass.wesl");
    embedded_asset!(app, "glow_material.wesl");
    app.add_plugins((
        MaterialPlugin::<LitMaterial>::default(),
        MaterialPlugin::<GlowMaterial>::default(),
    ))
    .add_systems(
        PostUpdate,
        (update_lit_materials, update_glow_materials).after(update_light_field_frame),
    );
}

/// Where each layer of the light textures is centred, so a material samples the layer of
/// the field around the view drawing it: the one whose centre is nearest the view's
/// camera. Must match `LightLayers` in the material shaders.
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
/// they face the lights. Must match `LightSourceSpots` in `lit_material.wesl`.
#[derive(ShaderType, Clone, Copy, Debug, PartialEq)]
struct LightSourceSpots {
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
    fn of(frame: &LightFieldFrame) -> [Self; MAX_VIEWS] {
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

/// Solid meshes (asteroids, ships, canisters): shaded by their normals, lit by the star
/// and light sources where the light textures say so.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct LitMaterial {
    #[uniform(0)]
    params: LitParams,
    #[texture(1, dimension = "2d_array")]
    #[sampler(2)]
    star_light: Handle<Image>,
    #[texture(3, dimension = "2d_array")]
    source_light: Handle<Image>,
    #[texture(4, dimension = "2d_array")]
    sight: Handle<Image>,
    #[texture(5, dimension = "2d_array")]
    cloud_shade: Handle<Image>,
    /// `RockTexture`, for `LitSurface::Rock`.
    #[texture(6, dimension = "3d")]
    #[sampler(7)]
    rock_texture: Option<Handle<Image>>,
}

#[derive(ShaderType, Clone)]
struct LitParams {
    /// `GlimpseLooks::shader_params`: how faintly glimpsed things are drawn. First, with
    /// `light_layers`, as `lit_prepass.wesl` reads only these two.
    glimpse: Vec4,
    light_layers: LightLayers,
    base_color: LinearRgba,
    emissive: LinearRgba,
    /// `AMBIENT_COLOR` and `STAR_COLOR`, which WESL can't import from Rust.
    ambient_color: Vec3,
    star_color: Vec3,
    /// Unit vector towards the star, for shading by normal.
    towards_star: Vec3,
    field_size: f32,
    /// `StarShadow` as the shader reads it.
    star_shadow: u32,
    /// `LitSurface` as the shader reads it.
    surface: u32,
    /// Where the light sources of each layer are, so surfaces can be shaded by which way
    /// they face them.
    light_source_spots: [LightSourceSpots; MAX_VIEWS],
}

/// How a `LitMaterial` decides whether the star reaches a surface.
#[derive(Clone, Copy)]
pub enum StarShadow {
    /// The sim's test in the plane: what the star reaches there is lit, exactly where the
    /// game says so. For ships and other things that live in the plane; they are also
    /// fogged in sight shadow, like the ground they are on.
    Plane,
    /// By the surface's own height against the light texture's star ceiling, so a shadow
    /// falls across a rock continuously. For asteroids and derelicts, which are always
    /// visible, so never fogged.
    SurfaceHeight,
}

impl StarShadow {
    /// Must match the constants in `lit_material.wesl`.
    fn shader_value(self) -> u32 {
        match self {
            StarShadow::Plane => 0,
            StarShadow::SurfaceHeight => 1,
        }
    }
}

/// What a `LitMaterial`'s surface is like, finer than its mesh.
#[derive(Clone, Copy)]
pub(super) enum LitSurface {
    /// Plain colour.
    Plain,
    /// Rock (`RockTexture`): detail normals, pits and cracks, a slight colour variation,
    /// read at the mesh's source-space position (UV 0 = x, y; UV 1 = z, see
    /// `asteroid_mesh`), and a faint sky light from above, so tops turned away from the
    /// low star still show their shape. Meshes without both UVs are drawn plain.
    Rock,
}

impl LitSurface {
    /// Must match the constants in `lit_material.wesl`.
    fn shader_value(self) -> u32 {
        match self {
            LitSurface::Plain => 0,
            LitSurface::Rock => 1,
        }
    }
}

impl LitMaterial {
    pub fn new(
        textures: &LightFieldTextures,
        base_color: Color,
        emissive: LinearRgba,
        star_shadow: StarShadow,
    ) -> Self {
        Self {
            params: LitParams {
                glimpse: GlimpseLooks::default().shader_params(),
                light_layers: LightLayers::default(),
                base_color: base_color.to_linear(),
                emissive,
                ambient_color: AMBIENT_COLOR,
                star_color: STAR_COLOR,
                towards_star: Vec3::Z,
                field_size: FIELD_SIZE,
                star_shadow: star_shadow.shader_value(),
                surface: LitSurface::Plain.shader_value(),
                light_source_spots: [LightSourceSpots::default(); MAX_VIEWS],
            },
            star_light: textures.star_light.clone(),
            source_light: textures.source_light.clone(),
            sight: textures.sight.clone(),
            cloud_shade: textures.cloud_shade.clone(),
            rock_texture: None,
        }
    }

    /// The same material with a rock's surface (`LitSurface::Rock`).
    pub fn with_rock_surface(mut self, texture: &RockTexture) -> Self {
        self.params.surface = LitSurface::Rock.shader_value();
        self.rock_texture = Some(texture.0.clone());
        self
    }

    pub fn base_color(&self) -> LinearRgba {
        self.params.base_color
    }

    pub fn set_base_color(&mut self, base_color: LinearRgba) {
        self.params.base_color = base_color;
    }

    pub fn emissive(&self) -> LinearRgba {
        self.params.emissive
    }

    pub fn set_emissive(&mut self, emissive: LinearRgba) {
        self.params.emissive = emissive;
    }
}

impl Material for LitMaterial {
    fn fragment_shader() -> ShaderRef {
        shader(embedded_path!("lit_material.wesl"))
    }

    /// Things in the plane fade out by dropping a share of their pixels when glimpsed
    /// (`crate::glimpse`), so they stay in the opaque passes (no sorting, depth for the fog)
    /// and the depth prepass drops the same pixels (`lit_prepass.wesl`).
    fn prepass_fragment_shader() -> ShaderRef {
        shader(embedded_path!("lit_prepass.wesl"))
    }

    fn alpha_mode(&self) -> AlphaMode {
        if self.params.star_shadow == StarShadow::Plane.shader_value() {
            AlphaMode::Mask(0.5)
        } else {
            AlphaMode::Opaque
        }
    }
}

/// Keep the shading directions on the sim's (possibly moving) star and on the light sources
/// the light pass traced this frame, and the light layers on its fields.
fn update_lit_materials(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    frame: Res<LightFieldFrame>,
    looks: Res<GlimpseLooks>,
    mut materials: ResMut<Assets<LitMaterial>>,
) {
    let glimpse = looks.shader_params();
    let elevation = config.star_elevation;
    let towards_star = (config.star_direction(*tick) * elevation.cos()).extend(elevation.sin());
    let spots = LightSourceSpots::of(&frame);
    let light_layers = LightLayers::of(&frame);
    // Only touch the assets when needed: changing them re-uploads their bind groups. Light
    // sources move, so with any on, that is every frame, for the handful of shared materials.
    let up_to_date = |params: &LitParams| {
        params.towards_star == towards_star
            && params.glimpse == glimpse
            && params.light_source_spots == spots
            && params.light_layers == light_layers
    };
    if materials
        .iter()
        .all(|(_, material)| up_to_date(&material.params))
    {
        return;
    }
    for (_, material) in materials.iter_mut() {
        material.params.towards_star = towards_star;
        material.params.glimpse = glimpse;
        material.params.light_source_spots = spots;
        material.params.light_layers = light_layers;
    }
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
