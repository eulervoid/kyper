//! Lighting (PLAN §7.4). The star is Bevy's sun with a soft shadow map (`star`), the lamps
//! are Bevy's point and spot lights (`lamps`), and everything drawn in the world uses one
//! material, `SceneMaterial`, which adds the game's rules to Bevy's `StandardMaterial`. The
//! plane's cross-sections block the lamps and the views' ships' sight through the slice
//! visibility rows (`slice_rows`), which every material reads. The fog clouds absorb the
//! light they cross (`fog_shade.wesl`), for surfaces and media alike.
//!
//! The media (fog clouds, smoke, blast dust, the dust motes, and the glowing dust, grid and
//! explosion glows) are shaded by one model (`media.wesl`), from the light in the media grid
//! (`media_grid`), which a compute pass per view fills from the same lights, rows and shadow
//! map.

use bevy::{
    asset::{RenderAssetUsages, embedded_asset},
    prelude::*,
    render::{
        RenderApp,
        extract_resource::{ExtractResource, ExtractResourcePlugin},
        render_resource::ShaderType,
        storage::ShaderBuffer,
    },
};
use kyper_sim::prelude::*;

mod cutaway;
mod fog_material;
mod fog_sheets;
mod haze;
mod lamps;
mod materials;
mod media_grid;
mod model_texture;
mod mote_motion;
mod nebula;
mod noise_texture;
mod occlusion;
mod preview_material;
mod rock_texture;
mod scene_looks;
mod scene_material;
mod shield_material;
mod slice_rows;
mod slice_rows_pipeline;
mod star;
mod warp_material;

pub use fog_material::{FOG_BOTTOM, FOG_TOP, FogMaterial, FogNoise};
pub use fog_sheets::{FogSheetsMaps, FogSheetsMaterial, FogStyle};
pub use haze::HazeLooks;
pub use lamps::LampLooks;
pub use materials::GlowMaterial;
pub(crate) use media_grid::MediaFrame;
pub use media_grid::MediaGrid;
pub use model_texture::ModelTexture;
pub use mote_motion::MoteMotionMaterial;
pub use nebula::NebulaMaterial;
pub use occlusion::OcclusionLooks;
pub use preview_material::{PreviewMaterial, preview_material};
pub use rock_texture::RockTextures;
pub use scene_looks::SceneLooks;
pub use scene_material::{
    RockVeins, SceneMaterial, SightFog, additive_glow, model_scene_material, overhang,
    plating_scene_material, rock_scene_material, scene_material,
};
pub use shield_material::{MAX_EDGES, MAX_STRIKES, ShieldMaterial, ShieldParams};
pub(crate) use slice_rows::{GpuInputs, SliceInputs};
pub use star::{ShadowlessLamp, SolidScenery, StarLooks};
pub use warp_material::{WarpMaterial, WarpParams};

/// The render passes that prepare what the media are shaded from, after Bevy's depth prepass
/// and before its SSAO. `crate::gpu_watchdog` orders them, to be a stage of their own.
#[derive(SystemSet, Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct MediaSystems;

/// The colour of ship lights: a cool white, the scale the client's lights are coloured on.
const SHIP_LIGHT_COLOR: LinearRgba = LinearRgba::rgb(1.1, 1.15, 1.25);
/// The colour of the arena's sentries' searchlights: red, so a cone that means a gun is watching reads
/// apart from a rival's headlight, in fog and on the ship it catches. About as bright to the
/// eye as `SHIP_LIGHT_COLOR`, since the sim lights both the same.
pub const SEARCHLIGHT_COLOR: LinearRgba = LinearRgba::rgb(2.6, 0.7, 0.5);
/// The searchlight of a ship's sentry that leaves the players of this client alone: blue, the
/// far end from the arena's, also for the colour-blind.
pub const PEACEFUL_SEARCHLIGHT_COLOR: LinearRgba = LinearRgba::rgb(0.35, 1.2, 2.3);
/// The searchlight of a ship's sentry that is hostile to one of them.
pub const HOSTILE_SEARCHLIGHT_COLOR: LinearRgba = LinearRgba::rgb(2.9, 0.45, 2.6);
/// The colour of a burning flare (`kyper_sim::flare`): a warm white, a little warmer than a
/// ship's light, as bright to the eye.
const FLARE_LIGHT_COLOR: LinearRgba = LinearRgba::rgb(1.35, 1.15, 0.8);
/// The colour of a drilling mining rig's work lights (`kyper_sim::rig`): a sodium amber, so a
/// rig at work reads from afar as an operation, apart from ships and flares.
/// A canister depot's work lights: cold white with a tinge of green, unlike a rig's sodium amber.
pub const DEPOT_LIGHT_COLOR: LinearRgba = LinearRgba::rgb(0.8, 1.3, 1.15);
pub const RIG_LIGHT_COLOR: LinearRgba = LinearRgba::rgb(1.6, 1.05, 0.5);
/// A synthesizer's light while its core works: the pale yellow green of what it makes, like no
/// other light.
pub const SYNTHESIZER_LIGHT_COLOR: LinearRgba = LinearRgba::rgb(1.05, 1.2, 0.65);
/// The star's light: the sun's colour and brightness (`star`), and what the media take where
/// it reaches. (Glow materials pick their own glow per material.)
pub const STAR_COLOR: Vec3 = Vec3::new(1.9, 1.8, 1.65);
/// Light from everywhere: faint starlight scattered back by the dust.
pub const AMBIENT_COLOR: Vec3 = Vec3::new(0.02, 0.022, 0.03);

