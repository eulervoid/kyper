//! The dust motes' motion for TAA. They float well above and below the plane, so in flight
//! they move across the screen faster or slower than it does. Glow materials add up without
//! a depth or motion of their own, so TAA took the plane's motion for them
//! (`NebulaMaterial`), looked for a mote's last frame beside where the mote had been, and
//! turned it into a dark speck.

use bevy::{
    asset::{embedded_asset, embedded_path},
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::{
        render_resource::{
            AsBindGroup, ColorWrites, RenderPipelineDescriptor, SpecializedMeshPipelineError,
        },
        storage::ShaderBuffer,
    },
    shader::ShaderRef,
};

use super::{MediaGrid, SceneBuffers, materials::shader};

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "mote_motion.wesl");
    embedded_asset!(app, "mote_motion_prepass.wesl");
    app.add_plugins(MaterialPlugin::<MoteMotionMaterial>::default());
}

/// Draws nothing but the motion vectors of the motes' mesh (`GlowMaterial::into_specks`),
/// in the prepass: over open space, where a lamp or the star lights them.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct MoteMotionMaterial {
    /// What the motes add where the star reaches, as in their `GlowMaterial`.
    #[uniform(0)]
    star_color: LinearRgba,
    /// `SceneBuffers`: which view draws it.
    #[storage(120, read_only)]
    slice_lamps: Handle<ShaderBuffer>,
    /// `MediaGrid`.
    #[texture(123, dimension = "2d_array")]
    #[sampler(124)]
    media_grid: Handle<Image>,
}

impl MoteMotionMaterial {
    pub fn new(grid: &MediaGrid, scene_buffers: &SceneBuffers, star_color: LinearRgba) -> Self {
        Self {
            star_color,
            slice_lamps: scene_buffers.slice_lamps.clone(),
            media_grid: grid.light.clone(),
        }
    }

    pub fn set_star_color(&mut self, color: LinearRgba) {
        self.star_color = color;
    }
}

impl Material for MoteMotionMaterial {
    fn fragment_shader() -> ShaderRef {
        shader(embedded_path!("mote_motion.wesl"))
    }

    fn prepass_vertex_shader() -> ShaderRef {
        shader(embedded_path!("mote_motion_prepass.wesl"))
    }

    fn prepass_fragment_shader() -> ShaderRef {
        shader(embedded_path!("mote_motion_prepass.wesl"))
    }

    /// Masked meshes come after the opaque ones in the prepass, so the nebula's motion
    /// doesn't replace the motes'.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Mask(0.5)
    }

    fn specialize(
        _pipeline: &MaterialPipeline,
        descriptor: &mut RenderPipelineDescriptor,
        _layout: &MeshVertexBufferLayoutRef,
        _key: MaterialPipelineKey<Self>,
    ) -> Result<(), SpecializedMeshPipelineError> {
        if let Some(depth_stencil) = &mut descriptor.depth_stencil {
            depth_stencil.depth_write_enabled = Some(false);
        }
        // The prepass's first target holds the normals: leave them to what lies behind.
        if let Some(fragment) = &mut descriptor.fragment
            && let Some(Some(normals)) = fragment.targets.first_mut()
        {
            normals.write_mask = ColorWrites::empty();
        }
        Ok(())
    }
}
