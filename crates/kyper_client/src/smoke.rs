//! Smoke that reacts to light: **six-way lighting**, the technique games use for lit smoke
//! sprites (Unity's VFX Graph "six-way smoke lit", Unreal's 6-point lightmaps).
//!
//! Each smoke sprite stores how it looks lit from the right, top, front, left, bottom and
//! back (`SmokeLightmaps`), so at runtime the light direction blends them: the smoke gets
//! a bright rim towards the star, self-shadowed folds and a dark far side, from any angle,
//! with no normals. Where games bake the maps from a fluid simulation, we bake them at
//! startup from procedural 3D density volumes: light is marched through each volume along
//! the six axes, with a cheap multiple-scattering approximation, and the view ray composites
//! it front to back.
//!
//! On top of that, `SixWaySmokeModifier` reads the media grid (`crate::lighting::MediaGrid`)
//! at each fragment and shades with the media's model (`media.wesl`): smoke in a rock's star
//! shadow or under a fog cloud goes dark, ship lights and blast flashes light it up in their
//! colours, and out of the view's sight it is fogged. Puffs erode as they age, so they thin out into wisps instead of fading as
//! a whole. Fire is the particle's emissive colour, brightest where the smoke is thick, and
//! it lights the smoke's underside.

use std::borrow::Cow;

use bevy::{
    asset::RenderAssetUsages,
    prelude::*,
    render::render_resource::{Extent3d, TextureDimension, TextureFormat},
};
use bevy_hanabi::prelude::*;
use noise::{Fbm, MultiFractal, NoiseFn, Perlin};

use crate::lighting::{AMBIENT_COLOR, MEDIA_WGSL, STAR_COLOR};

/// Sprites in the smoke atlases, along each side: `SMOKE_GRID²` different puffs.
pub const SMOKE_GRID: u32 = 3;
/// Voxels along each side of a puff's density volume, and texels along each side of its
/// sprite.
const VOLUME_SIZE: usize = 64;
/// Extinction per unit of density, per volume width. Higher gives denser, darker cores.
const EXTINCTION: f32 = 7.0;

/// Smoke and blast dust take this much more of `AMBIENT_COLOR` than the scene materials: with
/// theirs, dark soot in a rock's shadow would be black on black space, and a cloud should
/// still read as one there. (The puffs' own all-around response, about 0.6 of their
/// opacity, is not what this makes up for: blast dust has none and takes the same gain.)
pub(crate) const SMOKE_AMBIENT_GAIN: f32 = 3.0;
/// Smoke is a fairly dark grey soot.
const SMOKE_ALBEDO: Vec3 = Vec3::new(0.26, 0.245, 0.23);
/// How strongly the fire lights the smoke from inside and below.
const FIRE_UNDERGLOW: f32 = 1.2;
/// How much each puff's own six-way lighting shows (0: none, 1: all). The cloud's shading
/// across all puffs does the rest.
const PUFF_CONTRAST: f32 = 0.5;
/// How dark the cloud's far side gets in its own shadow.
const CLOUD_EXTINCTION: f32 = 3.2;
/// Features of the noise that breaks the puffs up, per blast radius.
const CLOUD_NOISE_SCALE: f32 = 2.2;
/// Smoke scatters light sources' light this much more strongly than the materials' base
/// response: it fills a headlight beam, so a lit cloud should glow.
const SMOKE_SOURCE_GAIN: f32 = 1.8;
/// How far apart (m) the media grid is read to tell which way a lamp's light comes from.
const SOURCE_GRADIENT_STEP: f32 = 0.5;
/// How quickly a change in light across that step counts as light from one side.
const SOURCE_DIRECTION_SHARPNESS: f32 = 4.0;
/// Erosion starts at this share of a puff's life and eats away up to this much opacity.
const EROSION_START: f32 = 0.35;
const EROSION_END: f32 = 0.85;

