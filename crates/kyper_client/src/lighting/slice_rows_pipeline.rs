//! Render-world side of the slice visibility rows (`slice_rows`): once Bevy has numbered
//! the frame's lights, say which row each lamp reads, and build the rows in one compute
//! dispatch before the cameras render.

use bevy::{
    asset::load_embedded_asset,
    pbr::GlobalClusterableObjectMeta,
    prelude::*,
    render::{
        Render, RenderApp, RenderStartup, RenderSystems,
        render_asset::RenderAssets,
        render_resource::{
            binding_types::{storage_buffer, storage_buffer_read_only},
            encase, *,
        },
        renderer::{RenderContext, RenderDevice, RenderGraph, RenderGraphSystems, RenderQueue},
        storage::GpuShaderBuffer,
    },
};

use super::slice_rows::{
    ExtractedSliceLamp, GpuLampSlice, GpuSectionPart, GpuSliceLamps, GpuSliceView, LAMP_DIRECTIONS,
    LampShows, MAX_LAMPS, NO_ROW, SIGHT_DIRECTIONS, SIGHT_RANGE, SliceFrame, lamp_row, sight_row,
};
use super::{OcclusionLooks, SceneBuffers};
use crate::camera::MAX_VIEWS;

const WORKGROUP_SIZE: u32 = 64;

pub(super) fn build(app: &mut App) {
    app.sub_app_mut(RenderApp)
        .add_systems(RenderStartup, init_slice_rows_pipeline)
        .add_systems(
            Render,
            (
                write_slice_rows_buffers.in_set(RenderSystems::PrepareResources),
                prepare_slice_rows_bind_group.in_set(RenderSystems::PrepareBindGroups),
            ),
        )
        .add_systems(
            RenderGraph,
            // Before Hanabi's simulation, to be a stage of its own in `crate::gpu_watchdog`.
            build_slice_rows.in_set(RenderGraphSystems::Begin),
        );
}

/// Must match `RowJob` in `slice_rows.wesl`.
#[derive(ShaderType, Clone, Copy, Debug)]
struct GpuRowJob {
    origin: Vec2,
    range: f32,
    first: u32,
    directions: u32,
    /// How many of the parts it is built from: this frame's. The bound buffer can hold
    /// more, stale ones, as Bevy's `StorageBuffer` never binds less than its largest write.
    part_count: u32,
    /// The body whose cross-section doesn't block it (`ExtractedSliceLamp::within`), 0 for
    /// none.
    within: u32,
}

#[derive(Resource)]
struct SliceRowsPipeline {
    layout: BindGroupLayoutDescriptor,
    pipeline: CachedComputePipelineId,
}

#[derive(Resource, Default)]
struct SliceRowsBuffers {
    jobs: StorageBuffer<Vec<GpuRowJob>>,
    parts: StorageBuffer<Vec<GpuSectionPart>>,
    vertices: StorageBuffer<Vec<Vec2>>,
    /// Rows to build this frame (some of `jobs` may be a placeholder).
    job_count: u32,
}

#[derive(Resource)]
struct SliceRowsBindGroup(BindGroup);

fn init_slice_rows_pipeline(
    mut commands: Commands,
    asset_server: Res<AssetServer>,
    pipeline_cache: Res<PipelineCache>,
) {
    let layout = BindGroupLayoutDescriptor::new(
        "slice_rows",
        &BindGroupLayoutEntries::sequential(
            ShaderStages::COMPUTE,
            (
                storage_buffer_read_only::<Vec<GpuRowJob>>(false),
                storage_buffer_read_only::<Vec<GpuSectionPart>>(false),
                storage_buffer_read_only::<Vec<Vec2>>(false),
                storage_buffer::<Vec<Vec2>>(false),
            ),
        ),
    );
    let pipeline = pipeline_cache.queue_compute_pipeline(ComputePipelineDescriptor {
        label: Some("slice_rows".into()),
        layout: vec![layout.clone()],
        shader: load_embedded_asset!(asset_server.as_ref(), "slice_rows.wesl"),
        entry_point: Some("build_rows".into()),
        ..default()
    });
    commands.insert_resource(SliceRowsPipeline { layout, pipeline });
    commands.init_resource::<SliceRowsBuffers>();
}

