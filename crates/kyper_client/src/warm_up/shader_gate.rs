//! Spreads the warm-up's compiling over frames.
//!
//! Bevy's [`PipelineCache`] compiles everything it has queued in one go, and on macOS the
//! frame waits for it. What Bevy and its plugins queue as they start alone takes seconds, before
//! anything reaches the window. The cache can't hold back a pipeline, but one whose shader isn't
//! loaded yet waits for it. So the gate takes the shaders back out of the cache as they
//! arrive, and returns them one by one: first those of the loading screen, then as many per
//! frame as compile within [`FRAME_BUDGET`].
//!
//! Pipelines that share a shader still compile together, once it is through, and with a cold
//! cache even one takes longer than a frame. So once a frame turns out to compile that long,
//! `compile_ahead` compiles everything on threads of its own first, while the gate stays shut.
//! Where Bevy itself compiles beside the frame (not on macOS), that never comes to pass.

use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicU32, Ordering},
};
use std::time::Duration;

use bevy::{
    asset::AssetId,
    platform::{
        collections::{HashMap, HashSet},
        time::Instant,
    },
    prelude::*,
    render::{
        Extract, ExtractSchedule, Render, RenderApp, RenderSystems,
        render_resource::{CachedPipelineState, PipelineCache, PipelineDescriptor},
        renderer::RenderDevice,
    },
    shader::{ShaderCacheError, ShaderDefVal, ShaderImport},
};

use super::compile_ahead::CompileAhead;
use super::{QUIET_FRAMES, WarmUp};
use crate::GameState;

/// No further shader goes through in a frame that compiled for this long. Shaders that Metal
/// has on disk take a few ms each, so a warm start isn't held up; one it doesn't have mostly
/// takes longer than this by itself.
const FRAME_BUDGET: Duration = Duration::from_millis(50);
/// The same for shaders compiled ahead, so that the loading screen keeps moving meanwhile.
const FRAME_BUDGET_AHEAD: Duration = Duration::from_millis(5);
/// A frame that compiled for this long had shaders that Metal doesn't have on disk.
const COLD_COMPILE: Duration = Duration::from_millis(100);

/// The ends of the paths of the shaders that draw the loading screen: the UI's, and those that
/// bring a camera's image to the window. One that is missing here only shows it later.
const LOADING_SCREEN_SHADERS: [&str; 3] = [
    "bevy_ui_render/ui.wesl",
    "bevy_core_pipeline/blit/blit.wesl",
    "bevy_core_pipeline/fullscreen_vertex_shader.wesl",
];

pub fn plugin(app: &mut App) {
    let progress = CompileProgress::default();
    app.insert_resource(progress.clone());
    if let Some(render_app) = app.get_sub_app_mut(RenderApp) {
        render_app
            .insert_resource(progress)
            .init_resource::<ShaderGate>()
            .init_resource::<ArrivedShaders>()
            .add_systems(ExtractSchedule, (extract_opening, extract_arrived_shaders))
            .add_systems(
                Render,
                (
                    // Before anything can compile them.
                    hold_shaders.in_set(RenderSystems::ExtractCommands),
                    release_shaders
                        .after(RenderSystems::PrepareBindGroups)
                        .before(RenderSystems::Render),
                    count_pipelines.in_set(RenderSystems::Cleanup),
                )
                    .run_if(|gate: Res<ShaderGate>| gate.opening != Opening::Everything),
            )
            .add_systems(
                Render,
                release_everything
                    .in_set(RenderSystems::ExtractCommands)
                    .run_if(|gate: Res<ShaderGate>| gate.opening == Opening::Everything),
            );
    }
}

/// How far the compiling is; shared with the render world.
#[derive(Resource, Clone, Default)]
pub struct CompileProgress(Arc<PipelineCounts>);

#[derive(Default)]
struct PipelineCounts {
    ready: AtomicU32,
    known: AtomicU32,
    quiet_frames: AtomicU32,
    waiting: AtomicBool,
    cold: AtomicBool,
}