/// The six-way lightmaps of the smoke atlas, as two textures. `positive`: lit from +x
/// (sprite right), +y (sprite up), +z (from the camera) in rgb, and opacity in a.
/// `negative`: lit from -x, -y, -z in rgb. All premultiplied by opacity.
pub struct SmokeLightmaps {
    pub positive: Image,
    pub negative: Image,
}

/// Bakes `SMOKE_GRID²` puffs, one thread each. Runs once at startup, before the window
/// opens: about 0.8 s on one thread, in dev and release alike, mostly the noise in
/// `density_volume`.
pub fn bake_smoke_lightmaps() -> SmokeLightmaps {
    let size = SMOKE_GRID as usize * VOLUME_SIZE;
    let mut positive = vec![[0.0f32; 4]; size * size];
    let mut negative = vec![[0.0f32; 4]; size * size];
    let puffs: Vec<_> = std::thread::scope(|scope| {
        let bakes: Vec<_> = (0..SMOKE_GRID * SMOKE_GRID)
            .map(|sprite| scope.spawn(move || bake_puff(&density_volume(sprite))))
            .collect();
        bakes
            .into_iter()
            .map(|bake| bake.join().expect("baking a smoke puff panicked"))
            .collect()
    });
    for (sprite, lightmaps) in (0..SMOKE_GRID * SMOKE_GRID).zip(puffs) {
        let origin_x = (sprite % SMOKE_GRID) as usize * VOLUME_SIZE;
        let origin_y = (sprite / SMOKE_GRID) as usize * VOLUME_SIZE;
        for row in 0..VOLUME_SIZE {
            for column in 0..VOLUME_SIZE {
                let texel = (origin_y + row) * size + origin_x + column;
                let (lit, opacity) = lightmaps[row * VOLUME_SIZE + column];
                positive[texel] = [lit[0], lit[1], lit[2], opacity];
                negative[texel] = [lit[3], lit[4], lit[5], opacity];
            }
        }
    }
    SmokeLightmaps {
        positive: atlas_image(size, &positive),
        negative: atlas_image(size, &negative),
    }
}

/// Density (0..1) of one lumpy puff: a few overlapping blobs, their surface broken up by two
/// octaves of fractal noise, so it reads as billowing rather than as a ball. Indexed
/// `[z][y][x]`, with z towards the camera and y up the sprite.
fn density_volume(seed: u32) -> Vec<f32> {
    let billows = Fbm::<Perlin>::new(seed).set_octaves(4).set_frequency(2.2);
    let detail = Fbm::<Perlin>::new(seed + 100)
        .set_octaves(3)
        .set_frequency(6.0);
    let mut random = xorshift(seed.wrapping_mul(0x9e37_79b9) | 1);
    let blobs: Vec<(Vec3, f32)> = (0..4)
        .map(|_| {
            let center = Vec3::new(random() - 0.5, random() - 0.5, (random() - 0.5) * 0.6) * 0.55;
            (center, 0.32 + 0.16 * random())
        })
        .collect();
    let mut volume = vec![0.0; VOLUME_SIZE * VOLUME_SIZE * VOLUME_SIZE];
    for z in 0..VOLUME_SIZE {
        for y in 0..VOLUME_SIZE {
            for x in 0..VOLUME_SIZE {
                let point = (Vec3::new(x as f32, y as f32, z as f32) + 0.5) / VOLUME_SIZE as f32
                    * 2.0
                    - 1.0;
                let shape = blobs
                    .iter()
                    .map(|(center, radius)| 1.0 - point.distance(*center) / radius)
                    .fold(f32::MIN, f32::max);
                let sample = |noise: &Fbm<Perlin>| {
                    noise.get([point.x as f64, point.y as f64, point.z as f64]) as f32
                };
                let surface = shape + 0.5 * sample(&billows) + 0.2 * sample(&detail);
                // Fades out before the volume's edge, so no sprite shows a square border.
                let edge = 1.0 - smoothstep(0.8, 0.98, point.length());
                volume[(z * VOLUME_SIZE + y) * VOLUME_SIZE + x] =
                    smoothstep(-0.15, 0.9, surface).powf(1.5) * edge;
            }
        }
    }
    volume
}

