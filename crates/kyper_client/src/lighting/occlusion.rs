//! How space out of the view's sight looks (F2, PLAN §7.4): the fog of war. A star shadow
//! is darkness (you can hide there); being out of sight is not knowing what is there, so it
//! shouldn't read as darkness. Several styles to compare; every material reads the looks
//! from the slice lamps buffer (`slice_visibility.wesl`), so a change reaches all of them.
//! `KYPER_OCCLUSION=hatching|dots|veil|edge|veil_edge` picks the style at startup.

use bevy::{
    prelude::*,
    render::{RenderApp, extract_resource::ExtractResource},
};

use super::slice_rows::GpuOcclusionLooks;

pub(super) fn plugin(app: &mut App) {
    app.register_type::<OcclusionLooks>()
        .insert_resource(OcclusionLooks::from_env());
}

/// What marks the ground (the dust sheet) out of sight.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum OcclusionStyle {
    /// Thin diagonal lines (the old look).
    Hatching,
    /// A sparse grid of dots, anchored to the plane.
    Dots,
    /// A faint, cold haze, lighter than open space, so it never reads as a shadow.
    Veil,
    /// A line along the edge of what the ship sees.
    Edge,
    /// The veil and the edge.
    VeilAndEdge,
}

impl OcclusionStyle {
    /// Must match the `STYLE_` constants in `glow_material.wesl`.
    fn index(self) -> u32 {
        match self {
            OcclusionStyle::Hatching => 0,
            OcclusionStyle::Dots => 1,
            OcclusionStyle::Veil => 2,
            OcclusionStyle::Edge => 3,
            OcclusionStyle::VeilAndEdge => 4,
        }
    }
}

/// How space and things out of the view's sight look (F2).
#[derive(Resource, Reflect, Debug, Clone, PartialEq, ExtractResource)]
#[extract_app(RenderApp)]
#[reflect(Resource)]
pub struct OcclusionLooks {
    pub style: OcclusionStyle,
    /// The veil's colour, added over the ground out of sight (`Veil`, `VeilAndEdge`).
    pub veil_color: Color,
    /// How much of what lies behind the ground (the stars) it hides out of sight (0..1).
    pub cover: f32,
    /// The edge line's colour and width (px) (`Edge`, `VeilAndEdge`).
    pub edge_color: Color,
    pub edge_width: f32,
    /// The hatching's and the dots' colour and spacing (m); the dots' radius (px).
    pub pattern_color: Color,
    pub pattern_spacing: f32,
    pub dot_radius: f32,
    /// Things out of sight (ships' flames, pickups, fog clouds; solid bodies never): how
    /// much of their colour's saturation is left (0 grey, 1 full), how bright they are,
    /// and a tint they take on.
    pub saturation: f32,
    pub brightness: f32,
    pub tint: Color,
    /// How bright the dust sheet is in the star's light, in multiples of `DUST_STARLIT`:
    /// what makes starlit space read apart from star shadow.
    pub starlit_dust: f32,
}

impl Default for OcclusionLooks {
    fn default() -> Self {
        Self {
            style: OcclusionStyle::VeilAndEdge,
            veil_color: Color::srgb(0.07, 0.085, 0.115),
            cover: 0.6,
            edge_color: Color::srgb(0.28, 0.34, 0.44),
            edge_width: 1.5,
            pattern_color: Color::srgb(0.07, 0.08, 0.1),
            pattern_spacing: 1.2,
            dot_radius: 1.2,
            saturation: 0.2,
            brightness: 0.35,
            tint: Color::WHITE,
            starlit_dust: 1.6,
        }
    }
}

impl OcclusionLooks {
    fn from_env() -> Self {
        let style = match std::env::var("KYPER_OCCLUSION").ok().as_deref() {
            Some("hatching") => OcclusionStyle::Hatching,
            Some("dots") => OcclusionStyle::Dots,
            Some("veil") => OcclusionStyle::Veil,
            Some("edge") => OcclusionStyle::Edge,
            Some("veil_edge") | None => OcclusionStyle::VeilAndEdge,
            Some(other) => {
                warn!("KYPER_OCCLUSION={other}: expected hatching, dots, veil, edge or veil_edge");
                OcclusionStyle::VeilAndEdge
            }
        };
        let defaults = Self::default();
        match style {
            // The old look, as it was.
            OcclusionStyle::Hatching => Self {
                style,
                cover: 0.5,
                pattern_color: Color::srgb(0.02, 0.022, 0.026),
                pattern_spacing: 0.8,
                starlit_dust: 1.0,
                ..defaults
            },
            OcclusionStyle::Dots
            | OcclusionStyle::Veil
            | OcclusionStyle::Edge
            | OcclusionStyle::VeilAndEdge => Self { style, ..defaults },
        }
    }

    pub(super) fn gpu(&self) -> GpuOcclusionLooks {
        GpuOcclusionLooks {
            veil: self.veil_color.to_linear().with_alpha(self.cover),
            edge: self.edge_color.to_linear().with_alpha(self.edge_width),
            pattern: self
                .pattern_color
                .to_linear()
                .with_alpha(self.pattern_spacing),
            tint: self.tint.to_linear().with_alpha(self.dot_radius),
            style: self.style.index(),
            saturation: self.saturation,
            brightness: self.brightness,
        }
    }
}
