//! The nebula's material: the backdrop of open space, whose motion TAA takes for all that is
//! drawn over it without a depth of its own (the dust motes and sheet, the fog clouds).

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
/// ones, TAA looked for a mote's last frame where the mote had not been, so in flight the
/// motes all but vanished and left dark rings. The nebula itself is too smooth to show it.
#[derive(Asset, TypePath, AsBindGroup, Clone, Default)]
pub struct PlaneMotion {}

impl MaterialExtension for PlaneMotion {
    fn prepass_fragment_shader() -> ShaderRef {
        shader(embedded_path!("nebula_prepass.wesl"))
    }
}