/// Per texel: light from +x, +y, +z, -x, -y, -z, and opacity, seen from the camera (+z).
fn bake_puff(volume: &[f32]) -> Vec<([f32; 6], f32)> {
    let n = VOLUME_SIZE;
    let step = 2.0 / n as f32;
    let index = |x: usize, y: usize, z: usize| (z * n + y) * n + x;
    // Optical depth from each voxel to the volume's edge towards each light (half the voxel
    // itself included), by sweeping along the axis. Directions: +x, +y, +z, -x, -y, -z.
    let mut depths = vec![[0.0f32; 6]; n * n * n];
    for a in 0..n {
        for b in 0..n {
            // Coordinates of the i-th voxel along each axis, for the line (a, b).
            let along = |axis: usize, i: usize| match axis {
                0 => index(i, a, b),
                1 => index(a, i, b),
                _ => index(a, b, i),
            };
            for axis in 0..3 {
                // Light from +axis enters at the high end.
                let mut sum = 0.0;
                for i in (0..n).rev() {
                    let density = volume[along(axis, i)];
                    depths[along(axis, i)][axis] = (sum + density * 0.5) * step * EXTINCTION;
                    sum += density;
                }
                let mut sum = 0.0;
                for i in 0..n {
                    let density = volume[along(axis, i)];
                    depths[along(axis, i)][axis + 3] = (sum + density * 0.5) * step * EXTINCTION;
                    sum += density;
                }
            }
        }
    }
    // Light scattered towards the camera: transmittance, plus two wider, weaker lobes that
    // stand in for light bouncing around inside the smoke, so thick parts aren't pitch black.
    let scattered = |depth: f32| {
        ((-depth).exp() + 0.5 * (-depth * 0.4).exp() + 0.25 * (-depth * 0.15).exp()) / 1.75
    };

    let mut texels = Vec::with_capacity(n * n);
    // Row 0 is the top of the sprite: +y.
    for row in 0..n {
        let y = n - 1 - row;
        for x in 0..n {
            let mut transmittance = 1.0;
            let mut lit = [0.0f32; 6];
            for z in (0..n).rev() {
                let voxel = index(x, y, z);
                let coverage = 1.0 - (-volume[voxel] * step * EXTINCTION).exp();
                if coverage <= 0.0 {
                    continue;
                }
                for (direction, light) in lit.iter_mut().enumerate() {
                    *light += transmittance * coverage * scattered(depths[voxel][direction]);
                }
                transmittance *= 1.0 - coverage;
            }
            texels.push((lit, 1.0 - transmittance));
        }
    }
    texels
}

/// sRGB-encoded rgb keeps precision in the dark folds; alpha stays linear.
fn atlas_image(size: usize, texels: &[[f32; 4]]) -> Image {
    let encode = |value: f32| {
        let value = value.clamp(0.0, 1.0);
        let srgb = if value <= 0.003_130_8 {
            value * 12.92
        } else {
            1.055 * value.powf(1.0 / 2.4) - 0.055
        };
        (srgb * 255.0).round() as u8
    };
    let data = texels
        .iter()
        .flat_map(|[r, g, b, a]| {
            [
                encode(*r),
                encode(*g),
                encode(*b),
                (a.clamp(0.0, 1.0) * 255.0).round() as u8,
            ]
        })
        .collect();
    Image::new(
        Extent3d {
            width: size as u32,
            height: size as u32,
            depth_or_array_layers: 1,
        },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    )
}

/// Small deterministic random numbers in `0..1`: the same puffs every run.
fn xorshift(seed: u32) -> impl FnMut() -> f32 {
    let mut state = seed.max(1);
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    }
}

