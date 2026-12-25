//! Graphics modes (PLAN §7.4): `Full` draws everything; `Eco`, for weaker devices, leaves out
//! or coarsens what costs the GPU most. Only how things look changes: what is lit, shadowed,
//! seen or hidden is the sim's, and the slice rows that cut light and sight at the plane stay.
//!
//! Eco:
//! - no SSAO, and FXAA instead of TAA (so no normal or motion vector prepass), with hard
//!   hardware-filtered shadows instead of temporal soft ones;
//! - the star without PCSS (its 4096² shadow map stays: smaller ones stair-step the low star's
//!   long shadow edges, and on an M3 Max the size costs nothing measurable);
//! - no shadow maps for the sim's spotlights;
//! - the media grid lit per 2 × 2 texels (0.5 m) instead of per texel, a quarter of the work;
//! - the fog clouds marched in 14 steps instead of 8, the one thing it does more of: without
//!   TAA, fewer show as grain (`STEPS` in `lighting/fog_material.wesl`).
//!
//! Set it at the base station or in the in-match menu (GRAPHICS), which `preferences` keeps between
//! runs, or for one run in F2 or with `KYPER_GRAPHICS=eco`.
//!
//! Beside the mode, [`RenderScale`] sets how many pixels the views are drawn with. The two are
//! apart, as they suit different machines: a strong one with a dense display may want
//! everything drawn, only with fewer pixels.

use bevy::{
    anti_alias::{fxaa::Fxaa, taa::TemporalAntiAliasing},
    core_pipeline::prepass::{MotionVectorPrepass, NormalPrepass},
    light::ShadowFilteringMethod,
    pbr::{ScreenSpaceAmbientOcclusion, ScreenSpaceAmbientOcclusionQualityLevel},
    prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::camera::FollowCamera;

#[derive(Resource, Reflect, Serialize, Deserialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[reflect(Resource)]
pub enum GraphicsMode {
    #[default]
    Full,
    Eco,
}

impl GraphicsMode {
    /// `KYPER_GRAPHICS=full|eco`.
    pub fn from_env() -> Option<Self> {
        match std::env::var("KYPER_GRAPHICS").ok()?.as_str() {
            "full" => Some(Self::Full),
            "eco" => Some(Self::Eco),
            other => {
                warn!("KYPER_GRAPHICS={other}: expected full or eco");
                None
            }
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "FULL",
            Self::Eco => "ECO",
        }
    }

    pub fn toggled(self) -> Self {
        match self {
            Self::Full => Self::Eco,
            Self::Eco => Self::Full,
        }
    }

    /// The side (texels) of the media grid's blocks lit as one (`lighting::media_grid`).
    pub fn media_block(self) -> u32 {
        match self {
            Self::Full => 1,
            Self::Eco => 2,
        }
    }

    /// Whether the star's shadows soften with distance (PCSS).
    pub fn soft_shadows(self) -> bool {
        match self {
            Self::Full => true,
            Self::Eco => false,
        }
    }

    /// How many of the sim's spotlights may have a shadow map, at most.
    pub fn shadowed_spotlights(self, wanted: usize) -> usize {
        match self {
            Self::Full => wanted,
            Self::Eco => 0,
        }
    }
}

/// How many pixels the views of the world are drawn with, per side, as a share of those they
/// cover on screen (`camera::lay_out_views`). The HUD and the menus always get all of them.
///
/// Set it at the base station or in the in-match menu (RENDER SCALE), which `preferences` keeps
/// between runs, or for one run in F2 or with `KYPER_RENDER_SCALE=100|75|50`.
#[derive(Resource, Reflect, Serialize, Deserialize, Debug, Default, Clone, Copy, PartialEq, Eq)]
#[reflect(Resource)]
pub enum RenderScale {
    #[default]
    Full,
    ThreeQuarters,
    Half,
}

impl RenderScale {
    const ALL: [Self; 3] = [Self::Half, Self::ThreeQuarters, Self::Full];

    /// `KYPER_RENDER_SCALE=100|75|50`.
    pub fn from_env() -> Option<Self> {
        match std::env::var("KYPER_RENDER_SCALE").ok()?.as_str() {
            "100" => Some(Self::Full),
            "75" => Some(Self::ThreeQuarters),
            "50" => Some(Self::Half),
            other => {
                warn!("KYPER_RENDER_SCALE={other}: expected 100, 75 or 50");
                None
            }
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Full => "100 %",
            Self::ThreeQuarters => "75 %",
            Self::Half => "50 %",
        }
    }

    /// The share of the screen's pixels per side.
    pub fn share(self) -> f32 {
        match self {
            Self::Full => 1.0,
            Self::ThreeQuarters => 0.75,
            Self::Half => 0.5,
        }
    }

    /// The step `by` further up (or down, if negative), around the end.
    pub fn stepped(self, by: i32) -> Self {
        let index = Self::ALL.iter().position(|scale| *scale == self);
        let next = index.unwrap_or(0) as i32 + by;
        Self::ALL[next.rem_euclid(Self::ALL.len() as i32) as usize]
    }
}

pub fn plugin(app: &mut App) {
    app.register_type::<GraphicsMode>()
        .init_resource::<GraphicsMode>()
        .register_type::<RenderScale>()
        .init_resource::<RenderScale>()
        .add_systems(PostUpdate, apply_graphics_mode);
}

/// Puts the mode's effects on the view cameras, new ones too.
fn apply_graphics_mode(
    mut commands: Commands,
    mode: Res<GraphicsMode>,
    cameras: Query<Entity, With<FollowCamera>>,
    added: Query<Entity, Added<FollowCamera>>,
) {
    let changed: Vec<Entity> = if mode.is_changed() {
        cameras.iter().collect()
    } else {
        added.iter().collect()
    };
    for camera in changed {
        let mut camera = commands.entity(camera);
        match *mode {
            GraphicsMode::Full => {
                camera.remove::<Fxaa>().insert((
                    TemporalAntiAliasing::default(),
                    ShadowFilteringMethod::Temporal,
                    ScreenSpaceAmbientOcclusion {
                        // `High`, Bevy's default, takes twice as long and looks the same.
                        quality_level: ScreenSpaceAmbientOcclusionQualityLevel::Medium,
                        ..default()
                    },
                ));
            }
            GraphicsMode::Eco => {
                camera
                    .remove::<(
                        TemporalAntiAliasing,
                        ScreenSpaceAmbientOcclusion,
                        MotionVectorPrepass,
                        NormalPrepass,
                    )>()
                    .insert((Fxaa::default(), ShadowFilteringMethod::Hardware2x2));
            }
        }
    }
}