/// How a surface takes the lamps' and the star's highlights: ships and structures shine
/// where a lamp catches them, rocks stay matte. The CAD models bring a finish per material
/// (`tools/cad/kyper_cad/style.py`), which replaces the one of the material they are drawn with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Finish {
    pub metallic: f32,
    pub perceptual_roughness: f32,
    pub reflectance: f32,
}

impl Finish {
    /// Bare hull plating, for what is no CAD model: the megastructure, glowing parts.
    pub const HULL: Self = Self {
        metallic: 0.35,
        perceptual_roughness: 0.42,
        reflectance: 0.5,
    };
    /// Bare metal (`BARE` in `style.py`).
    pub const STEEL: Self = Self {
        metallic: 0.55,
        perceptual_roughness: 0.42,
        reflectance: 0.5,
    };
    pub const COPPER: Self = Self {
        metallic: 0.6,
        perceptual_roughness: 0.34,
        reflectance: 0.5,
    };
    /// Soot, and holes too dark to see into.
    pub const BURNT: Self = Self {
        metallic: 0.0,
        perceptual_roughness: 0.92,
        reflectance: 0.5,
    };
    /// Glossy paint over the hull: the team livery.
    pub const PAINT: Self = Self {
        metallic: 0.0,
        perceptual_roughness: 0.32,
        reflectance: 0.5,
    };
    /// Rock: rough, with little sheen; worn and broken stone is smoother (`rock_surface.wesl`).
    pub const STONE: Self = Self {
        metallic: 0.0,
        perceptual_roughness: 0.92,
        reflectance: 0.2,
    };

    pub fn apply(self, base: StandardMaterial) -> StandardMaterial {
        StandardMaterial {
            metallic: self.metallic,
            perceptual_roughness: self.perceptual_roughness,
            reflectance: self.reflectance,
            ..base
        }
    }
}

/// The media shading model (`media.wesl`) as text, for the particle shaders, which can't
/// import it.
pub const MEDIA_WGSL: &str = include_str!("media.wesl");

pub fn plugin(app: &mut App) {
    embedded_asset!(app, "media.wesl");
    embedded_asset!(app, "fog_shade.wesl");
    app.init_resource::<SceneBuffers>()
        .init_resource::<RockTextures>()
        .init_resource::<ModelTexture>()
        .add_plugins((
            materials::plugin,
            (
                scene_material::plugin,
                shield_material::plugin,
                warp_material::plugin,
            ),
            preview_material::plugin,
            cutaway::plugin,
            scene_looks::plugin,
            fog_material::plugin,
            fog_sheets::plugin,
            (star::plugin, haze::plugin),
            lamps::plugin,
            slice_rows::plugin,
            media_grid::plugin,
            mote_motion::plugin,
            nebula::plugin,
            occlusion::plugin,
        ));
    if app.get_sub_app(RenderApp).is_some() {
        app.add_plugins(ExtractResourcePlugin::<SceneBuffers>::default());
    }
}

/// The storage buffers every material that draws things in the world binds, and the media
/// grid's pass: at 120, per Bevy light and per view, where its slice row lies
/// (`slice_rows::GpuSliceLamps`); at 121 the rows themselves; at 122 the fog clouds' blobs
/// (`fog_shade.wesl`). Scene materials also bind, at 123, what each view draws in the plane,
/// to cut overhangs away above it (`cutaway`, `plane_depth.wesl`).
#[derive(Resource, Clone, ExtractResource)]
#[extract_app(RenderApp)]
pub struct SceneBuffers {
    pub slice_lamps: Handle<ShaderBuffer>,
    pub slice_rows: Handle<ShaderBuffer>,
    pub fog_clouds: Handle<ShaderBuffer>,
    pub cutaway: Handle<ShaderBuffer>,
}

impl FromWorld for SceneBuffers {
    fn from_world(world: &mut World) -> Self {
        let mut buffers = world.resource_mut::<Assets<ShaderBuffer>>();
        let mut buffer = |size: u64| {
            buffers.add(ShaderBuffer::with_size(
                size,
                RenderAssetUsages::RENDER_WORLD,
            ))
        };
        let rows = slice_rows::ROW_ENTRIES as u64 * std::mem::size_of::<Vec2>() as u64;
        Self {
            slice_lamps: buffer(slice_rows::GpuSliceLamps::min_size().get()),
            slice_rows: buffer(rows),
            fog_clouds: buffer(media_grid::GpuFogClouds::min_size().get()),
            cutaway: buffer(cutaway::GpuCutawayPoints::min_size().get()),
        }
    }
}

/// A pool of coloured light that only the client draws: an explosion's flash, an engine's
/// glow, a projectile's. Lights the scene like a sim `LightSource` pool, but the sim knows
/// nothing of it, so it never reveals anyone; and like everything drawn, it is left out
/// while hidden, and out of the views that don't draw it (a ship's engines cast no light for
/// a player who can't see the ship).
#[derive(Component, Debug, Clone, Copy)]
#[require(Transform, Visibility)]
pub struct LightPool {
    pub radius: f32,
    /// 1 is as bright as a ship light's pool. 0 casts nothing.
    pub brightness: f32,
    /// Its colour, on the scale of `SHIP_LIGHT_COLOR`.
    pub color: LinearRgba,
}

impl LightPool {
    /// The point light it shines as (`kyper_sim::Lamp::pool`).
    pub fn lamp(&self) -> Lamp {
        Lamp::pool(self.radius, self.brightness)
    }
}