fn smoothstep(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Texture slots the smoke effect must declare, in this order, and bind in its
/// `EffectMaterial`: the two lightmaps and the media grid.
pub const SMOKE_TEXTURE_SLOTS: [(&str, SlotDimension); 3] = [
    ("smoke_positive", SlotDimension::D2),
    ("smoke_negative", SlotDimension::D2),
    ("media_grid", SlotDimension::D2Array),
];

/// Shades smoke particles with the six-way lightmaps and the media grid (see the module
/// docs). Replaces the texture modifier: it samples the lightmaps itself. The particle's
/// colour is the fire: rgb is its glow, a how much smoke there is (0 while it's all fire).
#[derive(Debug, Clone, Copy, PartialEq, Reflect)]
pub struct SixWaySmokeModifier {
    /// The particle's rotation (rad), as given to its `OrientModifier`.
    pub rotation: ExprHandle,
    /// Unit vector towards the star.
    pub towards_star: ExprHandle,
    /// Which view's media grid covers the particle, as a float.
    pub light_view: ExprHandle,
    /// Where the blast went off (xy, world space), and its radius: the particles shade
    /// themselves as parts of one cloud around it.
    pub cloud_center: ExprHandle,
    pub cloud_radius: ExprHandle,
}

impl Modifier for SixWaySmokeModifier {
    fn context(&self) -> ModifierContext {
        ModifierContext::Render
    }

    fn as_render(&self) -> Option<&dyn RenderModifier> {
        Some(self)
    }

    fn as_render_mut(&mut self) -> Option<&mut dyn RenderModifier> {
        Some(self)
    }

    fn attributes(&self) -> Cow<'_, [Attribute]> {
        Cow::Borrowed(&[
            Attribute::POSITION,
            Attribute::SIZE,
            Attribute::AGE,
            Attribute::LIFETIME,
        ])
    }

    fn boxed_clone(&self) -> BoxedModifier {
        Box::new(*self)
    }

    fn apply(&self, _: &mut Module, _: &mut ShaderWriter) -> Result<(), ExprError> {
        Err(ExprError::TypeError(
            "SixWaySmokeModifier only renders".to_string(),
        ))
    }
}

