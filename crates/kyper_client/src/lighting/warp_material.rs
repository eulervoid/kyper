//! The warp's material (`crate::warp`): a ragged rift that bends space, which the shader
//! works out from how far the warp has come. It bends what is drawn behind it, so it is drawn
//! in Bevy's transmission pass, after everything solid and from a copy of the picture so far.

use bevy::{
    asset::{embedded_asset, embedded_path},
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::render_resource::{
        AsBindGroup, CompareFunction, RenderPipelineDescriptor, ShaderType,
        SpecializedMeshPipelineError,
    },
    shader::ShaderRef,
};

use super::materials::shader;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "warp_material.wesl");
    app.add_plugins(MaterialPlugin::<WarpMaterial>::default());
}

/// One per warp. Drawn on a panel whose UVs are metres in the warp's own frame: the hull at
/// the origin, +y the way it flies. Everyone sees a warp, so it takes no heed of sight.
#[derive(Asset, TypePath, AsBindGroup, Clone, Default)]
pub struct WarpMaterial {
    #[uniform(0)]
    pub params: WarpParams,
}

/// Must match `WarpParams` in `warp_material.wesl`.
#[derive(ShaderType, Clone, Default)]
pub struct WarpParams {
    /// The light of the rift's rim.
    pub light: Vec3,
    /// Since the hull went through (s); negative while the rift opens.
    pub age: f32,
    /// About half the rift's size (m) when it is wide open; its rim is ragged.
    pub rift: Vec2,
    /// Where its middle is (y, m).
    pub rift_at: f32,
    /// Where the hull's wake starts (y, m), which runs to the rift; `rift_at` without one.
    pub wake_from: f32,
    /// How far (m) from its middle the rift bends space.
    pub reach: f32,
    /// How long (s) before the hull it starts to open.
    pub opening_secs: f32,
    /// How long (s) after the hull it still shows another place.
    pub hole_secs: f32,
    /// A running clock for what moves in it.
    pub seconds: f32,
    /// Makes every rift ragged in its own way.
    pub seed: f32,
}

impl Material for WarpMaterial {
    fn fragment_shader() -> ShaderRef {
        shader(embedded_path!("warp_material.wesl"))
    }

    fn reads_view_transmission_texture(&self) -> bool {
        true
    }

    /// Blended where they overlap: warps next to each other all bend the same copy of the picture, so
    /// each must leave the others' light standing.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }

    /// Over the hull, like the shield (`ShieldMaterial`).
    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(depth_stencil) = &mut descriptor.depth_stencil {
            depth_stencil.depth_compare = Some(CompareFunction::Always);
        }
        Ok(())
    }
}
