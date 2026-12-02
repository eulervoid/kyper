//! Render-world side of the lighting pass: compute dispatches that run every frame
//! before the cameras render, once per field.

use bevy::{
    asset::{embedded_asset, load_embedded_asset},
    core_pipeline::schedule::camera_driver,
    prelude::*,
    render::{
        Render, RenderApp, RenderStartup, RenderSystems,
        diagnostic::RecordDiagnostics,
        extract_resource::ExtractResourcePlugin,
        render_asset::RenderAssets,
        render_resource::{
            binding_types::{
                storage_buffer_read_only, texture_2d, texture_storage_2d, uniform_buffer,
            },
            *,
        },
        renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue},
        texture::GpuImage,
    },
};

use super::{FIELD_TEXELS, GpuOccluder, LightFieldFrame, LightFieldTextures, LightFieldUniform};
use crate::camera::MAX_VIEWS;

const WORKGROUP_SIZE: u32 = 8;
/// Jump-flood steps: half the field, then halving down to one texel.
const JUMP_STEPS: u32 = FIELD_TEXELS.ilog2();

pub(super) fn build(app: &mut App) {
    embedded_asset!(app, "light_field.wesl");
    app.add_plugins((
        ExtractResourcePlugin::<LightFieldTextures>::default(),
        ExtractResourcePlugin::<LightFieldFrame>::default(),
    ));
    app.sub_app_mut(RenderApp)
        .add_systems(RenderStartup, init_light_field_pipelines)
        .add_systems(
            Render,
            (
                write_light_field_buffers.in_set(RenderSystems::PrepareResources),
                prepare_light_field_bind_groups.in_set(RenderSystems::PrepareBindGroups),
            ),
        )
        .add_systems(
            RenderGraph,
            trace_light_field
                .in_set(RenderGraphSystems::Render)
                .before(camera_driver),
        );
}

#[derive(Resource)]
struct LightFieldPipelines {
    draw_occluder_map_layout: BindGroupLayoutDescriptor,
    seed_edges_layout: BindGroupLayoutDescriptor,
    jump_flood_layout: BindGroupLayoutDescriptor,
    trace_light_layout: BindGroupLayoutDescriptor,
    draw_occluder_map: CachedComputePipelineId,
    seed_edges: CachedComputePipelineId,
    jump_flood: CachedComputePipelineId,
    trace_light: CachedComputePipelineId,
}

#[derive(Resource)]
struct LightFieldBuffers {
    /// One per field.
    uniforms: Vec<UniformBuffer<LightFieldUniform>>,
    occluders: StorageBuffer<Vec<GpuOccluder>>,
    vertices: StorageBuffer<Vec<Vec2>>,
    fog_blobs: StorageBuffer<Vec<Vec4>>,
    /// One per jump-flood pass, largest step first.
    jump_steps: Vec<UniformBuffer<u32>>,
}

/// The bind groups of each field's passes. The fields take turns with the height and
/// edge-seed textures, so only the passes that read the field's uniform or write its
/// light layer differ.
#[derive(Resource)]
struct LightFieldBindGroups {
    fields: Vec<FieldBindGroups>,
    seed_edges: BindGroup,
    jump_flood: Vec<BindGroup>,
}

struct FieldBindGroups {
    draw_occluder_map: BindGroup,
    trace_light: BindGroup,
}

