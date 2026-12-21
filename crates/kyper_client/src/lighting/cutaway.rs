//! What each view draws in the plane, for cutting overhangs away above it (PLAN §7.4): an
//! overhang (an arch over the plane) must never hide what the sim says a player sees, so
//! scene materials with `Cutaway::AroundDrawn` drop their pixels whose view ray meets the
//! plane near one of these points (`plane_depth.wesl`). Per view, as split-screen views
//! draw different things: its own ship, and every observable it draws (drawn clarity > 0).

use bevy::{
    prelude::*,
    render::{
        Render, RenderApp, RenderSystems,
        extract_resource::{ExtractResource, ExtractResourcePlugin},
        render_asset::RenderAssets,
        render_resource::{ShaderType, encase},
        renderer::RenderQueue,
        storage::GpuShaderBuffer,
    },
    transform::TransformSystems,
};

use super::SceneBuffers;
use crate::camera::{FollowCamera, MAX_VIEWS, PlayerView};
use crate::glimpse::DrawnClarity;

/// Points per view; past these, the nearest to its camera are kept. Must match
/// `MAX_CUTAWAY_POINTS` in `plane_depth.wesl`.
const MAX_CUTAWAY_POINTS: usize = 64;

pub(super) fn plugin(app: &mut App) {
    app.init_resource::<CutawayFrame>().add_systems(
        PostUpdate,
        update_cutaway_frame.after(TransformSystems::Propagate),
    );
    if app.get_sub_app(RenderApp).is_none() {
        return;
    }
    app.add_plugins(ExtractResourcePlugin::<CutawayFrame>::default());
    app.sub_app_mut(RenderApp).add_systems(
        Render,
        write_cutaway_buffer.in_set(RenderSystems::PrepareResources),
    );
}

/// Must match `CutawayPoints` in `plane_depth.wesl`: per view (in the order of the
/// cameras), how many points it has, and its points (xy, from
/// `view × MAX_CUTAWAY_POINTS` on).
#[derive(ShaderType, Clone, Debug)]
pub(super) struct GpuCutawayPoints {
    counts: [UVec4; MAX_VIEWS],
    points: [Vec4; MAX_VIEWS * MAX_CUTAWAY_POINTS],
}

impl Default for GpuCutawayPoints {
    fn default() -> Self {
        Self {
            counts: [UVec4::ZERO; MAX_VIEWS],
            points: [Vec4::ZERO; MAX_VIEWS * MAX_CUTAWAY_POINTS],
        }
    }
}

#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
struct CutawayFrame(GpuCutawayPoints);

/// Collect each view's points. Uses the interpolated transforms, so the cut stays on what
/// is drawn.
fn update_cutaway_frame(
    cameras: Query<(&Camera, &GlobalTransform, &PlayerView), With<FollowCamera>>,
    ships: Query<&GlobalTransform>,
    drawn: Query<(&DrawnClarity, &GlobalTransform)>,
    mut frame: ResMut<CutawayFrame>,
) {
    let mut cameras: Vec<_> = cameras
        .iter()
        .filter(|(camera, ..)| camera.is_active)
        .collect();
    cameras.sort_by_key(|(camera, ..)| camera.order);
    cameras.truncate(MAX_VIEWS);
    let mut packed = GpuCutawayPoints::default();
    for (slot, (_, camera, view)) in cameras.iter().enumerate() {
        let eye = camera.translation().truncate();
        let mut points: Vec<Vec2> = ships
            .get(view.ship)
            .into_iter()
            .chain(
                drawn
                    .iter()
                    .filter(|(clarity, _)| clarity.0.get(view.index).is_some_and(|&c| c > 0.0))
                    .map(|(_, transform)| transform),
            )
            .map(|transform| transform.translation().truncate())
            .collect();
        if points.len() > MAX_CUTAWAY_POINTS {
            points.sort_by(|a, b| a.distance_squared(eye).total_cmp(&b.distance_squared(eye)));
            points.truncate(MAX_CUTAWAY_POINTS);
        }
        packed.counts[slot] = UVec4::new(points.len() as u32, 0, 0, 0);
        let first = slot * MAX_CUTAWAY_POINTS;
        for (index, point) in points.into_iter().enumerate() {
            packed.points[first + index] = point.extend(0.0).extend(0.0);
        }
    }
    frame.0 = packed;
}

fn write_cutaway_buffer(
    frame: Res<CutawayFrame>,
    scene_buffers: Res<SceneBuffers>,
    gpu_buffers: Res<RenderAssets<GpuShaderBuffer>>,
    render_queue: Res<RenderQueue>,
) {
    let Some(buffer) = gpu_buffers.get(&scene_buffers.cutaway) else {
        return;
    };
    let mut bytes = encase::StorageBuffer::new(Vec::<u8>::new());
    bytes
        .write(&frame.0)
        .expect("the cutaway points fit their buffer");
    render_queue.write_buffer(&buffer.buffer, 0, bytes.as_ref());
}
