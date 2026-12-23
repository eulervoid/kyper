//! The retro look (F2, `RetroLooks`): a pass over each view's finished image (after the
//! lighting, TAA, bloom and the tone curve) that cuts it down to a few levels with ordered
//! dithering, for a crisp, structured look at full resolution. The view tiles of the
//! composite draw their image through it (`RetroMaterial`), so the HUD and menus stay clean.
//!
//! The dither pattern is anchored to the plane, not the screen: it moves with the world as
//! the camera follows its ship, so the world doesn't slide under a fixed screen door.

use bevy::{
    asset::{AssetPath, embedded_asset, embedded_path},
    prelude::*,
    render::render_resource::{AsBindGroup, ShaderType},
    shader::ShaderRef,
    sprite_render::{Material2d, Material2dPlugin},
};

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "retro.wesl");
    app.register_type::<RetroLooks>()
        .insert_resource(RetroLooks::from_env())
        .add_plugins(Material2dPlugin::<RetroMaterial>::default());
}

/// How the views' images are cut down to fewer levels (F2).
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
#[reflect(Resource)]
pub struct RetroLooks {
    pub mode: RetroMode,
    /// Levels per channel: of perceived lightness (`RetroMode::Lightness`) or of each of red,
    /// green and blue (`RetroMode::Channels`). Unused by the palette.
    pub levels: u32,
    /// How the levels are spread over the range: 1 evenly, above 1 more of them in the dark,
    /// so dim space and shade get fine steps instead of a field of dots.
    pub dark_levels: f32,
    pub pattern: DitherPattern,
    /// Physical pixels along each side of a dither cell: on a dense display, single pixels
    /// blur into grey.
    pub cell_size: u32,
    /// 0 rounds to the nearest level (hard bands), 1 dithers across the whole step.
    pub dither_strength: f32,
}

impl Default for RetroLooks {
    fn default() -> Self {
        Self {
            mode: RetroMode::Off,
            levels: 6,
            dark_levels: 2.0,
            pattern: DitherPattern::Bayer4,
            cell_size: 2,
            dither_strength: 1.0,
        }
    }
}

impl RetroLooks {
    /// The defaults, with the mode from `KYPER_RETRO` (`lightness`, `channels`, `palette`),
    /// for screenshots.
    fn from_env() -> Self {
        let mode = match std::env::var("KYPER_RETRO").as_deref() {
            Ok("lightness") => RetroMode::Lightness,
            Ok("channels") => RetroMode::Channels,
            Ok("palette") => RetroMode::Palette,
            Ok(other) => {
                warn!("KYPER_RETRO={other}: expected lightness, channels or palette");
                RetroMode::Off
            }
            Err(_) => RetroMode::Off,
        };
        Self { mode, ..default() }
    }
}

/// What the retro pass reduces.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetroMode {
    /// The image as rendered.
    Off,
    /// Perceived lightness (OKLab L) in `levels` steps; hue and saturation stay smooth, so
    /// coloured light keeps its colour.
    Lightness,
    /// Each of red, green and blue in `levels` steps: few colours, the classic look.
    Channels,
    /// The nearest of a fixed palette (`retro.wesl`), dithered with the next nearest.
    Palette,
}

/// The threshold pattern that decides between the two nearest levels.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum DitherPattern {
    /// Ordered 4×4: coarse, clearly structured cross-hatching.
    Bayer4,
    /// Ordered 8×8: finer gradations, still structured.
    Bayer8,
    /// Interleaved gradient noise: unstructured, closer to film grain.
    Noise,
}

/// Draws a view's image through the retro pass, scaled up smoothly if it has fewer pixels than
/// its place on screen (`RenderScale`).
#[derive(Asset, TypePath, AsBindGroup, Debug, Clone)]
pub struct RetroMaterial {
    #[uniform(0)]
    pub params: RetroParams,
    #[texture(1)]
    #[sampler(2)]
    pub image: Handle<Image>,
}

/// `RetroParams` in `retro.wesl`.
#[derive(ShaderType, Debug, Clone, Default)]
pub struct RetroParams {
    /// `RetroMode`, as `MODE_*` in the shader.
    mode: u32,
    levels: u32,
    dark_levels: f32,
    /// `DitherPattern`, as `PATTERN_*` in the shader.
    pattern: u32,
    cell_size: u32,
    dither_strength: f32,
    /// Added to a pixel's position before it picks its threshold: the camera's position on
    /// the plane in pixels, so the pattern moves with the world.
    anchor: Vec2,
    /// The view's size on screen (physical px).
    screen_size: Vec2,
}

impl RetroParams {
    /// `looks` for a view that covers `screen_size` (physical px), whose camera sees the
    /// plane at `pixels_per_metre` on screen from `camera_position`.
    pub fn new(
        looks: &RetroLooks,
        camera_position: Vec2,
        pixels_per_metre: f32,
        screen_size: Vec2,
    ) -> Self {
        // The pattern repeats every 8 cells at most; wrapping keeps the anchor small, so it
        // stays exact in an f32 far from the origin.
        let period = (8 * looks.cell_size.max(1)) as f32;
        // Screen y points down, world y up.
        let anchor = Vec2::new(camera_position.x, -camera_position.y) * pixels_per_metre;
        Self {
            mode: match looks.mode {
                RetroMode::Off => 0,
                RetroMode::Lightness => 1,
                RetroMode::Channels => 2,
                RetroMode::Palette => 3,
            },
            levels: looks.levels.max(2),
            dark_levels: looks.dark_levels.max(0.1),
            pattern: match looks.pattern {
                DitherPattern::Bayer4 => 0,
                DitherPattern::Bayer8 => 1,
                DitherPattern::Noise => 2,
            },
            cell_size: looks.cell_size.max(1),
            dither_strength: looks.dither_strength.clamp(0.0, 1.0),
            anchor: anchor.round().rem_euclid(Vec2::splat(period)),
            screen_size,
        }
    }
}

impl Material2d for RetroMaterial {
    fn fragment_shader() -> ShaderRef {
        ShaderRef::Path(
            AssetPath::from_path_buf(embedded_path!("retro.wesl")).with_source("embedded"),
        )
    }
}
