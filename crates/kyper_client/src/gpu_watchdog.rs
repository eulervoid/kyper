//! Notices when the GPU stops finishing frames, and logs what it was given. A shader that
//! never ends freezes the client without a word: the GPU keeps working on it, Metal runs out
//! of command buffers and every thread that wants one waits for good. No panic, no crash
//! report. So each frame goes to the GPU in stages ([`FrameStage`]) instead of all at once,
//! and a thread of its own watches them. It names the one that got stuck, with the inputs
//! its shaders loop over ([`FrameContents`]).

use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
    thread,
    time::{Duration, Instant},
};

use bevy::{
    core_pipeline::{
        core_3d::main_opaque_pass_3d,
        deferred::node::late_deferred_prepass,
        schedule::{Core3d, Core3dSystems},
    },
    light::{SimulationLightSystems, cluster::Clusters},
    pbr::{
        LATE_SHADOW_PASS, allocate_uniforms, main_build_indirect_parameters, per_view_shadow_pass,
        shared_shadow_pass,
    },
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderStartup, RenderSystems,
        camera::ExtractedCamera,
        render_resource::PollType,
        renderer::{
            CurrentView, PendingCommandBuffers, RenderDevice, RenderGraph, RenderGraphSystems,
            RenderQueue,
        },
    },
};
use bevy_hanabi::ParticleEffect;

use crate::lighting::{GpuInputs, MediaSystems, SliceInputs};

/// A stage the GPU has worked on this long is stuck. macOS lets compute shaders run on
/// without a limit, and a busy machine can take a second or two.
const STUCK_AFTER: Duration = Duration::from_secs(5);
const CHECK_EVERY: Duration = Duration::from_secs(1);

pub fn plugin(app: &mut App) {
    app.add_systems(
        PostUpdate,
        keep_a_cluster.after(SimulationLightSystems::AssignLightsToClusters),
    );
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app
        .init_resource::<FrameContents>()
        .init_resource::<WorkOnGpu>()
        .add_systems(RenderStartup, start_watching)
        .add_systems(ExtractSchedule, note_contents)
        .add_systems(
            RenderGraph,
            (ApplyDeferred, submit_stage(FrameStage::SliceRows))
                .chain()
                .after(RenderGraphSystems::Begin)
                .before(RenderGraphSystems::Render),
        )
        // Bevy's SSAO system is private, so nothing can be ordered against it by name. But it
        // runs after all of `Prepass` and before all of `MainPass`: what is in those sets
        // can't share its stage.
        .configure_sets(Core3d, MediaSystems.in_set(Core3dSystems::Prepass))
        // Bevy adds no `ApplyDeferred` here itself: without it, what the systems before
        // recorded isn't pending yet.
        .add_systems(
            Core3d,
            (
                (
                    ApplyDeferred,
                    submit_stage(FrameStage::ParticlesAndLampShadows).run_if(view_is_a_camera),
                )
                    .chain()
                    .before(Core3dSystems::Prepass)
                    .before(allocate_uniforms),
                (
                    ApplyDeferred,
                    submit_stage(FrameStage::Prepass).run_if(view_is_a_camera),
                )
                    .chain()
                    .in_set(Core3dSystems::Prepass)
                    .after(late_deferred_prepass)
                    .after(main_build_indirect_parameters)
                    .after(per_view_shadow_pass::<LATE_SHADOW_PASS>)
                    .after(shared_shadow_pass::<LATE_SHADOW_PASS>)
                    .before(MediaSystems),
                (
                    ApplyDeferred,
                    submit_stage(FrameStage::Media).run_if(view_is_a_camera),
                )
                    .chain()
                    .in_set(Core3dSystems::Prepass)
                    .after(MediaSystems),
                (
                    ApplyDeferred,
                    submit_stage(FrameStage::Ssao).run_if(view_is_a_camera),
                )
                    .chain()
                    .in_set(Core3dSystems::MainPass)
                    .before(main_opaque_pass_3d),
                (
                    ApplyDeferred,
                    submit_stage(FrameStage::MainPass).run_if(view_is_a_camera),
                )
                    .chain()
                    .after(Core3dSystems::MainPass)
                    .before(Core3dSystems::EarlyPostProcess),
                (
                    ApplyDeferred,
                    submit_stage(FrameStage::PostProcess).run_if(view_is_a_camera),
                )
                    .chain()
                    .after(Core3dSystems::PostProcess),
            ),
        )
        .add_systems(Render, note_rest.in_set(RenderSystems::Cleanup));
}