fn init_light_field_pipelines(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
) {
    // The shader declares every binding once, with distinct indices; each pass's layout
    // uses only the bindings that pass reads or writes.
    let unfilterable = || texture_2d(TextureSampleType::Float { filterable: false });
    let layout = |label: &'static str, entries: &[BindGroupLayoutEntry]| {
        BindGroupLayoutDescriptor::new(label, entries)
    };
    let draw_occluder_map_layout = layout(
        "light_field_draw_occluder_map",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, uniform_buffer::<LightFieldUniform>(false)),
                (1, storage_buffer_read_only::<Vec<GpuOccluder>>(false)),
                (2, storage_buffer_read_only::<Vec<Vec2>>(false)),
                (
                    3,
                    texture_storage_2d(TextureFormat::Rg32Float, StorageTextureAccess::WriteOnly),
                ),
            ),
        ),
    );
    let seed_edges_layout = layout(
        "light_field_seed_edges",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (4, unfilterable()),
                (
                    6,
                    texture_storage_2d(TextureFormat::Rg32Float, StorageTextureAccess::WriteOnly),
                ),
            ),
        ),
    );
    let jump_flood_layout = layout(
        "light_field_jump_flood",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (5, unfilterable()),
                (
                    6,
                    texture_storage_2d(TextureFormat::Rg32Float, StorageTextureAccess::WriteOnly),
                ),
                (7, uniform_buffer::<u32>(false)),
            ),
        ),
    );
    let trace_light_layout = layout(
        "light_field_trace_light",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, uniform_buffer::<LightFieldUniform>(false)),
                (4, unfilterable()),
                (5, unfilterable()),
                (
                    8,
                    texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
                ),
                (
                    9,
                    texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
                ),
                (
                    10,
                    texture_storage_2d(TextureFormat::Rgba8Unorm, StorageTextureAccess::WriteOnly),
                ),
                (11, storage_buffer_read_only::<Vec<Vec4>>(false)),
                (
                    12,
                    texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly),
                ),
            ),
        ),
    );

    let shader = load_embedded_asset!(asset_server.as_ref(), "light_field.wesl");
    let queue = |layout: &BindGroupLayoutDescriptor, entry_point: &'static str| {
        pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
            label: Some(format!("light_field_{entry_point}").into()),
            layout: vec![layout.clone()],
            shader: shader.clone(),
            entry_point: Some(entry_point.into()),
            ..default()
        })
    };
    commands.insert_resource(LightFieldPipelines {
        draw_occluder_map: queue(&draw_occluder_map_layout, "draw_occluder_map"),
        seed_edges: queue(&seed_edges_layout, "seed_edges"),
        jump_flood: queue(&jump_flood_layout, "jump_flood"),
        trace_light: queue(&trace_light_layout, "trace_light"),
        draw_occluder_map_layout,
        seed_edges_layout,
        jump_flood_layout,
        trace_light_layout,
    });

    let jump_steps = (1..=JUMP_STEPS)
        .map(|pass| {
            let mut buffer = UniformBuffer::from(FIELD_TEXELS >> pass);
            buffer.write_buffer(&render_device, &render_queue);
            buffer
        })
        .collect();
    commands.insert_resource(LightFieldBuffers {
        uniforms: (0..MAX_VIEWS).map(|_| default()).collect(),
        occluders: default(),
        vertices: default(),
        fog_blobs: default(),
        jump_steps,
    });
}

fn write_light_field_buffers(
    frame: Res<LightFieldFrame>,
    mut buffers: ResMut<LightFieldBuffers>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
) {
    let frame = frame.into_inner();
    for (uniform, field) in buffers.uniforms.iter_mut().zip(&frame.fields) {
        uniform.set(field.clone());
    }
    // Storage buffers can't be empty; a placeholder occluder with no vertices covers nothing.
    let placeholder = GpuOccluder {
        bounds_min: Vec2::ZERO,
        bounds_max: Vec2::ZERO,
        half_height: 0.0,
        first_vertex: 0,
        vertex_count: 0,
    };
    let mut occluders = frame.occluders.clone();
    let mut vertices = frame.vertices.clone();
    if occluders.is_empty() {
        occluders.push(placeholder);
    }
    if vertices.is_empty() {
        vertices.push(Vec2::ZERO);
    }
    // A blob of radius 0 holds no fog.
    let mut fog_blobs = frame.fog_blobs.clone();
    if fog_blobs.is_empty() {
        fog_blobs.push(Vec4::ZERO);
    }
    buffers.occluders.set(occluders);
    buffers.vertices.set(vertices);
    buffers.fog_blobs.set(fog_blobs);
    let buffers = buffers.into_inner();
    for uniform in buffers.uniforms.iter_mut().take(frame.fields.len()) {
        uniform.write_buffer(&render_device, &render_queue);
    }
    buffers
        .occluders
        .write_buffer(&render_device, &render_queue);
    buffers.vertices.write_buffer(&render_device, &render_queue);
    buffers
        .fog_blobs
        .write_buffer(&render_device, &render_queue);
}

