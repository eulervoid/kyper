//! How the whole scene is lit and developed (F2): the ambient light, and each view's
//! exposure and bloom. The exposure is fixed for the game: nothing adapts it to how bright
//! the view is, so a dark place stays dark (PLAN §7.4).

use bevy::{camera::Exposure, post_process::bloom::Bloom, prelude::*};

use super::AMBIENT_COLOR;
use crate::camera::FollowCamera;

pub(super) fn plugin(app: &mut App) {
    app.register_type::<SceneLooks>()
        .init_resource::<SceneLooks>()
        .init_resource::<GlobalAmbientLight>()
        .add_systems(PostUpdate, (apply_ambient, apply_to_views));
}

/// How the scene looks as a whole (F2).
#[derive(Resource, Reflect, Debug, Clone, PartialEq)]
#[reflect(Resource)]
pub struct SceneLooks {
    /// The ambient light on surfaces, in multiples of `AMBIENT_COLOR`. (The media take
    /// theirs at a fixed gain, `media.wesl`.)
    pub ambient: f32,
    /// Stops above exposure 1, at which light reaches the tone curve as bright as the
    /// materials' and lights' values say.
    pub exposure_stops: f32,
    /// Bloom's strength (`Bloom::intensity`).
    pub bloom: f32,
    /// How much wider the glow around the brightest things is than around dimmer ones
    /// (`Bloom::low_frequency_boost`).
    pub bloom_spread: f32,
}

impl Default for SceneLooks {
    fn default() -> Self {
        Self {
            ambient: 1.0,
            exposure_stops: 0.0,
            bloom: Bloom::NATURAL.intensity,
            bloom_spread: Bloom::NATURAL.low_frequency_boost,
        }
    }
}

impl SceneLooks {
    /// The views' exposure.
    pub fn exposure(&self) -> Exposure {
        // `Exposure::exposure` is 1 / (1.2 · 2^ev100).
        Exposure {
            ev100: -(1.2f32).log2() - self.exposure_stops,
        }
    }

    pub fn bloom(&self) -> Bloom {
        Bloom {
            intensity: self.bloom,
            low_frequency_boost: self.bloom_spread,
            ..Bloom::NATURAL
        }
    }
}

fn apply_ambient(looks: Res<SceneLooks>, mut ambient: ResMut<GlobalAmbientLight>) {
    if !looks.is_changed() {
        return;
    }
    let color = AMBIENT_COLOR * looks.ambient;
    let brightness = color.max_element();
    ambient.color = Color::LinearRgba(LinearRgba::from_vec3(color / brightness.max(1e-6)));
    ambient.brightness = brightness;
}

fn apply_to_views(
    looks: Res<SceneLooks>,
    new_views: Query<(), Added<FollowCamera>>,
    mut views: Query<(&mut Exposure, &mut Bloom), With<FollowCamera>>,
) {
    if !looks.is_changed() && new_views.is_empty() {
        return;
    }
    for (mut exposure, mut bloom) in &mut views {
        *exposure = looks.exposure();
        *bloom = looks.bloom();
    }
}