/// The parts a frame is handed to the GPU in, in this order; from `ParticlesAndLampShadows`
/// to `PostProcess` once per camera (the first camera's takes the particles).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum FrameStage {
    /// `slice_rows.wesl`.
    SliceRows,
    /// Hanabi's simulation and the shadow maps that belong to no camera.
    ParticlesAndLampShadows,
    /// Bevy's light clustering, mesh preprocessing (also for the main pass), shadows and depth
    /// prepass.
    Prepass,
    /// The media grid and the fog sheets' maps.
    Media,
    /// Bevy's screen space ambient occlusion.
    Ssao,
    MainPass,
    PostProcess,
    /// What comes after the cameras, up to the end of the frame.
    Rest,
}

/// What a frame gives the GPU to loop over.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
struct FrameContents {
    /// The light clusters of each active 3D camera. None in a direction would keep Bevy's
    /// `cluster_z_slice.wesl` counting for good.
    clusters: Vec<UVec3>,
    particle_effects: usize,
    slices: SliceInputs,
}

#[derive(Debug)]
struct SubmittedStage {
    /// Counts up over all stages of all frames.
    number: u64,
    frame: u64,
    stage: FrameStage,
    at: Instant,
    contents: FrameContents,
}

/// The stages the GPU has not finished, the oldest first.
#[derive(Debug, Default)]
struct UnfinishedStages {
    stages: VecDeque<SubmittedStage>,
    submitted: u64,
    ended_frames: u64,
}

impl UnfinishedStages {
    fn submit(&mut self, stage: FrameStage, contents: FrameContents, now: Instant) -> u64 {
        self.submitted += 1;
        self.stages.push_back(SubmittedStage {
            number: self.submitted,
            frame: self.ended_frames + 1,
            stage,
            at: now,
            contents,
        });
        if stage == FrameStage::Rest {
            self.ended_frames += 1;
        }
        self.submitted
    }

    /// The GPU finishes stages in order.
    fn finish(&mut self, number: u64) {
        while self
            .stages
            .front()
            .is_some_and(|stage| stage.number <= number)
        {
            self.stages.pop_front();
        }
    }

    fn stuck(&self, now: Instant) -> Option<&SubmittedStage> {
        self.stages
            .front()
            .filter(|stage| now.duration_since(stage.at) >= STUCK_AFTER)
    }
}

#[derive(Resource, Clone, Default)]
struct WorkOnGpu(Arc<Mutex<UnfinishedStages>>);