impl RenderModifier for SixWaySmokeModifier {
    fn apply_render(
        &self,
        module: &mut Module,
        context: &mut RenderContext,
    ) -> Result<(), ExprError> {
        context.set_needs_uv();
        context.set_needs_particle_fragment();
        let rotation = context.eval(module, self.rotation)?;
        let towards_star = context.eval(module, self.towards_star)?;
        let light_view = context.eval(module, self.light_view)?;
        let cloud_center = context.eval(module, self.cloud_center)?;
        let cloud_radius = context.eval(module, self.cloud_radius)?;
        context.render_extra += SMOKE_NOISE_WGSL;
        context.render_extra += MEDIA_WGSL;
        let vec3 = |v: Vec3| format!("vec3<f32>({:.4}, {:.4}, {:.4})", v.x, v.y, v.z);
        // The particle quad spans (u - 0.5, 0.5 - v) of its sprite along the axes the
        // `OrientModifier` turns by the rotation: x = (cos, sin), y = (sin, -cos). The
        // lightmaps' x and y are the sprite's, and z points at the camera.
        context.fragment_code += &format!(
            r#"{{
    let positive = textureSample(material_texture_0, material_sampler_0, uv);
    let negative = textureSample(material_texture_1, material_sampler_1, uv);
    let progress = clamp(particle.age / particle.lifetime, 0.0, 1.0);

    let angle = {rotation};
    let axis_x = vec2<f32>(cos(angle), sin(angle));
    let axis_y = vec2<f32>(sin(angle), -cos(angle));
    let to_star = {towards_star};
    let star_local = vec3<f32>(dot(to_star.xy, axis_x), dot(to_star.xy, axis_y), to_star.z);
    let six_way = positive.rgb * max(star_local, vec3<f32>(0.0)) + negative.rgb * max(-star_local, vec3<f32>(0.0));
    // Light sources and ambient light come from all around: the average of the six maps.
    let all_around = (positive.r + positive.g + positive.b + negative.r + negative.g + negative.b) / 6.0;
    // Each puff's own lighting, softened, so puffs don't each show a crisp rim.
    let from_star = mix(all_around * 1.5, six_way.x + six_way.y + six_way.z, {puff_contrast:.3});

    // Where this fragment is in the world, to read the media grid there.
    let sprite = fract(uv * {grid:.1}) - 0.5;
    let world = particle.position.xy + (sprite.x * axis_x - sprite.y * axis_y) * particle.size;
    let view = u32({light_view} + 0.5);
    let height = particle.position.z;
    let here = media_grid_light(material_texture_2, material_sampler_2, view, vec3<f32>(world, height));
    let in_sight = media_grid_in_sight(material_texture_2, material_sampler_2, view, world);
    // The lamps' light, in their colours, and how strong it is overall.
    let sources = here.rgb;
    let luminance = vec3<f32>(0.2126, 0.7152, 0.0722);
    let source_level = dot(luminance, sources);
    let star_reaches = here.a;

    // The whole cloud as one volume: a sphere that billows out and thins with age. Light
    // from the star crosses the cloud to reach this point, so the far side is in the
    // cloud's own shadow and the core is darker, across puffs rather than within each.
    let cloud_radius = {cloud_radius};
    let offset = world - {cloud_center};
    let extent = cloud_radius * (0.55 + 0.95 * (1.0 - exp(-2.5 * particle.age)));
    let thickness = 1.0 - 0.7 * smoothstep(0.3, 1.0, progress);
    let star_flat = normalize(to_star.xy + vec2<f32>(1e-5, 0.0));
    let along = dot(offset, star_flat);
    let chord = max(-along + sqrt(max(along * along - dot(offset, offset) + extent * extent, 0.0)), 0.0);
    let cloud_depth = {cloud_extinction:.3} * chord / extent * thickness;
    let cloud_light = (exp(-cloud_depth) + 0.5 * exp(-0.3 * cloud_depth)) / 1.5;
    let core = clamp(1.0 - length(offset) / extent, 0.0, 1.0);

    // Lamps (ship lights, sentry searchlights, blast flashes). The grid only says how much of
    // their light arrives, not from where, so the direction is read from how it changes
    // around this point: it grows towards the lamp. Smoke then gets a lit side towards the
    // light and its own shadow on the far side, like with the star.
    let step = {gradient_step:.3};
    let source_at = vec4<f32>(
        dot(luminance, media_grid_light(material_texture_2, material_sampler_2, view, vec3<f32>(world + vec2<f32>(step, 0.0), height)).rgb),
        dot(luminance, media_grid_light(material_texture_2, material_sampler_2, view, vec3<f32>(world - vec2<f32>(step, 0.0), height)).rgb),
        dot(luminance, media_grid_light(material_texture_2, material_sampler_2, view, vec3<f32>(world + vec2<f32>(0.0, step), height)).rgb),
        dot(luminance, media_grid_light(material_texture_2, material_sampler_2, view, vec3<f32>(world - vec2<f32>(0.0, step), height)).rgb),
    );
    let source_gradient = vec2<f32>(source_at.x - source_at.y, source_at.z - source_at.w);
    let source_strength = length(source_gradient);
    // How clearly the light comes from one side: 0 in the middle of an even pool.
    let directed = clamp(source_strength / max(source_level, 1e-3) * {direction_sharpness:.3}, 0.0, 1.0);
    let towards_source_flat = source_gradient / max(source_strength, 1e-5);
    // Lights sit in the plane, just below the smoke.
    let towards_source = normalize(vec3<f32>(towards_source_flat, 0.25));
    let source_local = vec3<f32>(dot(towards_source.xy, axis_x), dot(towards_source.xy, axis_y), towards_source.z);
    let source_six_way = positive.rgb * max(source_local, vec3<f32>(0.0)) + negative.rgb * max(-source_local, vec3<f32>(0.0));
    let from_source = mix(all_around * 1.5, source_six_way.x + source_six_way.y + source_six_way.z, {puff_contrast:.3} * directed);
    let source_along = dot(offset, towards_source_flat);
    let source_chord = max(-source_along + sqrt(max(source_along * source_along - dot(offset, offset) + extent * extent, 0.0)), 0.0);
    let source_depth = {cloud_extinction:.3} * source_chord / extent * thickness * directed;
    let source_cloud_light = (exp(-source_depth) + 0.5 * exp(-0.3 * source_depth)) / 1.5;

    // The media's shading, with the star, the lamps and the ambient light each shaded by the
    // puffs and the cloud as a whole.
    let lit = media_light(
        {star_color},
        star_reaches * cloud_light * from_star,
        sources * source_cloud_light * from_source,
        {source_gain:.3},
        {ambient_gain:.3} * {ambient_color} * all_around * (1.0 - 0.5 * core * thickness),
    );
    let smoke = {albedo} * mix(fogged(lit), lit, in_sight) * color.a;
    // Fire glows brightest in the thick parts and the cloud's core, and lights the smoke's
    // underside.
    let fire = color.rgb * (positive.a * positive.a + {underglow:.3} * negative.b) * (0.45 + 1.1 * core);

    // Noise anchored to the cloud, not to each puff, slowly churning: it breaks the puffs'
    // outlines up by one pattern, so they merge into one billowing mass.
    let churn = smoke_noise(offset / cloud_radius * {noise_scale:.3} + vec2<f32>(0.0, sim_params.time * 0.12));
    let breakup = mix(0.35, 1.3, churn);
    let density = positive.a * breakup;
    // Erosion: the thin parts go first, so the cloud breaks up into wisps, with a soft edge.
    let erosion = smoothstep({erosion_start:.3}, 1.0, progress) * {erosion_end:.3};
    let kept = smoothstep(erosion - 0.15, erosion + 0.3, density) * min(breakup, 1.0);
    color = vec4<f32>(smoke + fire, positive.a * color.a) * kept;
}}
"#,
            grid = SMOKE_GRID as f32,
            star_color = vec3(STAR_COLOR),
            source_gain = SMOKE_SOURCE_GAIN,
            gradient_step = SOURCE_GRADIENT_STEP,
            direction_sharpness = SOURCE_DIRECTION_SHARPNESS,
            ambient_gain = SMOKE_AMBIENT_GAIN,
            ambient_color = vec3(AMBIENT_COLOR),
            albedo = vec3(SMOKE_ALBEDO),
            underglow = FIRE_UNDERGLOW,
            erosion_start = EROSION_START,
            erosion_end = EROSION_END,
            puff_contrast = PUFF_CONTRAST,
            cloud_extinction = CLOUD_EXTINCTION,
            noise_scale = CLOUD_NOISE_SCALE,
        );
        Ok(())
    }

    fn boxed_render_clone(&self) -> Box<dyn RenderModifier> {
        Box::new(*self)
    }

    fn as_modifier(&self) -> &dyn Modifier {
        self
    }
}

