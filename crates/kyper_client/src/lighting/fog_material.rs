//! Fog clouds (`kyper_sim::fog`) drawn as a volume: each view ray is marched through a thin
//! layer of space above the plane, as high as the rocks, and composited front to back over
//! the scene. The density is the sim's cloud shape times drifting 3D noise (looks only). Each
//! sample is lit like the rock surfaces read the light textures: by its height against the
//! star ceiling, so a rock's shadow cuts through the cloud at the right height, dimmed by
//! the fog between it and the star (`cloud_shade`, less of it higher up), plus the light
//! sources' light (already dimmed by the fog it crossed) and some ambient light; and it is
//! fogged in sight shadow.
//!
//! The march stops at whatever opaque thing the ray hits first (from the depth prepass), so
//! ships and rocks inside a cloud are covered by the fog in front of them only.
//!
//! The noise is baked once into a small tiling 3D texture (`FogNoise`), four noises in its
//! four channels, and read four times per sample: computing value noise in the shader
//! (three octaves, 24 hashes a sample) made the fog cost about 2.5 times as much on the GPU.
//!
//! The fog has a faint colour that drifts through space: a cloud can shift from one hue to
//! another across its extent, and clouds in different places differ (`fog_tint`).

use bevy::{
    asset::{embedded_asset, embedded_path},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
};
use kyper_sim::prelude::*;

use super::materials::{LightLayers, shader};
use super::noise_texture::{random_sequence, tiling_image, tiling_value_noise};
use super::{
    AMBIENT_COLOR, FIELD_SIZE, LightFieldFrame, LightFieldTextures, STAR_COLOR,
    update_light_field_frame,
};

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "fog_material.wesl");
    app.init_resource::<FogNoise>()
        .add_plugins(MaterialPlugin::<FogMaterial>::default())
        .add_systems(
            PostUpdate,
            update_fog_materials.after(update_light_field_frame),
        );
}

/// The layer of space fog fills (world z, m): from the plane to a little above the tallest
/// rocks' tops (`AsteroidShape::MAX_HEIGHT / 2`).
pub const FOG_BOTTOM: f32 = 0.0;
pub const FOG_TOP: f32 = 4.0;

/// Texels along each side of the fog's noise texture.
const NOISE_TEXELS: usize = 64;
/// The noise in each channel of the texture: (lattice cells along each side, weight) per
/// octave. r = billows (`NOISE_CELLS` in `fog_material.wesl` is its coarse octave's cells),
/// g = clumps, larger, b and a = a sideways push that warps the billows into folds (and,
/// read far more stretched out, the fog's colour).
const NOISE_CHANNELS: [&[(usize, f32)]; 4] = [
    &[(8, 0.65), (16, 0.35)],
    &[(4, 0.7), (8, 0.3)],
    &[(8, 1.0)],
    &[(8, 1.0)],
];

/// The fog's noise: smooth value noise in a 3D texture that tiles, four noises in its
/// channels (`NOISE_CHANNELS`).
#[derive(Resource)]
pub struct FogNoise(Handle<Image>);

impl FromWorld for FogNoise {
    fn from_world(world: &mut World) -> Self {
        Self(world.resource_mut::<Assets<Image>>().add(bake_fog_noise()))
    }
}

/// The four noises of `NOISE_CHANNELS`, interleaved per texel.
fn bake_fog_noise() -> Image {
    let mut random = random_sequence(0x2545_f491);
    let channels: Vec<Vec<f32>> = NOISE_CHANNELS
        .iter()
        .map(|octaves| tiling_value_noise(&mut random, NOISE_TEXELS, octaves))
        .collect();
    let data = (0..NOISE_TEXELS.pow(3))
        .flat_map(|texel| {
            channels
                .iter()
                .map(move |channel| (channel[texel].clamp(0.0, 1.0) * 255.0).round() as u8)
        })
        .collect();
    tiling_image(NOISE_TEXELS, data)
}