impl CompileProgress {
    /// Pipelines done with.
    pub fn ready(&self) -> u32 {
        self.0.ready.load(Ordering::Relaxed)
    }

    /// Pipelines that anything drawn so far needs, ready or not.
    pub fn known(&self) -> u32 {
        self.0.known.load(Ordering::Relaxed)
    }

    /// How many frames in a row compiled no pipeline.
    pub fn quiet_frames(&self) -> u32 {
        self.0.quiet_frames.load(Ordering::Relaxed)
    }

    pub fn restart_quiet_frames(&self) {
        self.0.quiet_frames.store(0, Ordering::Relaxed);
    }

    /// Whether pipelines wait for a shader that is held back.
    pub fn is_waiting(&self) -> bool {
        self.0.waiting.load(Ordering::Relaxed)
    }

    /// Whether some shaders weren't on disk, so that all compile ahead.
    pub fn is_cold(&self) -> bool {
        self.0.cold.load(Ordering::Relaxed)
    }
}

/// What the gate lets through.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Opening {
    #[default]
    LoadingScreen,
    /// Anything, within [`FRAME_BUDGET`].
    Budgeted,
    /// The warm-up is over: the gate holds nothing.
    Everything,
}

/// Render world: holds shaders back.
#[derive(Resource, Default)]
pub(crate) struct ShaderGate {
    opening: Opening,
    /// All shaders that arrived, held back or not.
    shaders: HashMap<AssetId<Shader>, Shader>,
    held: HashSet<AssetId<Shader>>,
    /// What any shader imports. A shader that needs one of these doesn't wait for it but
    /// fails, so they are never held.
    imported: HashSet<ShaderImport>,
    /// How long this frame waited for the pipelines let through.
    waited: Duration,
    /// Only with a cold cache.
    ahead: Option<CompileAhead>,
    /// How many frames in a row nothing compiled there.
    quiet_frames_ahead: u32,
}

impl ShaderGate {
    /// How long this frame waited for the pipelines let through, for `pipeline_report`.
    pub(crate) fn waited(&self) -> Duration {
        match self.opening {
            Opening::LoadingScreen | Opening::Budgeted => self.waited,
            Opening::Everything => Duration::ZERO,
        }
    }

    /// A held shader that a pipeline waits for and that may go through now.
    fn next_wanted(&self, cache: &PipelineCache) -> Option<AssetId<Shader>> {
        cache
            .pipelines()
            .filter(|pipeline| !matches!(pipeline.state, CachedPipelineState::Ok(_)))
            .flat_map(|pipeline| shaders_of(&pipeline.descriptor))
            .flatten()
            .find(|id| self.held.contains(id) && self.may_pass(id))
    }

    fn may_pass(&self, id: &AssetId<Shader>) -> bool {
        match self.opening {
            Opening::LoadingScreen => LOADING_SCREEN_SHADERS
                .iter()
                .any(|path| self.shaders[id].path.ends_with(path)),
            Opening::Budgeted | Opening::Everything => true,
        }
    }

    /// Hands what waits to [`CompileAhead`].
    fn compile_ahead(&mut self, cache: &PipelineCache) {
        let Some(ahead) = &mut self.ahead else {
            return;
        };
        ahead.update();
        for (index, pipeline) in cache.pipelines().enumerate() {
            if !matches!(pipeline.state, CachedPipelineState::Ok(_)) {
                ahead.compile(index, &pipeline.descriptor);
            }
        }
        if ahead.is_compiling() {
            self.quiet_frames_ahead = 0;
        } else {
            self.quiet_frames_ahead += 1;
        }
    }

    /// Whether to hold everything back for now, as some of it still compiles ahead or more is
    /// likely to turn up: a pipeline that does after its shader went through holds the frame up.
    fn waits_for_ahead(&self) -> bool {
        match self.opening {
            Opening::LoadingScreen | Opening::Everything => false,
            Opening::Budgeted => self.ahead.is_some() && self.quiet_frames_ahead < QUIET_FRAMES,
        }
    }
}

