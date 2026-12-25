//! Fog clouds (`kyper_sim::fog`) drawn as a volume: each view ray is marched through a thin
//! layer of space above the plane, as high as the rocks, and composited front to back over
//! the scene. The density is the sim's cloud shape times drifting 3D noise (looks only). Each
//! sample is shaded like every medium (`media.wesl`): lit by the star where its shadow map
//! says it reaches, so a rock's shadow cuts through the cloud at the right height, dimmed by
//! the fog between it and the star (the clouds as a whole from `fog_shade.wesl`, less of
//! them higher up, and the billows close by from a short light march), plus the lamps'
//! light from the media grid (already dimmed by the fog it crossed) and some ambient light,
//! less of it deep below the billowing top; and it is fogged in sight shadow.
//!
//! The march stops at whatever opaque thing the ray hits first (from the depth prepass), so
//! ships and rocks inside a cloud are covered by the fog in front of them only.
//!
//! The noise is baked once into a small tiling 3D texture (`FogNoise`), four noises in its
//! four channels, and read six times per sample (two of them for the light march):
//! computing value noise in the shader (three octaves, 24 hashes a sample) made the fog
//! cost about 2.5 times as much on the GPU.
//!
//! The fog has a faint colour that drifts through space: a cloud can shift from one hue to
//! another across its extent, and clouds in different places differ (`fog_tint`).

use bevy::{
    asset::{embedded_asset, embedded_path},
    prelude::*,
    render::{
        render_resource::{AsBindGroup, ShaderType},
        storage::ShaderBuffer,
    },
    shader::ShaderRef,
};
use kyper_sim::prelude::*;

use super::materials::shader;
use super::noise_texture::{tiling_image, tiling_value_noise};
use super::{AMBIENT_COLOR, MediaGrid, STAR_COLOR, SceneBuffers};
use crate::random::decoration_random;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "fog_material.wesl");
    app.init_resource::<FogNoise>()
        .add_plugins(MaterialPlugin::<FogMaterial>::default());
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
pub struct FogNoise(pub(super) Handle<Image>);

impl FromWorld for FogNoise {
    fn from_world(world: &mut World) -> Self {
        Self(world.resource_mut::<Assets<Image>>().add(bake_fog_noise()))
    }
}

/// The four noises of `NOISE_CHANNELS`, interleaved per texel.
fn bake_fog_noise() -> Image {
    let mut random = decoration_random(0x2545_f491);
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
    #[texture(5, dimension = "3d")]
    #[sampler(6)]
    noise: Handle<Image>,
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

/// Must match `FogParams` in `fog_material.wesl`.
#[derive(ShaderType, Clone)]
struct FogParams {
    /// Per blob: xy = centre, z = radius, w = density (see `FogBlob`).
    blobs: [Vec4; FogCloud::MAX_BLOBS],
    blob_count: u32,
    wispiness: f32,
    noise_scale: f32,
    /// `AMBIENT_COLOR` and `STAR_COLOR`, which WESL can't import from Rust.
    ambient_color: Vec3,
    star_color: Vec3,
    bottom: f32,
    top: f32,
}

/// How a kind of cloud looks at its edge.
pub(super) struct FogLooks {
    /// How far into the cloud the noise eats (0..1): near 0, only the outermost rim breaks
    /// up; near 1, the thin parts are all wisps.
    pub wispiness: f32,
    /// Size (m) of the noise's billows.
    pub noise_scale: f32,
}

impl FogLooks {
    pub fn of(kind: FogKind) -> Self {
        let (wispiness, noise_scale) = match kind {
            FogKind::Heap => (0.75, 7.0),
            FogKind::Bank => (0.65, 9.0),
            FogKind::Patch => (0.5, 5.0),
            FogKind::Veil => (0.95, 10.0),
            // Small, close billows, so it reads as smoke, not a cloud.
            FogKind::Smoke => (0.55, 2.5),
            // Smaller and more torn: a wisp, gone soon.
            FogKind::Gas => (0.8, 1.6),
        };
        Self {
            wispiness,
            noise_scale,
        }
    }
}

impl FogMaterial {
    pub fn new(
        grid: &MediaGrid,
        scene_buffers: &SceneBuffers,
        noise: &FogNoise,
        cloud: &FogCloud,
    ) -> Self {
        let looks = FogLooks::of(cloud.kind());
        let mut material = Self {
            params: FogParams {
                blobs: [Vec4::ZERO; FogCloud::MAX_BLOBS],
                blob_count: 0,
                wispiness: looks.wispiness,
                noise_scale: looks.noise_scale,
                ambient_color: AMBIENT_COLOR,
                star_color: STAR_COLOR,
                bottom: FOG_BOTTOM,
                top: FOG_TOP,
            },
            noise: noise.0.clone(),
            slice_lamps: scene_buffers.slice_lamps.clone(),
            slice_rows: scene_buffers.slice_rows.clone(),
            fog_clouds: scene_buffers.fog_clouds.clone(),
            media_grid: grid.light.clone(),
        };
        material.set_blobs(cloud);
        material
    }

    /// Takes `cloud`'s blobs, as they are now (smoke thickens and thins out, gas drifts and spreads).
    pub fn set_blobs(&mut self, cloud: &FogCloud) {
        self.params.blobs = [Vec4::ZERO; FogCloud::MAX_BLOBS];
        for (packed, blob) in self.params.blobs.iter_mut().zip(cloud.blobs()) {
            *packed = blob.center.extend(blob.radius).extend(blob.density);
        }
        self.params.blob_count = cloud.blobs().len() as u32;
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
