//! Whether there is an audio output, and getting one back. `bevy_seedling` tries to start its
//! stream once at startup and again when the device it plays on goes; if there is no other
//! device then, it stays silent for good. So this looks for one again and again.

use std::{num::NonZeroU32, time::Duration};

use bevy::prelude::*;
use bevy_seedling::{
    context::{PreStreamRestartEvent, SampleRate, StreamRestartEvent, StreamStartEvent},
    firewheel::cpal::cpal::{
        self,
        traits::{DeviceTrait, HostTrait},
    },
    platform::{RestartAudioStream, initialize_stream},
    prelude::{AudioGraphOutput, Connect, LimiterNode},
};

/// How often to look whether there is a device. After each start that fails although there is
/// one, the wait gets longer by this much.
const CHECK_INTERVAL: Duration = Duration::from_secs(2);
/// Firewheel can leave a message for the audio thread behind with each failed start, and panics
/// once 128 are waiting.
const MAX_FAILED_STARTS: u32 = 100;

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<AudioOutput>()
        .add_systems(Update, check_device)
        .add_observer(|_: On<StreamStartEvent>, mut output: ResMut<AudioOutput>| {
            *output = AudioOutput::Playing;
        })
        .add_observer(lose_output)
        .add_observer(regain_output);
}

/// Sounds only start while it is `Playing`: they would wait for a device otherwise, and all
/// play at once when it comes.
#[derive(Resource, Debug)]
pub(super) enum AudioOutput {
    /// There was no output so far, so `bevy_seedling` hasn't set up what needs one.
    NeverStarted {
        failed_starts: u32,
    },
    Playing,
    /// The device went, or the stream is just restarting on another.
    Lost {
        failed_starts: u32,
    },
}

impl Default for AudioOutput {
    fn default() -> Self {
        Self::NeverStarted { failed_starts: 0 }
    }
}

impl AudioOutput {
    pub(super) fn is_playing(&self) -> bool {
        matches!(self, Self::Playing)
    }
}

/// Run condition: there is an audio output.
pub(super) fn has_output(output: Res<AudioOutput>) -> bool {
    output.is_playing()
}

/// Restarts the stream once there is a device again. Also when there is none any more: macOS may
/// report that as a change to another device, on which `bevy_seedling` keeps the stream.
fn check_device(
    time: Res<Time<Real>>,
    mut waited: Local<Duration>,
    mut output: ResMut<AudioOutput>,
    sample_rate: Option<Res<SampleRate>>,
    mut commands: Commands,
) {
    *waited += time.delta();
    let failed_starts = match *output {
        AudioOutput::Playing => 0,
        AudioOutput::NeverStarted { failed_starts } | AudioOutput::Lost { failed_starts } => {
            failed_starts
        }
    };
    if *waited < CHECK_INTERVAL * (failed_starts + 1) || failed_starts >= MAX_FAILED_STARTS {
        return;
    }
    *waited = Duration::ZERO;
    if has_device() == output.is_playing() {
        return;
    }
    match &mut *output {
        AudioOutput::Playing => {}
        // Counts as failed until the stream starts, which replaces the state.
        AudioOutput::NeverStarted { failed_starts } | AudioOutput::Lost { failed_starts } => {
            *failed_starts += 1;
        }
    }
    if sample_rate.is_none() {
        // The restart takes the rate before it from here. The one of the device replaces it.
        commands.insert_resource(SampleRate::new(NonZeroU32::new(48_000).expect("not 0")));
    }
    commands.trigger(RestartAudioStream);
}

/// Whether sound could play. Without a device, macOS still names one as the default, but one
/// without a configuration.
fn has_device() -> bool {
    cpal::default_host()
        .default_output_device()
        .is_some_and(|device| device.default_output_config().is_ok())
}

/// The stream is stopped, and may not start again.
fn lose_output(_: On<PreStreamRestartEvent>, mut output: ResMut<AudioOutput>) {
    if output.is_playing() {
        *output = AudioOutput::Lost { failed_starts: 0 };
    }
}

fn regain_output(
    restart: On<StreamRestartEvent>,
    mut output: ResMut<AudioOutput>,
    // The last node before the output (`AudioGraphTemplate::Game`).
    limiters: Query<Entity, With<LimiterNode>>,
    mut commands: Commands,
) {
    let was_lost = match &*output {
        AudioOutput::NeverStarted { .. } => {
            // The output only becomes a node now, and `bevy_seedling` gave up connecting to it.
            for limiter in &limiters {
                commands.entity(limiter).connect(AudioGraphOutput);
            }
            // What `bevy_seedling` does after its own first start: this makes it load sounds.
            initialize_stream(SampleRate::new(restart.current_rate), commands);
            true
        }
        AudioOutput::Lost { failed_starts } => *failed_starts > 0,
        AudioOutput::Playing => false,
    };
    if was_lost {
        info!("there is an audio output again");
    }
    *output = AudioOutput::Playing;
}