/// Render world: the shaders that Bevy put into the cache this frame.
#[derive(Resource, Default)]
struct ArrivedShaders(Vec<(AssetId<Shader>, Shader)>);

fn extract_opening(
    mut gate: ResMut<ShaderGate>,
    state: Extract<Res<State<GameState>>>,
    warm_up: Extract<Res<WarmUp>>,
) {
    gate.opening = match (state.get(), **warm_up) {
        (GameState::WarmUp, WarmUp::ShowingLoadingScreen { .. }) => Opening::LoadingScreen,
        (GameState::WarmUp, WarmUp::Compiling) => Opening::Budgeted,
        (GameState::BaseStation | GameState::Match | GameState::Results, _) => Opening::Everything,
    };
}

/// The same shaders that Bevy's `PipelineCache::extract_shaders` takes over.
fn extract_arrived_shaders(
    mut arrived: ResMut<ArrivedShaders>,
    gate: Res<ShaderGate>,
    shaders: Extract<Res<Assets<Shader>>>,
    mut events: Extract<MessageReader<AssetEvent<Shader>>>,
    mut took_first: Local<bool>,
) {
    if gate.opening == Opening::Everything {
        events.clear();
        return;
    }
    let mut take = |id| {
        if let Some(shader) = shaders.get(id) {
            arrived.0.push((id, shader.clone()));
        }
    };
    if !*took_first {
        *took_first = true;
        events.clear();
        shaders.ids().for_each(take);
        return;
    }
    for event in events.read() {
        match event {
            AssetEvent::Added { id } | AssetEvent::Modified { id } => take(*id),
            AssetEvent::Removed { .. }
            | AssetEvent::Unused { .. }
            | AssetEvent::LoadedWithDependencies { .. } => {}
        }
    }
}

fn hold_shaders(
    mut gate: ResMut<ShaderGate>,
    mut arrived: ResMut<ArrivedShaders>,
    mut cache: ResMut<PipelineCache>,
    device: Res<RenderDevice>,
) {
    let gate = &mut *gate;
    if arrived.0.is_empty() {
        return;
    }
    for (_, shader) in &arrived.0 {
        gate.imported.extend(shader.imports.iter().cloned());
    }
    for (id, shader) in arrived.0.drain(..) {
        cache.remove_shader(id);
        if let Some(ahead) = &gate.ahead {
            ahead.add_shader(id, &shader);
        }
        gate.held.insert(id);
        gate.shaders.insert(id, shader);
    }
    let imported = gate
        .held
        .extract_if(|id| gate.imported.contains(&gate.shaders[id].import_path));
    for id in imported {
        set_shader(&mut cache, &device, id, gate.shaders[&id].clone());
    }
}

pub(crate) fn release_shaders(
    mut gate: ResMut<ShaderGate>,
    mut cache: ResMut<PipelineCache>,
    device: Res<RenderDevice>,
) {
    let start = Instant::now();
    // Takes in what this frame queued.
    cache.process_queue();
    gate.compile_ahead(&cache);
    if !gate.waits_for_ahead() {
        let budget = match gate.ahead {
            Some(_) => FRAME_BUDGET_AHEAD,
            None => FRAME_BUDGET,
        };
        while start.elapsed() < budget
            && let Some(id) = gate.next_wanted(&cache)
        {
            gate.held.remove(&id);
            set_shader(&mut cache, &device, id, gate.shaders[&id].clone());
            // One call queues again what waited for the shader, the next compiles it.
            cache.process_queue();
            cache.process_queue();
        }
    }
    gate.waited = start.elapsed();
    if gate.waited > COLD_COMPILE && gate.ahead.is_none() {
        let ahead = CompileAhead::start(&device);
        for (id, shader) in &gate.shaders {
            ahead.add_shader(*id, shader);
        }
        gate.ahead = Some(ahead);
    }
}

