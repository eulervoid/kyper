//! The shield bubble's material (`crate::shield`): a glossy, see-through film over the hull,
//! whose shape and light the shader works out from the shield's outline and what happens to it.

use bevy::{
    asset::{embedded_asset, embedded_path},
    mesh::MeshVertexBufferLayoutRef,
    pbr::{MaterialPipeline, MaterialPipelineKey},
    prelude::*,
    render::{
        render_resource::{
            AsBindGroup, CompareFunction, RenderPipelineDescriptor, ShaderType,
            SpecializedMeshPipelineError,
        },
        storage::ShaderBuffer,
    },
    shader::ShaderRef,
};

use super::SceneBuffers;
use super::materials::shader;
use crate::glimpse::GlimpseLooks;

/// Most edges of an outline and most strikes shown at once. Must match
/// `shield_material.wesl`.
pub const MAX_EDGES: usize = 16;
pub const MAX_STRIKES: usize = 8;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "shield_material.wesl");
    app.add_plugins(MaterialPlugin::<ShieldMaterial>::default())
        .add_systems(PostUpdate, update_shield_materials);
}

/// One per shield. Drawn on a panel whose UVs are metres in the shielded body's own frame.
#[derive(Asset, TypePath, AsBindGroup, Clone)]
pub struct ShieldMaterial {
    #[uniform(0)]
    pub params: ShieldParams,
    /// `SceneBuffers`: which view draws it and what its ship sees.
    #[storage(120, read_only)]
    slice_lamps: Handle<ShaderBuffer>,
    #[storage(121, read_only)]
    slice_rows: Handle<ShaderBuffer>,
}

/// Must match `ShieldParams` in `shield_material.wesl`.
#[derive(ShaderType, Clone, Default)]
pub struct ShieldParams {
    /// The hull's edges: xy = outward normal, z = distance (m) from the origin.
    pub edges: [Vec4; MAX_EDGES],
    /// xy = where, z = brightness, w = how far (m) it lights the film.
    pub strikes: [Vec4; MAX_STRIKES],
    /// `GlimpseLooks::shader_params`: how faintly glimpsed things are drawn.
    pub glimpse: Vec4,
    pub edge_count: u32,
    pub strike_count: u32,
    /// See `crate::shield::ShieldOutline`.
    pub margin: f32,
    pub smoothing: f32,
    /// How far (m) the middle lies in from the rim.
    pub depth: f32,
    /// Brightness of the whole film.
    pub film: f32,
    /// How patchy the film is: 0 for a full shield, 1 for an empty one.
    pub weakness: f32,
    /// How far (m) a breaking shield has flown out, and how much of it is left (0: it isn't
    /// breaking).
    pub burst_growth: f32,
    pub burst: f32,
    /// Brightness of the recharge, and how far along the body (y, m) it has filled the film.
    pub recharge: f32,
    pub recharge_front: f32,
    /// A running clock for what moves in the film.
    pub seconds: f32,
}

impl ShieldMaterial {
    pub fn new(scene_buffers: &SceneBuffers) -> Self {
        Self {
            params: ShieldParams {
                glimpse: GlimpseLooks::default().shader_params(),
                ..default()
            },
            slice_lamps: scene_buffers.slice_lamps.clone(),
            slice_rows: scene_buffers.slice_rows.clone(),
        }
    }
}

impl Material for ShieldMaterial {
    fn fragment_shader() -> ShaderRef {
        shader(embedded_path!("shield_material.wesl"))
    }

    /// Premultiplied with alpha 0: it only adds light.
    fn alpha_mode(&self) -> AlphaMode {
        AlphaMode::Premultiplied
    }

    /// Over the body, whatever of it stands higher than the panel: raised above it all, the
    /// panel would slide off a big body away from the middle of the view.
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

/// Keep the materials on the glimpse looks (F2).
fn update_shield_materials(
    looks: Res<GlimpseLooks>,
    mut materials: ResMut<Assets<ShieldMaterial>>,
) {
    if looks.is_changed() {
        for (_, material) in materials.iter_mut() {
            material.params.glimpse = looks.shader_params();
        }
    }
}
