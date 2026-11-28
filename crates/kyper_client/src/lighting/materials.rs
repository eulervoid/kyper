//! Materials lit by the light texture, sampled by world XY.

use bevy::{
    asset::{AssetPath, embedded_asset, embedded_path},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};
use kyper_sim::prelude::*;

use super::{FIELD_SIZE, LightFieldTextures};

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "lit_material.wesl");
    embedded_asset!(app, "glow_material.wesl");
    app.add_plugins((
        MaterialPlugin::<LitMaterial>::default(),
        MaterialPlugin::<GlowMaterial>::default(),
    ))
    .add_systems(Update, aim_lit_materials);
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
}

impl LitMaterial {
    pub fn new(textures: &LightFieldTextures, base_color: Color, emissive: LinearRgba) -> Self {
        Self {
            params: LitParams {
                base_color: base_color.to_linear(),
                emissive,
                towards_star: Vec3::Z,
                field_size: FIELD_SIZE,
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

/// Keep the shading direction on the sim's (possibly moving) star.
fn aim_lit_materials(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    mut materials: ResMut<Assets<LitMaterial>>,
) {
    let elevation = config.star_elevation;
    let towards_star = (config.star_direction(*tick) * elevation.cos()).extend(elevation.sin());
    // Only touch the assets when needed: changing them re-uploads their bind groups.
    if materials.iter().all(|(_, material)| material.params.towards_star == towards_star) {
        return;
    }
    for (_, material) in materials.iter_mut() {
        material.params.towards_star = towards_star;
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
}

impl GlowMaterial {
    pub fn new(textures: &LightFieldTextures, unlit_color: Color, star_color: Color, light_source_color: Color) -> Self {
        Self {
            params: GlowParams {
                unlit_color: unlit_color.to_linear(),
                star_color: star_color.to_linear(),
                light_source_color: light_source_color.to_linear(),
                field_size: FIELD_SIZE,
            },
            light: textures.light.clone(),
        }
    }

    pub fn set_unlit_color(&mut self, color: LinearRgba) {
        self.params.unlit_color = color;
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
