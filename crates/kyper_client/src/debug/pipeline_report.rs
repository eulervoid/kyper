//! `KYPER_PIPELINE_REPORT=1`: logs which pipelines compile in which frame and how long the
//! frame waits for them, to find the freezes they cause.
//!
//! Metal keeps compiled shaders on disk, per app, so only the first start is slow. For a cold
//! start, run a copy of the binary from an `.app` bundle with a bundle identifier not used
//! before.

use std::collections::BTreeMap;

use bevy::{
    diagnostic::FrameCount,
    platform::time::Instant,
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        render_resource::{CachedPipelineState, PipelineCache, PipelineDescriptor},
    },
};

use crate::GameState;

pub(super) fn plugin(app: &mut App) {
    if std::env::var_os("KYPER_PIPELINE_REPORT").is_none() {
        return;
    }
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .insert_resource(PipelineReport {
            started: Instant::now(),
            frame: 0,
            state: GameState::default(),
            ready: Vec::new(),
        })
        .add_systems(ExtractSchedule, extract_frame)
        .add_systems(
            Render,
            compile_and_report
                .after(RenderSystems::PrepareBindGroups)
                .before(RenderSystems::Render),
        );
}

#[derive(Resource)]
struct PipelineReport {
    started: Instant,
    frame: u32,
    state: GameState,
    /// Whether each pipeline of the cache was ready when last looked at.
    ready: Vec<bool>,
}

fn extract_frame(
    mut report: ResMut<PipelineReport>,
    frame: Extract<Res<FrameCount>>,
    state: Extract<Res<State<GameState>>>,
) {
    report.frame = frame.0;
    report.state = *state.get();
}

/// Compiles what is queued right before Bevy would, to time it.
///
/// A pipeline whose shader wasn't there is queued again by one call and compiled by the next.
/// Three calls leave Bevy's own, the fourth, only to queue, so none compiles untimed.
fn compile_and_report(mut report: ResMut<PipelineReport>, mut cache: ResMut<PipelineCache>) {
    let start = Instant::now();
    for _ in 0..3 {
        cache.process_queue();
    }
    let waited = start.elapsed();

    let mut compiled = BTreeMap::<String, u32>::new();
    for (index, pipeline) in cache.pipelines().enumerate() {
        let ready = matches!(pipeline.state, CachedPipelineState::Ok(_));
        if report.ready.len() <= index {
            report.ready.push(false);
        }
        if ready && !report.ready[index] {
            let label = match &pipeline.descriptor {
                PipelineDescriptor::RenderPipelineDescriptor(descriptor) => &descriptor.label,
                PipelineDescriptor::ComputePipelineDescriptor(descriptor) => &descriptor.label,
                PipelineDescriptor::MeshPipelineDescriptor(descriptor) => &descriptor.label,
            };
            let label = label.as_deref().unwrap_or("unnamed").to_string();
            *compiled.entry(label).or_default() += 1;
        }
        report.ready[index] = ready;
    }
    if compiled.is_empty() {
        return;
    }
    let labels: Vec<String> = compiled
        .iter()
        .map(|(label, count)| format!("{count}x {label}"))
        .collect();
    info!(
        "KYPER_PIPELINE_REPORT: {:.2} s, frame {} ({:?}): {} pipelines in {:.0} ms: {}",
        report.started.elapsed().as_secs_f32(),
        report.frame,
        report.state,
        compiled.values().sum::<u32>(),
        waited.as_secs_f32() * 1000.0,
        labels.join(", "),
    );
}
