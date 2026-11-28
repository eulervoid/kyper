//! Render-world side of the lighting pass: compute dispatches that run every frame
//! before the cameras render.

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
            binding_types::{storage_buffer_read_only, texture_2d, texture_storage_2d, uniform_buffer},
            *,
        },
        renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue},
        texture::GpuImage,
    },
};

use super::{FIELD_TEXELS, GpuOccluder, LightFieldFrame, LightFieldTextures, LightFieldUniform};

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
    draw_heights_layout: BindGroupLayoutDescriptor,
    seed_edges_layout: BindGroupLayoutDescriptor,
    jump_flood_layout: BindGroupLayoutDescriptor,
    trace_light_layout: BindGroupLayoutDescriptor,
    draw_heights: CachedComputePipelineId,
    seed_edges: CachedComputePipelineId,
    jump_flood: CachedComputePipelineId,
    trace_light: CachedComputePipelineId,
}

#[derive(Resource)]
struct LightFieldBuffers {
    uniform: UniformBuffer<LightFieldUniform>,
    occluders: StorageBuffer<Vec<GpuOccluder>>,
    vertices: StorageBuffer<Vec<Vec2>>,
    /// One per jump-flood pass, largest step first.
    jump_steps: Vec<UniformBuffer<u32>>,
}

#[derive(Resource)]
struct LightFieldBindGroups {
    draw_heights: BindGroup,
    seed_edges: BindGroup,
    jump_flood: Vec<BindGroup>,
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
    let draw_heights_layout = layout(
        "light_field_draw_heights",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (0, uniform_buffer::<LightFieldUniform>(false)),
                (1, storage_buffer_read_only::<Vec<GpuOccluder>>(false)),
                (2, storage_buffer_read_only::<Vec<Vec2>>(false)),
                (3, texture_storage_2d(TextureFormat::R32Float, StorageTextureAccess::WriteOnly)),
            ),
        ),
    );
    let seed_edges_layout = layout(
        "light_field_seed_edges",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (4, unfilterable()),
                (6, texture_storage_2d(TextureFormat::Rg32Float, StorageTextureAccess::WriteOnly)),
            ),
        ),
    );
    let jump_flood_layout = layout(
        "light_field_jump_flood",
        &BindGroupLayoutEntries::with_indices(
            ShaderStages::COMPUTE,
            (
                (5, unfilterable()),
                (6, texture_storage_2d(TextureFormat::Rg32Float, StorageTextureAccess::WriteOnly)),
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
                (8, texture_storage_2d(TextureFormat::Rgba16Float, StorageTextureAccess::WriteOnly)),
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
        draw_heights: queue(&draw_heights_layout, "draw_heights"),
        seed_edges: queue(&seed_edges_layout, "seed_edges"),
        jump_flood: queue(&jump_flood_layout, "jump_flood"),
        trace_light: queue(&trace_light_layout, "trace_light"),
        draw_heights_layout,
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
        uniform: default(),
        occluders: default(),
        vertices: default(),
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
    buffers.uniform.set(frame.uniform.clone());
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
    buffers.occluders.set(occluders);
    buffers.vertices.set(vertices);
    let buffers = buffers.into_inner();
    buffers.uniform.write_buffer(&render_device, &render_queue);
    buffers.occluders.write_buffer(&render_device, &render_queue);
    buffers.vertices.write_buffer(&render_device, &render_queue);
}

fn prepare_light_field_bind_groups(
    mut commands: Commands,
    pipelines: Res<LightFieldPipelines>,
    buffers: Res<LightFieldBuffers>,
    textures: Res<LightFieldTextures>,
    gpu_images: Res<RenderAssets<GpuImage>>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
) {
    let (Some(heights), Some(seeds_a), Some(seeds_b), Some(light)) = (
        gpu_images.get(&textures.heights),
        gpu_images.get(&textures.edge_seeds[0]),
        gpu_images.get(&textures.edge_seeds[1]),
        gpu_images.get(&textures.light),
    ) else {
        return;
    };
    let (Some(uniform), Some(occluders), Some(vertices)) = (
        buffers.uniform.binding(),
        buffers.occluders.binding(),
        buffers.vertices.binding(),
    ) else {
        return;
    };
    let seeds = [&seeds_a.texture_view, &seeds_b.texture_view];
    let bind_group = |label: &'static str, layout: &BindGroupLayoutDescriptor, entries: &[BindGroupEntry]| {
        render_device.create_bind_group(label, &pipeline_cache.get_bind_group_layout(layout), entries)
    };

    let draw_heights = bind_group(
        "light_field_draw_heights",
        &pipelines.draw_heights_layout,
        &BindGroupEntries::with_indices((
            (0, uniform.clone()),
            (1, occluders),
            (2, vertices),
            (3, &heights.texture_view),
        )),
    );
    // Seeding writes `seeds[0]`; each jump-flood pass reads one and writes the other.
    let seed_edges = bind_group(
        "light_field_seed_edges",
        &pipelines.seed_edges_layout,
        &BindGroupEntries::with_indices(((4, &heights.texture_view), (6, seeds[0]))),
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
    let trace_light = bind_group(
        "light_field_trace_light",
        &pipelines.trace_light_layout,
        &BindGroupEntries::with_indices((
            (0, uniform),
            (4, &heights.texture_view),
            (5, seeds[JUMP_STEPS as usize % 2]),
            (8, &light.texture_view),
        )),
    );
    commands.insert_resource(LightFieldBindGroups {
        draw_heights,
        seed_edges,
        jump_flood,
        trace_light,
    });
}

fn trace_light_field(
    mut render_context: RenderContext,
    pipelines: Res<LightFieldPipelines>,
    bind_groups: Option<Res<LightFieldBindGroups>>,
    pipeline_cache: Res<PipelineCache>,
) {
    let Some(bind_groups) = bind_groups else { return };
    let (Some(draw_heights), Some(seed_edges), Some(jump_flood), Some(trace_light)) = (
        pipeline_cache.get_compute_pipeline(pipelines.draw_heights),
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
        let mut pass = render_context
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
        dispatch(draw_heights, &bind_groups.draw_heights);
        dispatch(seed_edges, &bind_groups.seed_edges);
        for bind_group in &bind_groups.jump_flood {
            dispatch(jump_flood, bind_group);
        }
        dispatch(trace_light, &bind_groups.trace_light);
    }
    time_span.end(render_context.command_encoder());
}
