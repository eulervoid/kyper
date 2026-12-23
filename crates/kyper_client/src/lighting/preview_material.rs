//! The material of the base station's ship preview: lit by Bevy's lights instead of the
//! match's lighting, with the same finishes and detail on the models as in a match.

use bevy::{
    asset::{embedded_asset, embedded_path},
    pbr::{ExtendedMaterial, MaterialExtension},
    prelude::*,
    render::render_resource::AsBindGroup,
    shader::ShaderRef,
};

use super::{ModelTexture, materials::shader};

pub type PreviewMaterial = ExtendedMaterial<StandardMaterial, PreviewExtension>;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "preview_material.wesl");
    app.add_plugins(MaterialPlugin::<PreviewMaterial>::default());
}

/// `base` with a CAD model's surface, whose vertices bring their own finish.
pub fn preview_material(base: StandardMaterial, model_texture: &ModelTexture) -> PreviewMaterial {
    ExtendedMaterial {
        base,
        extension: PreviewExtension {
            model_texture: model_texture.0.clone(),
        },
    }
}

#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct PreviewExtension {
    /// `ModelTexture`.
    #[texture(100, dimension = "3d")]
    #[sampler(101)]
    model_texture: Handle<Image>,
}

impl MaterialExtension for PreviewExtension {
    fn fragment_shader() -> ShaderRef {
        shader(embedded_path!("preview_material.wesl"))
    }
}