fn prepare_light_field_bind_groups(
    mut commands: Commands,
    frame: Res<LightFieldFrame>,
    pipelines: Res<LightFieldPipelines>,
    buffers: Res<LightFieldBuffers>,
    textures: Res<LightFieldTextures>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
) {
    let (
        Some(occluder_map),
        Some(seeds_a),
        Some(seeds_b),
        Some(star_light),
        Some(source_light),
        Some(sight),
        Some(cloud_shade),
    ) = (
        gpu_images.get(&textures.occluder_map),
        gpu_images.get(&textures.edge_seeds[0]),
        gpu_images.get(&textures.edge_seeds[1]),
        gpu_images.get(&textures.star_light),
        gpu_images.get(&textures.source_light),
        gpu_images.get(&textures.sight),
        gpu_images.get(&textures.cloud_shade),
    )
    else {
        return;
    };
    let (Some(occluders), Some(vertices), Some(fog_blobs)) = (
        buffers.occluders.binding(),
        buffers.vertices.binding(),
        buffers.fog_blobs.binding(),
    ) else {
        return;
    };
    let seeds = [&seeds_a.texture_view, &seeds_b.texture_view];
    let bind_group =
        |label: &'static str, layout: &BindGroupLayoutDescriptor, entries: &[BindGroupEntry]| {
            render_device.create_bind_group(
                label,
                &pipeline_cache.get_bind_group_layout(layout),
                entries,
            )
        };

    // Seeding writes `seeds[0]`; each jump-flood pass reads one and writes the other.
    let seed_edges = bind_group(
        "light_field_seed_edges",
        &pipelines.seed_edges_layout,
        &BindGroupEntries::with_indices(((4, &occluder_map.texture_view), (6, seeds[0]))),
    );
    let jump_flood = buffers
        .jump_steps
        .iter()
        .enumerate()
        .filter_map(|(pass, step)| {
            Some(bind_group(
                "light_field_jump_flood",
                &pipelines.jump_flood_layout,
                &BindGroupEntries::with_indices((
                    (5, seeds[pass % 2]),
                    (6, seeds[(pass + 1) % 2]),
                    (7, step.binding()?),
                )),
            ))
        })
        .collect();
    let final_seeds = seeds[JUMP_STEPS as usize % 2];
    let fields = buffers
        .uniforms
        .iter()
        .take(frame.fields.len())
        .enumerate()
        .filter_map(|(layer, uniform)| {
            let uniform = uniform.binding()?;
            // Each field traces into its own layer of the light textures.
            let layer_of = |image: &GpuImage| {
                image.texture.create_view(&TextureViewDescriptor {
                    label: Some("light_field_layer"),
                    dimension: Some(TextureViewDimension::D2),
                    base_array_layer: layer as u32,
                    array_layer_count: Some(1),
                    ..default()
                })
            };
            let (star_light_layer, source_light_layer, sight_layer, cloud_shade_layer) = (
                layer_of(star_light),
                layer_of(source_light),
                layer_of(sight),
                layer_of(cloud_shade),
            );
            let draw_occluder_map = bind_group(
                "light_field_draw_occluder_map",
                &pipelines.draw_occluder_map_layout,
                &BindGroupEntries::with_indices((
                    (0, uniform.clone()),
                    (1, occluders.clone()),
                    (2, vertices.clone()),
                    (3, &occluder_map.texture_view),
                )),
            );
            let trace_light = bind_group(
                "light_field_trace_light",
                &pipelines.trace_light_layout,
                &BindGroupEntries::with_indices((
                    (0, uniform),
                    (4, &occluder_map.texture_view),
                    (5, final_seeds),
                    (8, &star_light_layer),
                    (9, &source_light_layer),
                    (10, &sight_layer),
                    (11, fog_blobs.clone()),
                    (12, &cloud_shade_layer),
                )),
            );
            Some(FieldBindGroups {
                draw_occluder_map,
                trace_light,
            })
        })
        .collect();
    commands.insert_resource(LightFieldBindGroups {
        fields,
        seed_edges,
        jump_flood,
    });
}

fn trace_light_field(
    mut render_context: RenderContext,
    pipelines: Res<LightFieldPipelines>,
    bind_groups: Option<Res<LightFieldBindGroups>>,
    pipeline_cache: Res<PipelineCache>,
) {
    let Some(bind_groups) = bind_groups else {
        return;
    };
    let (Some(draw_occluder_map), Some(seed_edges), Some(jump_flood), Some(trace_light)) = (
        pipeline_cache.get_compute_pipeline(pipelines.draw_occluder_map),
        pipeline_cache.get_compute_pipeline(pipelines.seed_edges),
        pipeline_cache.get_compute_pipeline(pipelines.jump_flood),
        pipeline_cache.get_compute_pipeline(pipelines.trace_light),
    ) else {
        return;
    };

    let diagnostics = render_context.diagnostic_recorder();
    let diagnostics = diagnostics.as_deref();
    let time_span = diagnostics.time_span(render_context.command_encoder(), "light_field");
    {
        let mut pass =
            render_context
                .command_encoder()
                .begin_compute_pass(&ComputePassDescriptor {
                    label: Some("light_field"),
                    timestamp_writes: None,
                });
        let workgroups = FIELD_TEXELS / WORKGROUP_SIZE;
        let mut dispatch = |pipeline: &ComputePipeline, bind_group: &BindGroup| {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, bind_group, &[]);
            pass.dispatch_workgroups(workgroups, workgroups, 1);
        };
        for field in &bind_groups.fields {
            dispatch(draw_occluder_map, &field.draw_occluder_map);
            dispatch(seed_edges, &bind_groups.seed_edges);
            for bind_group in &bind_groups.jump_flood {
                dispatch(jump_flood, bind_group);
            }
            dispatch(trace_light, &field.trace_light);
        }
    }
    time_span.end(render_context.command_encoder());
}