/// A fog cloud's volume. One per cloud: it holds the cloud's blobs.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct FogMaterial {
    #[uniform(0)]
    params: FogParams,
    #[texture(1, dimension = "2d_array")]
    #[sampler(2)]
    star_light: Handle<Image>,
    #[texture(3, dimension = "2d_array")]
    source_light: Handle<Image>,
    #[texture(4, dimension = "2d_array")]
    sight: Handle<Image>,
    #[texture(5, dimension = "3d")]
    #[sampler(6)]
    noise: Handle<Image>,
    #[texture(7, dimension = "2d_array")]
    cloud_shade: Handle<Image>,
}

/// Must match `FogParams` in `fog_material.wesl`.
#[derive(ShaderType, Clone)]
struct FogParams {
    /// Per blob: xy = centre, z = radius, w = density (see `FogBlob`).
    blobs: [Vec4; FogCloud::MAX_BLOBS],
    blob_count: u32,
    wispiness: f32,
    noise_scale: f32,
    /// Unit vector towards the star.
    star_direction: Vec3,
    /// `AMBIENT_COLOR` and `STAR_COLOR`, which WESL can't import from Rust.
    ambient_color: Vec3,
    star_color: Vec3,
    field_size: f32,
    bottom: f32,
    top: f32,
    light_layers: LightLayers,
}

/// How a kind of cloud looks at its edge.
struct FogLooks {
    /// How far into the cloud the noise eats (0..1): near 0, only the outermost rim breaks
    /// up; near 1, the thin parts are all wisps.
    wispiness: f32,
    /// Size (m) of the noise's billows.
    noise_scale: f32,
}

impl FogLooks {
    fn of(kind: FogKind) -> Self {
        let (wispiness, noise_scale) = match kind {
            FogKind::Heap => (0.75, 7.0),
            FogKind::Bank => (0.65, 9.0),
            FogKind::Patch => (0.5, 5.0),
            FogKind::Veil => (0.95, 10.0),
        };
        Self {
            wispiness,
            noise_scale,
        }
    }
}

impl FogMaterial {
    pub fn new(textures: &LightFieldTextures, noise: &FogNoise, cloud: &FogCloud) -> Self {
        let mut blobs = [Vec4::ZERO; FogCloud::MAX_BLOBS];
        for (packed, blob) in blobs.iter_mut().zip(cloud.blobs()) {
            *packed = blob.center.extend(blob.radius).extend(blob.density);
        }
        let looks = FogLooks::of(cloud.kind());
        Self {
            params: FogParams {
                blobs,
                blob_count: cloud.blobs().len() as u32,
                wispiness: looks.wispiness,
                noise_scale: looks.noise_scale,
                star_direction: Vec3::Z,
                ambient_color: AMBIENT_COLOR,
                star_color: STAR_COLOR,
                field_size: FIELD_SIZE,
                bottom: FOG_BOTTOM,
                top: FOG_TOP,
                light_layers: LightLayers::default(),
            },
            star_light: textures.star_light.clone(),
            source_light: textures.source_light.clone(),
            sight: textures.sight.clone(),
            noise: noise.0.clone(),
            cloud_shade: textures.cloud_shade.clone(),
        }
    }
}

impl Material for FogMaterial {
    fn fragment_shader() -> ShaderRef {
        shader(embedded_path!("fog_material.wesl"))
    }

    /// The march composites the fog's light (premultiplied) and coverage.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }
}

/// Keep the light layers on the fields traced this frame, and the star where it is.
fn update_fog_materials(frame: Res<LightFieldFrame>, mut materials: ResMut<Assets<FogMaterial>>) {
    let light_layers = LightLayers::of(&frame);
    let star_direction = frame.star_direction();
    if materials.iter().all(|(_, material)| {
        material.params.light_layers == light_layers
            && material.params.star_direction == star_direction
    }) {
        return;
    }
    for (_, material) in materials.iter_mut() {
        material.params.light_layers = light_layers;
        material.params.star_direction = star_direction;
    }
}
