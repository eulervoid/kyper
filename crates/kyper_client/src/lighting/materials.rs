//! Materials lit by the light texture, sampled by world XY.

use bevy::{
    asset::{AssetPath, embedded_asset, embedded_path},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};
use kyper_sim::prelude::*;

use super::{FIELD_SIZE, LightFieldFrame, LightFieldTextures, LightSourceTints, MAX_LIGHT_SOURCES, update_light_field_frame};

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "lit_material.wesl");
    embedded_asset!(app, "glow_material.wesl");
    app.add_plugins((
        MaterialPlugin::<LitMaterial>::default(),
        MaterialPlugin::<GlowMaterial>::default(),
    ))
    .add_systems(PostUpdate, (update_lit_materials, update_glow_materials).after(update_light_field_frame));
}

fn shader(path: std::path::PathBuf) -> ShaderRef {
    ShaderRef::Path(AssetPath::from_path_buf(path).with_source("embedded"))
}

/// Solid meshes (asteroids, ships, canisters): shaded by their normals, lit by the star
/// and light sources where the light texture says so.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct LitMaterial {
    #[uniform(0)]
    params: LitParams,
    #[texture(1)]
    #[sampler(2)]
    light: Handle<Image>,
}

#[derive(ShaderType, Clone)]
struct LitParams {
    base_color: LinearRgba,
    emissive: LinearRgba,
    /// Unit vector towards the star, for shading by normal.
    towards_star: Vec3,
    field_size: f32,
    /// `StarShadow` as the shader reads it.
    star_shadow: u32,
    /// The light sources in the light texture's b channel, so surfaces can be shaded by
    /// which way they face them and tinted by their colours (see `LightSourceTints`).
    light_source_count: u32,
    light_source_spots: [Vec4; MAX_LIGHT_SOURCES],
    light_source_colors: [Vec4; MAX_LIGHT_SOURCES],
}

/// How a `LitMaterial` decides whether the star reaches a surface.
#[derive(Clone, Copy)]
pub enum StarShadow {
    /// The sim's test in the plane: what the star reaches there is lit, exactly where the
    /// game says so. For ships and other things that live in the plane.
    Plane,
    /// By the surface's own height against the light texture's star ceiling, so a shadow
    /// falls across a rock continuously. For asteroids.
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

impl LitMaterial {
    pub fn new(textures: &LightFieldTextures, base_color: Color, emissive: LinearRgba, star_shadow: StarShadow) -> Self {
        Self {
            params: LitParams {
                base_color: base_color.to_linear(),
                emissive,
                towards_star: Vec3::Z,
                field_size: FIELD_SIZE,
                star_shadow: star_shadow.shader_value(),
                light_source_count: 0,
                light_source_spots: [Vec4::ZERO; MAX_LIGHT_SOURCES],
                light_source_colors: [Vec4::ZERO; MAX_LIGHT_SOURCES],
            },
            light: textures.light.clone(),
        }
    }
}

impl Material for LitMaterial {
    fn fragment_shader() -> ShaderRef {
        shader(embedded_path!("lit_material.wesl"))
    }
}

/// Keep the shading directions on the sim's (possibly moving) star and on the light sources
/// the light pass traced this frame.
fn update_lit_materials(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    frame: Res<LightFieldFrame>,
    mut materials: ResMut<Assets<LitMaterial>>,
) {
    let elevation = config.star_elevation;
    let towards_star = (config.star_direction(*tick) * elevation.cos()).extend(elevation.sin());
    let light_source_count = frame.uniform.light_source_count;
    let LightSourceTints { spots, colors } = frame.light_source_tints;
    // Only touch the assets when needed: changing them re-uploads their bind groups. Light
    // sources move, so with any on, that is every frame, for the handful of shared materials.
    let up_to_date = |params: &LitParams| {
        params.towards_star == towards_star
            && params.light_source_count == light_source_count
            && params.light_source_spots == spots
            && params.light_source_colors == colors
    };
    if materials.iter().all(|(_, material)| up_to_date(&material.params)) {
        return;
    }
    for (_, material) in materials.iter_mut() {
        material.params.towards_star = towards_star;
        material.params.light_source_count = light_source_count;
        material.params.light_source_spots = spots;
        material.params.light_source_colors = colors;
    }
}

/// Keep the glow materials' light-source tints on the light sources traced this frame.
fn update_glow_materials(frame: Res<LightFieldFrame>, mut materials: ResMut<Assets<GlowMaterial>>) {
    let light_source_count = frame.uniform.light_source_count;
    let LightSourceTints { spots, colors } = frame.light_source_tints;
    let up_to_date = |params: &GlowParams| {
        params.light_source_count == light_source_count
            && params.light_source_spots == spots
            && params.light_source_colors == colors
    };
    if materials.iter().all(|(_, material)| up_to_date(&material.params)) {
        return;
    }
    for (_, material) in materials.iter_mut() {
        material.params.light_source_count = light_source_count;
        material.params.light_source_spots = spots;
        material.params.light_source_colors = colors;
    }
}

/// Faint additive surfaces in the plane (dust, grid): glow where light reaches them.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct GlowMaterial {
    #[uniform(0)]
    params: GlowParams,
    #[texture(1)]
    #[sampler(2)]
    light: Handle<Image>,
}

#[derive(ShaderType, Clone)]
struct GlowParams {
    /// Shown regardless of light.
    unlit_color: LinearRgba,
    /// Added where the star reaches (a hard shadow edge with soft trails).
    star_color: LinearRgba,
    /// Added where light sources (ships, sentries) reach.
    light_source_color: LinearRgba,
    field_size: f32,
    /// See `LitParams`.
    light_source_count: u32,
    light_source_spots: [Vec4; MAX_LIGHT_SOURCES],
    light_source_colors: [Vec4; MAX_LIGHT_SOURCES],
}

impl GlowMaterial {
    pub fn new(textures: &LightFieldTextures, unlit_color: Color, star_color: Color, light_source_color: Color) -> Self {
        Self {
            params: GlowParams {
                unlit_color: unlit_color.to_linear(),
                star_color: star_color.to_linear(),
                light_source_color: light_source_color.to_linear(),
                field_size: FIELD_SIZE,
                light_source_count: 0,
                light_source_spots: [Vec4::ZERO; MAX_LIGHT_SOURCES],
                light_source_colors: [Vec4::ZERO; MAX_LIGHT_SOURCES],
            },
            light: textures.light.clone(),
        }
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

    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Add
    }
}