impl WorkOnGpu {
    fn with<R>(&self, access: impl FnOnce(&mut UnfinishedStages) -> R) -> R {
        access(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }

    /// Follows what was submitted last.
    fn note(&self, stage: FrameStage, contents: &FrameContents, queue: &RenderQueue) {
        let number = self.with(|work| work.submit(stage, contents.clone(), Instant::now()));
        let work = self.clone();
        queue.on_submitted_work_done(move || work.with(|work| work.finish(number)));
    }
}

/// Without a cluster in depth, `cluster_z_slice.wesl` counts up to `0 - 1` and never ends.
/// Bevy (0.20.1) hands it that for an active camera with an empty viewport.
fn keep_a_cluster(mut cameras: Query<(&Camera, &mut Clusters)>) {
    for (camera, mut clusters) in &mut cameras {
        if camera.is_active && clusters.dimensions.min_element() == 0 {
            warn_once!("an active camera had no light clusters, which would freeze the GPU");
            clusters.dimensions = UVec3::ONE;
        }
    }
}

fn note_contents(
    mut contents: ResMut<FrameContents>,
    cameras: Extract<Query<(&Camera, &Clusters)>>,
    effects: Extract<Query<(), With<ParticleEffect>>>,
    slices: Extract<GpuInputs>,
) {
    contents.clusters.clear();
    contents.clusters.extend(
        cameras
            .iter()
            .filter(|(camera, _)| camera.is_active)
            .map(|(_, clusters)| clusters.dimensions),
    );
    contents.particle_effects = effects.iter().len();
    contents.slices = slices.count();
}

fn view_is_a_camera(view: Res<CurrentView>, cameras: Query<(), With<ExtractedCamera>>) -> bool {
    cameras.contains(view.0)
}

/// Hands the GPU what was recorded since the last stage.
fn submit_stage(
    stage: FrameStage,
) -> impl FnMut(ResMut<PendingCommandBuffers>, Res<FrameContents>, Res<WorkOnGpu>, Res<RenderQueue>)
{
    move |mut pending, contents, work, queue| {
        if pending.is_empty() {
            return;
        }
        queue.submit(pending.finish());
        work.note(stage, &contents, &queue);
    }
}

/// Bevy has submitted the rest of the frame by now.
fn note_rest(contents: Res<FrameContents>, work: Res<WorkOnGpu>, queue: Res<RenderQueue>) {
    work.note(FrameStage::Rest, &contents, &queue);
}

fn start_watching(work: Res<WorkOnGpu>, device: Res<RenderDevice>) {
    let (work, device) = (work.clone(), device.clone());
    let watching = thread::Builder::new()
        .name("GPU watchdog".into())
        .spawn(move || watch(&work, &device));
    if let Err(error) = watching {
        warn!("no GPU watchdog: {error}");
    }
}

fn watch(work: &WorkOnGpu, device: &RenderDevice) {
    let mut reported = None;
    loop {
        thread::sleep(CHECK_EVERY);
        if work.with(|work| work.stuck(Instant::now()).is_none()) {
            continue;
        }
        // wgpu only tells of finished work when something asks: nothing does while the
        // window is minimised. On a thread of its own, as a frozen device may never answer.
        let asking = thread::spawn({
            let device = device.clone();
            move || device.poll(PollType::Poll).is_ok()
        });
        thread::sleep(CHECK_EVERY);
        let answers = asking.is_finished();
        work.with(|work| {
            let Some(stuck) = work.stuck(Instant::now()) else {
                return;
            };
            if reported.replace(stuck.number) == Some(stuck.number) {
                return;
            }
            error!(
                "the GPU is stuck on {:?} of frame {} for {:.0} s, with {} stages waiting (the \
                 device {}). The frame holds {:?}",
                stuck.stage,
                stuck.frame,
                stuck.at.elapsed().as_secs_f32(),
                work.stages.len() - 1,
                if answers { "answers" } else { "is blocked" },
                stuck.contents,
            );
        });
        // A blocked device stays blocked: don't pile up threads that ask it.
        if !answers {
            let _ = asking.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_oldest_unfinished_stage_is_the_stuck_one() {
        let start = Instant::now();
        let later = |seconds| start + Duration::from_secs(seconds);
        let mut work = UnfinishedStages::default();
        let contents = |particle_effects| FrameContents {
            particle_effects,
            ..default()
        };
        work.submit(FrameStage::MainPass, contents(1), start);
        let first_frame = work.submit(FrameStage::Rest, contents(1), start);
        work.submit(FrameStage::Prepass, contents(2), later(1));
        work.submit(FrameStage::MainPass, contents(2), later(2));
        work.finish(first_frame);

        assert!(work.stuck(start + STUCK_AFTER).is_none());
        let stuck = work
            .stuck(later(1) + STUCK_AFTER)
            .expect("the second frame's prepass is late");
        assert_eq!(
            (stuck.frame, stuck.stage, &stuck.contents),
            (2, FrameStage::Prepass, &contents(2))
        );
    }
}