/// Say which row each lamp reads (by the index Bevy gave its light this frame) and where
/// each view's sight row lies, and list the rows to build.
#[allow(clippy::too_many_arguments)]
fn write_slice_rows_buffers(
    frame: Res<SliceFrame>,
    occlusion: Res<OcclusionLooks>,
    scene_buffers: Res<SceneBuffers>,
    lamps: Query<(Entity, &ExtractedSliceLamp)>,
    lights: Res<GlobalClusterableObjectMeta>,
    gpu_buffers: Res<RenderAssets<GpuShaderBuffer>>,
    buffers: ResMut<SliceRowsBuffers>,
    render_device: Res<RenderDevice>,
    render_queue: Res<RenderQueue>,
) {
    let Some(lamp_buffer) = gpu_buffers.get(&scene_buffers.slice_lamps) else {
        return;
    };
    let mut header = GpuSliceLamps {
        view_count: frame.views.len() as u32,
        views: [GpuSliceView::default(); MAX_VIEWS],
        lamps: [GpuLampSlice::NONE; MAX_LAMPS],
        occlusion: occlusion.gpu(),
    };
    let part_count = frame.parts.len() as u32;
    let mut jobs = Vec::new();
    for (index, view) in frame.views.iter().enumerate() {
        header.views[index] = GpuSliceView {
            camera: view.camera,
            sight_origin: view.sight_origin.unwrap_or_default(),
            sight_row: view.sight_origin.map_or(NO_ROW, |_| sight_row(index)),
        };
        if let Some(origin) = view.sight_origin {
            jobs.push(GpuRowJob {
                origin,
                range: SIGHT_RANGE,
                first: sight_row(index),
                directions: SIGHT_DIRECTIONS,
                part_count,
                within: 0,
            });
        }
    }
    for (entity, lamp) in &lamps {
        let Some(&index) = lights.entity_to_index.get(&entity) else {
            continue;
        };
        if index >= MAX_LAMPS {
            continue;
        }
        header.lamps[index] = GpuLampSlice {
            row: lamp_row(index),
            faintness: lamp.faintness,
            softening: lamp.softening,
            shows_in_sight: match lamp.shows {
                LampShows::WithOwner => 0,
                LampShows::InSight => 1,
            },
        };
        jobs.push(GpuRowJob {
            origin: lamp.position.truncate(),
            range: lamp.range,
            first: lamp_row(index),
            directions: LAMP_DIRECTIONS,
            part_count,
            within: lamp.within,
        });
    }
    let mut bytes = encase::StorageBuffer::new(Vec::<u8>::new());
    bytes
        .write(&header)
        .expect("the slice lamps fit their buffer");
    render_queue.write_buffer(&lamp_buffer.buffer, 0, bytes.as_ref());

    // Storage buffers can't be empty: a job of no directions builds nothing, a part of no
    // vertices blocks nothing.
    let buffers = buffers.into_inner();
    buffers.job_count = jobs.len() as u32;
    if jobs.is_empty() {
        jobs.push(GpuRowJob {
            origin: Vec2::ZERO,
            range: 0.0,
            first: 0,
            directions: 0,
            part_count: 0,
            within: 0,
        });
    }
    let mut parts = frame.parts.clone();
    if parts.is_empty() {
        parts.push(GpuSectionPart {
            center: Vec2::ZERO,
            radius: 0.0,
            first_vertex: 0,
            vertex_count: 0,
            occluder: 0,
        });
    }
    let mut vertices = frame.vertices.clone();
    if vertices.is_empty() {
        vertices.push(Vec2::ZERO);
    }
    buffers.jobs.set(jobs);
    buffers.parts.set(parts);
    buffers.vertices.set(vertices);
    buffers.jobs.write_buffer(&render_device, &render_queue);
    buffers.parts.write_buffer(&render_device, &render_queue);
    buffers.vertices.write_buffer(&render_device, &render_queue);
}

fn prepare_slice_rows_bind_group(
    mut commands: Commands,
    pipeline: Res<SliceRowsPipeline>,
    scene_buffers: Res<SceneBuffers>,
    buffers: Res<SliceRowsBuffers>,
    gpu_buffers: Res<RenderAssets<GpuShaderBuffer>>,
    pipeline_cache: Res<PipelineCache>,
    render_device: Res<RenderDevice>,
) {
    let (Some(jobs), Some(parts), Some(vertices), Some(row_buffer)) = (
        buffers.jobs.binding(),
        buffers.parts.binding(),
        buffers.vertices.binding(),
        gpu_buffers.get(&scene_buffers.slice_rows),
    ) else {
        commands.remove_resource::<SliceRowsBindGroup>();
        return;
    };
    let bind_group = render_device.create_bind_group(
        "slice_rows",
        &pipeline_cache.get_bind_group_layout(&pipeline.layout),
        &BindGroupEntries::sequential((
            jobs,
            parts,
            vertices,
            row_buffer.buffer.as_entire_binding(),
        )),
    );
    commands.insert_resource(SliceRowsBindGroup(bind_group));
}

fn build_slice_rows(
    mut render_context: RenderContext,
    pipeline: Res<SliceRowsPipeline>,
    buffers: Res<SliceRowsBuffers>,
    bind_group: Option<Res<SliceRowsBindGroup>>,
    pipeline_cache: Res<PipelineCache>,
) {
    let (Some(bind_group), Some(compute_pipeline)) = (
        bind_group,
        pipeline_cache.get_compute_pipeline(pipeline.pipeline),
    ) else {
        return;
    };
    if buffers.job_count == 0 {
        return;
    }
    let mut pass = render_context
        .command_encoder()
        .begin_compute_pass(&ComputePassDescriptor {
            label: Some("slice_rows"),
            timestamp_writes: None,
        });
    pass.set_pipeline(compute_pipeline);
    pass.set_bind_group(0, &bind_group.0, &[]);
    pass.dispatch_workgroups(
        SIGHT_DIRECTIONS.max(LAMP_DIRECTIONS) / WORKGROUP_SIZE,
        buffers.job_count,
        1,
    );
}