/// Smooth 2D value noise, three octaves, in `0..1`, for the fragment shader.
pub(crate) const SMOKE_NOISE_WGSL: &str = r#"
fn smoke_noise_hash(cell: vec2<f32>) -> f32 {
    return fract(sin(dot(cell, vec2<f32>(127.1, 311.7))) * 43758.5453);
}

fn smoke_noise_octave(point: vec2<f32>) -> f32 {
    let cell = floor(point);
    let t = fract(point);
    let s = t * t * (3.0 - 2.0 * t);
    let bottom = mix(smoke_noise_hash(cell), smoke_noise_hash(cell + vec2<f32>(1.0, 0.0)), s.x);
    let top = mix(smoke_noise_hash(cell + vec2<f32>(0.0, 1.0)), smoke_noise_hash(cell + vec2<f32>(1.0, 1.0)), s.x);
    return mix(bottom, top, s.y);
}

fn smoke_noise(point: vec2<f32>) -> f32 {
    let turned = mat2x2<f32>(0.8, 0.6, -0.6, 0.8);
    let second = turned * point * 2.03 + vec2<f32>(5.2, 1.3);
    let third = turned * second * 2.01 + vec2<f32>(1.7, 9.2);
    return (smoke_noise_octave(point) * 0.55 + smoke_noise_octave(second) * 0.3 + smoke_noise_octave(third) * 0.15);
}
"#;
