//! How the haze of open space takes the star's light (PLAN §7.4, *Open space*). It is drawn on
//! one sheet (`render::spawn_dust`), but shaded as a slab round the plane: each point of the
//! sheet shows the average of the starlight at the heights its view ray crosses, so a rock's
//! shadow in it thins out towards its tip and its flanks, like a shadow in a volume. The
//! media grid's pass works it out (`haze_starlight` in `media_grid.wesl`).

use bevy::{prelude::*, render::RenderApp, render::extract_resource::ExtractResource};
use bevy_inspector_egui::prelude::*;

pub(super) fn plugin(app: &mut App) {
    app.register_type::<HazeLooks>()
        .init_resource::<HazeLooks>();
}

/// How the star's shadows look in the haze (F2).
#[derive(Resource, Reflect, InspectorOptions, Debug, Clone, Copy, PartialEq, ExtractResource)]
#[extract_app(RenderApp)]
#[reflect(Resource, InspectorOptions)]
pub struct HazeLooks {
    /// How thick the slab is (m), half of it above the plane and half below. At the star's 7°,
    /// 1 m of height shifts a shadow by about 8 m.
    #[inspector(min = 0.0, max = 12.0, speed = 0.05_f32)]
    pub thickness: f32,
    /// How much more the heights near the plane count than those at the slab's faces: 0 counts
    /// all the same, 1 falls off evenly towards the faces, more gathers them at the plane.
    /// Always the same above and below, so a shadow's fade stays centred on the sim's edge.
    #[inspector(min = 0.0, max = 8.0, speed = 0.05_f32)]
    pub focus: f32,
}

impl Default for HazeLooks {
    fn default() -> Self {
        Self {
            thickness: 3.0,
            focus: 2.0,
        }
    }
}
