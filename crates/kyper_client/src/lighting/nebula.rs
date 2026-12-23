//! The nebula's material: the backdrop of open space, whose motion TAA takes for all that is
//! drawn over it without a depth of its own (the dust sheet, the fog clouds). The dust motes have
//! their own (`mote_motion.rs`).

use bevy::{
    asset::{embedded_asset, embedded_path},
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::AsBindGroup,
    shader::ShaderRef,
};

use super::materials::shader;

/// Bevy's `StandardMaterial`, moving with the plane for TAA (`nebula_prepass.wesl`).
pub type NebulaMaterial = ExtendedMaterial<StandardMaterial, PlaneMotion>;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "nebula_prepass.wesl");
    app.add_plugins(MaterialPlugin::<NebulaMaterial>::default());
}

/// Motion vectors as if what is drawn lay in the plane. With the nebula's own, almost still
/// ones, TAA would look for the last frame of what is drawn near the plane where it had not
/// been, and blur or drop its fine detail in flight. The nebula itself is too smooth to show it.
#[derive(Asset, TypePath, AsBindGroup, Clone, Default)]
pub struct PlaneMotion {}

impl MaterialExtension for PlaneMotion {
    fn prepass_fragment_shader() -> ShaderRef {
        shader(embedded_path!("nebula_prepass.wesl"))
    }
}
