//! Fog clouds (`kyper_sim::fog`) drawn as a volume: each view ray is marched through a thin
//! layer of space above the plane, as high as the rocks, and composited front to back over
//! the scene. The density is the sim's cloud shape times drifting 3D noise (looks only). Each
//! sample is lit like the rock surfaces read the light textures: by its height against the
//! star ceiling, so a rock's shadow cuts through the cloud at the right height, plus the
//! light sources' light and some ambient light; and it is fogged in sight shadow.
//!
//! The march stops at whatever opaque thing the ray hits first (from the depth prepass), so
//! ships and rocks inside a cloud are covered by the fog in front of them only.
//!
//! The noise is baked once into a small tiling 3D texture (`FogNoise`) and read twice per
//! sample, at two scales drifting apart: computing value noise in the shader (three octaves,
//! 24 hashes a sample) made the fog cost about 2.5 times as much on the GPU.

use bevy::{
    asset::{RenderAssetUsages, embedded_asset, embedded_path},
    image::{ImageAddressMode, ImageFilterMode, ImageSampler, ImageSamplerDescriptor},
    prelude::*,
    render::render_resource::{AsBindGroup, Extent3d, ShaderType, TextureDimension, TextureFormat},
    shader::ShaderRef,
};
use kyper_sim::prelude::*;

use super::materials::{LightLayers, shader};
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
/// rocks' tops (`Occluder::MAX_HEIGHT / 2`).
pub const FOG_BOTTOM: f32 = 0.0;
pub const FOG_TOP: f32 = 4.0;

/// Texels along each side of the fog's noise texture.
const NOISE_TEXELS: usize = 64;
/// Lattice cells of the noise's two octaves along each side of the texture.
const NOISE_OCTAVE_CELLS: [usize; 2] = [8, 16];

/// The fog's noise: smooth value noise in a 3D texture that tiles, two octaves baked in.
#[derive(Resource)]
pub struct FogNoise(Handle<Image>);

impl FromWorld for FogNoise {
    fn from_world(world: &mut World) -> Self {
        Self(world.resource_mut::<Assets<Image>>().add(bake_fog_noise()))
    }
}

/// Value noise on a lattice that wraps around the texture's edges, so the texture tiles.
fn bake_fog_noise() -> Image {
    let mut state = 0x2545_f491_u32;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    };
    let octaves: Vec<Vec<f32>> = NOISE_OCTAVE_CELLS
        .iter()
        .map(|cells| (0..cells * cells * cells).map(|_| random()).collect())
        .collect();
    let smooth = |t: f32| t * t * (3.0 - 2.0 * t);
    let octave = |lattice: &[f32], cells: usize, texel: [usize; 3]| {
        let cell_texels = (NOISE_TEXELS / cells) as f32;
        let at = texel.map(|axis| axis as f32 / cell_texels);
        let base = at.map(|axis| axis.floor() as usize);
        let t = [0, 1, 2].map(|axis| smooth(at[axis].fract()));
        let value = |dx: usize, dy: usize, dz: usize| {
            let [x, y, z] = [
                (base[0] + dx) % cells,
                (base[1] + dy) % cells,
                (base[2] + dz) % cells,
            ];
            lattice[(z * cells + y) * cells + x]
        };
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let plane = |dz| {
            lerp(
                lerp(value(0, 0, dz), value(1, 0, dz), t[0]),
                lerp(value(0, 1, dz), value(1, 1, dz), t[0]),
                t[1],
            )
        };
        lerp(plane(0), plane(1), t[2])
    };
    let mut data = Vec::with_capacity(NOISE_TEXELS.pow(3));
    for z in 0..NOISE_TEXELS {
        for y in 0..NOISE_TEXELS {
            for x in 0..NOISE_TEXELS {
                let texel = [x, y, z];
                let value = 0.65 * octave(&octaves[0], NOISE_OCTAVE_CELLS[0], texel)
                    + 0.35 * octave(&octaves[1], NOISE_OCTAVE_CELLS[1], texel);
                data.push((value.clamp(0.0, 1.0) * 255.0).round() as u8);
            }
        }
    }
    let mut image = Image::new(
        Extent3d {
            width: NOISE_TEXELS as u32,
            height: NOISE_TEXELS as u32,
            depth_or_array_layers: NOISE_TEXELS as u32,
        },
        TextureDimension::D3,
        data,
        TextureFormat::R8Unorm,
        RenderAssetUsages::RENDER_WORLD,
    );
    image.sampler = ImageSampler::Descriptor(ImageSamplerDescriptor {
        address_mode_u: ImageAddressMode::Repeat,
        address_mode_v: ImageAddressMode::Repeat,
        address_mode_w: ImageAddressMode::Repeat,
        mag_filter: ImageFilterMode::Linear,
        min_filter: ImageFilterMode::Linear,
        ..default()
    });
    image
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
    /// Unit vector towards the star: the cloud shades its far side.
    towards_star: Vec3,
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
    /// Size (m) of the noise's largest features.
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
                ambient_color: AMBIENT_COLOR,
                star_color: STAR_COLOR,
                towards_star: Vec3::Z,
                field_size: FIELD_SIZE,
                bottom: FOG_BOTTOM,
                top: FOG_TOP,
                light_layers: LightLayers::default(),
            },
            star_light: textures.star_light.clone(),
            source_light: textures.source_light.clone(),
            sight: textures.sight.clone(),
            noise: noise.0.clone(),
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

/// Keep the fog on the sim's (possibly moving) star and the light layers on the fields
/// traced this frame.
fn update_fog_materials(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    frame: Res<LightFieldFrame>,
    mut materials: ResMut<Assets<FogMaterial>>,
) {
    let elevation = config.star_elevation;
    let towards_star = (config.star_direction(*tick) * elevation.cos()).extend(elevation.sin());
    let light_layers = LightLayers::of(&frame);
    let up_to_date = |params: &FogParams| {
        params.towards_star == towards_star && params.light_layers == light_layers
    };
    if materials
        .iter()
        .all(|(_, material)| up_to_date(&material.params))
    {
        return;
    }
    for (_, material) in materials.iter_mut() {
        material.params.towards_star = towards_star;
        material.params.light_layers = light_layers;
    }
}