fn release_everything(
    mut gate: ResMut<ShaderGate>,
    mut cache: ResMut<PipelineCache>,
    device: Res<RenderDevice>,
) {
    let gate = &mut *gate;
    for id in gate.held.drain() {
        set_shader(&mut cache, &device, id, gate.shaders[&id].clone());
    }
    gate.shaders.clear();
    gate.ahead = None;
}

/// Puts a shader into a cache as Bevy's `PipelineCache::extract_shaders` does: with the
/// definitions that `PipelineCache::new` gives every shader. Compare them when updating Bevy.
pub(super) fn set_shader(
    cache: &mut PipelineCache,
    device: &RenderDevice,
    id: AssetId<Shader>,
    mut shader: Shader,
) {
    let storage_buffers = device.limits().max_storage_buffers_per_shader_stage;
    let at_least = |count: u32| {
        ShaderDefVal::Bool(
            format!("AVAILABLE_STORAGE_BUFFER_BINDINGS__GE_{count}").into(),
            storage_buffers >= count,
        )
    };
    let global_definitions = [
        ShaderDefVal::UInt("AVAILABLE_STORAGE_BUFFER_BINDINGS".into(), storage_buffers),
        at_least(3),
        at_least(6),
    ];
    shader.shader_defs.splice(0..0, global_definitions);
    cache.set_shader(id, shader);
}

fn shaders_of(descriptor: &PipelineDescriptor) -> [Option<AssetId<Shader>>; 3] {
    match descriptor {
        PipelineDescriptor::RenderPipelineDescriptor(descriptor) => [
            Some(descriptor.vertex.shader.id()),
            descriptor.fragment.as_ref().map(|stage| stage.shader.id()),
            None,
        ],
        PipelineDescriptor::ComputePipelineDescriptor(descriptor) => {
            [Some(descriptor.shader.id()), None, None]
        }
        PipelineDescriptor::MeshPipelineDescriptor(descriptor) => [
            descriptor.task.as_ref().map(|stage| stage.shader.id()),
            Some(descriptor.mesh.shader.id()),
            descriptor.fragment.as_ref().map(|stage| stage.shader.id()),
        ],
    }
}

/// A pipeline that failed counts as done, so a broken shader doesn't hold up the game.
fn count_pipelines(
    cache: Res<PipelineCache>,
    gate: Res<ShaderGate>,
    progress: Res<CompileProgress>,
    mut compiled_before: Local<u32>,
) {
    let ahead = gate.ahead.as_ref();
    // Those compiled ahead count as ready, as Bevy hardly takes time for them.
    let (mut ready, mut compiled, mut known) = (0, 0, 0);
    let mut compiling = ahead.is_some_and(CompileAhead::is_compiling);
    for (index, pipeline) in cache.pipelines().enumerate() {
        known += 1;
        match &pipeline.state {
            CachedPipelineState::Ok(_)
            | CachedPipelineState::Err(
                ShaderCacheError::ProcessShaderError(_) | ShaderCacheError::CreateShaderModule(_),
            ) => {
                compiled += 1;
                ready += 1;
            }
            CachedPipelineState::Creating(_) => compiling = true,
            CachedPipelineState::Queued
            | CachedPipelineState::Err(
                ShaderCacheError::ShaderNotLoaded(_)
                | ShaderCacheError::ShaderImportNotYetAvailable,
            ) => ready += u32::from(ahead.is_some_and(|ahead| ahead.is_done(index))),
        }
    }
    let counts = &progress.0;
    counts.ready.store(ready, Ordering::Relaxed);
    counts.known.store(known, Ordering::Relaxed);
    counts
        .waiting
        .store(gate.next_wanted(&cache).is_some(), Ordering::Relaxed);
    counts.cold.store(ahead.is_some(), Ordering::Relaxed);
    if compiling || compiled != *compiled_before {
        progress.restart_quiet_frames();
    } else {
        counts.quiet_frames.fetch_add(1, Ordering::Relaxed);
    }
    *compiled_before = compiled;
}
