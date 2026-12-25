//! Holds `KYPER_SCREENSHOT` runs back to the GPU's pace. A window does that by itself, as it has
//! only a few images to draw into. Without one, a client faster than the GPU queues frame after
//! frame, until Metal is out of command buffers and the run holds gigabytes.

use std::{collections::VecDeque, time::Duration};

use bevy::{
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        render_resource::PollType,
        renderer::{RenderDevice, RenderQueue},
    },
};
use wgpu::SubmissionIndex;

use super::screenshot_requested;

/// As many as Bevy lets a window have by default.
const MAX_FRAMES_IN_FLIGHT: usize = 2;
/// A GPU that is stuck must not freeze the run: the GPU watchdog reports it, and the screenshot
/// has a timeout of its own.
const LONGEST_WAIT: Duration = Duration::from_secs(1);

pub(super) fn plugin(app: &mut App) {
    if !screenshot_requested() {
        return;
    }
    let Some(render_app) = app.get_sub_app_mut(RenderApp) else {
        return;
    };
    render_app.add_systems(
        Render,
        wait_for_earlier_frame.in_set(RenderSystems::Cleanup),
    );
}

/// Bevy has submitted this frame by now.
fn wait_for_earlier_frame(
    device: Res<RenderDevice>,
    queue: Res<RenderQueue>,
    mut in_flight: Local<VecDeque<SubmissionIndex>>,
) {
    in_flight.push_back(queue.submit([]));
    if in_flight.len() <= MAX_FRAMES_IN_FLIGHT {
        return;
    }
    let waited = device.poll(PollType::Wait {
        submission_index: in_flight.pop_front(),
        timeout: Some(LONGEST_WAIT),
    });
    if let Err(error) = waited {
        debug!("an earlier frame is still on the GPU: {error}");
    }
}
