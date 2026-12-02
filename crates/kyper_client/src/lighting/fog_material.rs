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
//! Each cloud has a faint colour of its own (`FogLooks`), picked from its kind and where it
//! lies, so it repeats with the world seed.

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
/// The noise in each channel of the texture: (lattice cells along each side, weight) per
/// octave. r = billows (`NOISE_CELLS` in `fog_material.wesl` is its coarse octave's cells),
/// g = clumps, larger, b and a = a sideways push that warps the billows into folds.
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

/// Value noise on a lattice that wraps around the texture's edges, so the texture tiles.
fn bake_fog_noise() -> Image {
    let mut state = 0x2545_f491_u32;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    };
    let channels: Vec<Vec<(usize, f32, Vec<f32>)>> = NOISE_CHANNELS
        .iter()
        .map(|octaves| {
            octaves
                .iter()
                .map(|&(cells, weight)| {
                    let lattice = (0..cells * cells * cells).map(|_| random()).collect();
                    (cells, weight, lattice)
                })
                .collect()
        })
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
    let mut data = Vec::with_capacity(NOISE_TEXELS.pow(3) * channels.len());
    for z in 0..NOISE_TEXELS {
        for y in 0..NOISE_TEXELS {
            for x in 0..NOISE_TEXELS {
                for octaves in &channels {
                    let value: f32 = octaves
                        .iter()
                        .map(|(cells, weight, lattice)| weight * octave(lattice, *cells, [x, y, z]))
                        .sum();
                    data.push((value.clamp(0.0, 1.0) * 255.0).round() as u8);
                }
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
        TextureFormat::Rgba8Unorm,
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
    /// The cloud's own colour, between these two from place to place (see `FogLooks`).
    tints: [Vec3; 2],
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

/// How a cloud looks: its edge, from its kind, and its colour.
struct FogLooks {
    /// How far into the cloud the noise eats (0..1): near 0, only the outermost rim breaks
    /// up; near 1, the thin parts are all wisps.
    wispiness: f32,
    /// Size (m) of the noise's billows.
    noise_scale: f32,
    /// The cloud's colour: what it scatters, relative to a neutral grey (about 1 in
    /// luminance). It drifts between the two from clump to clump.
    tints: [Vec3; 2],
}

/// Faint colours a cloud can have. Kept close to grey, so the HUD, ships and the light
/// sources' colours stay what stands out.
mod tint {
    use bevy::math::Vec3;

    pub const GREY: Vec3 = Vec3::new(1.0, 1.0, 1.0);
    pub const COLD_BLUE: Vec3 = Vec3::new(0.9, 0.99, 1.14);
    pub const DUST_BROWN: Vec3 = Vec3::new(1.1, 0.99, 0.86);
    pub const MOSS_GREEN: Vec3 = Vec3::new(0.93, 1.05, 0.93);
    pub const VIOLET: Vec3 = Vec3::new(1.06, 0.94, 1.14);
}

impl FogLooks {
    fn of(cloud: &FogCloud) -> Self {
        use tint::*;
        let (wispiness, noise_scale, palette): (_, _, &[[Vec3; 2]]) = match cloud.kind() {
            FogKind::Heap => (
                0.75,
                7.0,
                &[[GREY, DUST_BROWN], [COLD_BLUE, GREY], [GREY, VIOLET]],
            ),
            FogKind::Bank => (
                0.65,
                9.0,
                &[[DUST_BROWN, GREY], [GREY, MOSS_GREEN], [COLD_BLUE, GREY]],
            ),
            FogKind::Patch => (
                0.5,
                5.0,
                &[[MOSS_GREEN, GREY], [VIOLET, COLD_BLUE], [DUST_BROWN, GREY]],
            ),
            FogKind::Veil => (
                0.95,
                10.0,
                &[[COLD_BLUE, GREY], [COLD_BLUE, VIOLET], [VIOLET, GREY]],
            ),
        };
        // The cloud has no seed of its own, but its first blob lies where the seed put it.
        let anchor = cloud.blobs().first().map_or(Vec2::ZERO, |blob| blob.center);
        let pick = (anchor.x.to_bits() ^ anchor.y.to_bits().rotate_left(16))
            .wrapping_mul(0x9e37_79b9)
            >> 16;
        Self {
            wispiness,
            noise_scale,
            tints: palette[pick as usize % palette.len()],
        }
    }
}

impl FogMaterial {
    pub fn new(textures: &LightFieldTextures, noise: &FogNoise, cloud: &FogCloud) -> Self {
        let mut blobs = [Vec4::ZERO; FogCloud::MAX_BLOBS];
        for (packed, blob) in blobs.iter_mut().zip(cloud.blobs()) {
            *packed = blob.center.extend(blob.radius).extend(blob.density);
        }
        let looks = FogLooks::of(cloud);
        Self {
            params: FogParams {
                blobs,
                blob_count: cloud.blobs().len() as u32,
                wispiness: looks.wispiness,
                noise_scale: looks.noise_scale,
                tints: looks.tints,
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
