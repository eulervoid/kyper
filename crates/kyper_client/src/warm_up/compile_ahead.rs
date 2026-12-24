//! Compiles pipelines on threads of its own, ahead of Bevy, so that the loading screen keeps
//! moving on a cold start.
//!
//! What these threads compile isn't drawn with: Bevy still compiles each pipeline itself, but
//! by then the graphics driver has its shaders and hands them over within milliseconds. Each
//! thread has a [`PipelineCache`] of its own, so both compile exactly the same.

use std::sync::{
    Mutex,
    mpsc::{Receiver, Sender, channel},
};
use std::thread::{self, JoinHandle};

use bevy::{
    asset::AssetId,
    prelude::*,
    render::{
        render_resource::{PipelineCache, PipelineDescriptor},
        renderer::RenderDevice,
    },
};

use super::shader_gate::set_shader;

enum Job {
    Shader(AssetId<Shader>, Shader),
    /// A pipeline, with its index in Bevy's cache.
    Pipeline(usize, PipelineDescriptor),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Progress {
    Unknown,
    Compiling,
    Done,
}

/// The threads; they end when this is dropped.
pub struct CompileAhead {
    threads: Vec<(Sender<Job>, JoinHandle<()>)>,
    done: Mutex<Receiver<usize>>,
    /// By index in Bevy's cache.
    pipelines: Vec<Progress>,
    next_thread: usize,
}

impl CompileAhead {
    pub fn start(device: &RenderDevice) -> Self {
        let (done_sender, done) = channel();
        // Half the cores, which leaves room for the frames.
        let thread_count =
            thread::available_parallelism().map_or(1, |cores| cores.get().div_ceil(2));
        let threads = (0..thread_count)
            .map(|_| {
                let (sender, jobs) = channel();
                let device = device.clone();
                let done = done_sender.clone();
                let thread = thread::Builder::new()
                    .name("compile ahead".into())
                    .spawn(move || compile(device, jobs, done))
                    .expect("the system starts a thread");
                (sender, thread)
            })
            .collect();
        Self {
            threads,
            done: Mutex::new(done),
            pipelines: Vec::new(),
            next_thread: 0,
        }
    }

    pub fn add_shader(&self, id: AssetId<Shader>, shader: &Shader) {
        for (jobs, _) in &self.threads {
            // Fails only if the thread panicked, which `update` takes care of.
            let _ = jobs.send(Job::Shader(id, shader.clone()));
        }
    }

    /// Compiles the pipeline with this index in Bevy's cache, unless that was asked before.
    pub fn compile(&mut self, index: usize, descriptor: &PipelineDescriptor) {
        if self.pipelines.len() <= index {
            self.pipelines.resize(index + 1, Progress::Unknown);
        }
        if self.pipelines[index] != Progress::Unknown {
            return;
        }
        let job = Job::Pipeline(index, clone_descriptor(descriptor));
        let _ = self.threads[self.next_thread].0.send(job);
        self.pipelines[index] = Progress::Compiling;
        self.next_thread = (self.next_thread + 1) % self.threads.len();
    }

    /// Takes in what the threads finished.
    pub fn update(&mut self) {
        let done = self.done.get_mut().expect("no one panics holding it");
        for index in done.try_iter() {
            self.pipelines[index] = Progress::Done;
        }
        // One panicked: leaves everything to Bevy, so that the game starts anyway.
        if self.threads.iter().any(|(_, thread)| thread.is_finished()) {
            self.pipelines.fill(Progress::Done);
        }
    }

    pub fn is_done(&self, index: usize) -> bool {
        self.pipelines.get(index) == Some(&Progress::Done)
    }

    pub fn is_compiling(&self) -> bool {
        self.pipelines.contains(&Progress::Compiling)
    }
}

fn compile(device: RenderDevice, jobs: Receiver<Job>, done: Sender<usize>) {
    let mut cache = PipelineCache::new(device.clone(), true);
    for job in jobs {
        match job {
            Job::Shader(id, shader) => set_shader(&mut cache, &device, id, shader),
            Job::Pipeline(index, descriptor) => {
                match descriptor {
                    PipelineDescriptor::RenderPipelineDescriptor(descriptor) => {
                        cache.queue_render_pipeline(*descriptor);
                    }
                    PipelineDescriptor::ComputePipelineDescriptor(descriptor) => {
                        cache.queue_compute_pipeline(*descriptor);
                    }
                    PipelineDescriptor::MeshPipelineDescriptor(descriptor) => {
                        cache.queue_mesh_pipeline(*descriptor);
                    }
                }
                cache.process_queue();
                // One that failed is done too: it fails in Bevy's cache as well, which logs it.
                if done.send(index).is_err() {
                    return;
                }
            }
        }
    }
}

fn clone_descriptor(descriptor: &PipelineDescriptor) -> PipelineDescriptor {
    match descriptor {
        PipelineDescriptor::RenderPipelineDescriptor(descriptor) => {
            PipelineDescriptor::RenderPipelineDescriptor(descriptor.clone())
        }
        PipelineDescriptor::ComputePipelineDescriptor(descriptor) => {
            PipelineDescriptor::ComputePipelineDescriptor(descriptor.clone())
        }
        PipelineDescriptor::MeshPipelineDescriptor(descriptor) => {
            PipelineDescriptor::MeshPipelineDescriptor(descriptor.clone())
        }
    }
}
