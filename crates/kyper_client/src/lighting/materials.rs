//! Materials lit by the light texture, sampled by world XY.

use bevy::{
    asset::{AssetPath, embedded_asset, embedded_path},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};
use kyper_sim::prelude::*;

use super::{FIELD_SIZE, LightFieldFrame, LightFieldTextures, MAX_SHIP_LIGHTS, update_light_field_frame};

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "lit_material.wesl");
    embedded_asset!(app, "glow_material.wesl");
    app.add_plugins((
        MaterialPlugin::<LitMaterial>::default(),
        MaterialPlugin::<GlowMaterial>::default(),
    ))
    .add_systems(PostUpdate, update_lit_materials.after(update_light_field_frame));
}

fn shader(path: std::path::PathBuf) -> ShaderRef {
    ShaderRef::Path(AssetPath::from_path_buf(path).with_source("embedded"))
}

/// Solid meshes (asteroids, ships, canisters): shaded by their normals, lit by the star
/// and ship lights where the light texture says so.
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
    /// The lights in the light texture's ship channel (xy = position), so surfaces can be
    /// shaded by which way they face them.
    ship_light_count: u32,
    ship_lights: [Vec4; MAX_SHIP_LIGHTS],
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
                ship_light_count: 0,
                ship_lights: [Vec4::ZERO; MAX_SHIP_LIGHTS],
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

/// Keep the shading directions on the sim's (possibly moving) star and on the ship lights
/// the light pass traced this frame.
fn update_lit_materials(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    frame: Res<LightFieldFrame>,
    mut materials: ResMut<Assets<LitMaterial>>,
) {
    let elevation = config.star_elevation;
    let towards_star = (config.star_direction(*tick) * elevation.cos()).extend(elevation.sin());
    let (ship_light_count, ship_lights) = (frame.uniform.ship_light_count, frame.uniform.ship_lights);
    // Only touch the assets when needed: changing them re-uploads their bind groups. Ship
    // lights move, so with any on, that is every frame, for the handful of shared materials.
    let up_to_date = |params: &LitParams| {
        params.towards_star == towards_star
            && params.ship_light_count == ship_light_count
            && params.ship_lights == ship_lights
    };
    if materials.iter().all(|(_, material)| up_to_date(&material.params)) {
        return;
    }
    for (_, material) in materials.iter_mut() {
        material.params.towards_star = towards_star;
        material.params.ship_light_count = ship_light_count;
        material.params.ship_lights = ship_lights;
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
    /// Added where ship lights reach.
    ship_light_color: LinearRgba,
    field_size: f32,
}

impl GlowMaterial {
    pub fn new(textures: &LightFieldTextures, unlit_color: Color, star_color: Color, ship_light_color: Color) -> Self {
        Self {
            params: GlowParams {
                unlit_color: unlit_color.to_linear(),
                star_color: star_color.to_linear(),
                ship_light_color: ship_light_color.to_linear(),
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
