//! Hairline marks drawn over the views' finished pictures, like a technical drawing: the
//! arrows at a view's edge, the aim and heading ticks, the charge lines and the warp lanes.
//!
//! They stand still on the screen or move with a ship, while TAA takes the plane's motion for
//! whatever has none of its own: drawn into a view's picture, they dissolve as soon as the
//! camera moves. So the composite camera draws them, in window coordinates: at the window's
//! resolution at every render scale, over whatever is below them, in the very colour they
//! are given (there is no tone curve after them). Marks that lie still on the plane are drawn
//! into the picture instead (`render::PlaneMarkGizmos`).

use bevy::{
    camera::visibility::RenderLayers, ecs::system::SystemParam, prelude::*, window::PrimaryWindow,
};

use crate::camera::{COMPOSITE_LAYER, PlayerView, ViewArea};
use crate::render::BEAM_Z;

/// How wide (logical px) the marks' lines are.
const HAIRLINE: f32 = 1.0;

pub fn plugin(app: &mut App) {
    app.init_gizmo_group::<ScreenMarkGizmos>()
        .add_systems(Startup, configure_screen_mark_gizmos)
        .add_systems(Update, keep_hairline_width);
}

#[derive(Default, Reflect, GizmoConfigGroup)]
pub(crate) struct ScreenMarkGizmos;

fn configure_screen_mark_gizmos(mut store: ResMut<GizmoConfigStore>) {
    store.config_mut::<ScreenMarkGizmos>().0.render_layers = RenderLayers::layer(COMPOSITE_LAYER);
}

/// A gizmo line's width counts real pixels: two of them are a logical one on a Retina display.
///
/// Sets it only when it changes: whenever the store does, Avian's `PhysicsDebugPlugin` shows
/// every rigid body that was hidden.
fn keep_hairline_width(
    window: Single<&Window, With<PrimaryWindow>>,
    mut store: ResMut<GizmoConfigStore>,
) {
    let width = HAIRLINE * window.scale_factor();
    if store.config::<ScreenMarkGizmos>().0.line.width != width {
        store.config_mut::<ScreenMarkGizmos>().0.line.width = width;
    }
}

/// Every local player's view, to draw marks over.
#[derive(SystemParam)]
pub(crate) struct ViewScreens<'w, 's> {
    window: Single<'w, 's, &'static Window, With<PrimaryWindow>>,
    views: Query<
        'w,
        's,
        (
            &'static PlayerView,
            &'static Camera,
            &'static GlobalTransform,
            &'static ViewArea,
        ),
    >,
}

impl ViewScreens<'_, '_> {
    pub fn iter(&self) -> impl Iterator<Item = ViewScreen<'_>> {
        self.views
            .iter()
            .map(|(view, camera, camera_transform, area)| ViewScreen {
                view,
                camera,
                camera_transform,
                area: area.0,
                window_size: self.window.size(),
            })
    }
}

/// A view as a sheet to draw on: places on it are in logical px from its top left corner.
pub(crate) struct ViewScreen<'a> {
    pub view: &'a PlayerView,
    camera: &'a Camera,
    camera_transform: &'a GlobalTransform,
    /// The view's place in the window (logical px).
    area: Rect,
    window_size: Vec2,
}

impl ViewScreen<'_> {
    pub fn size(&self) -> Vec2 {
        self.area.size()
    }

    /// Where on the screen `point` of the play plane is.
    pub fn to_screen(&self, point: Vec2) -> Option<Vec2> {
        self.camera
            .world_to_viewport(self.camera_transform, point.extend(BEAM_Z))
            .ok()
    }

    /// The point on the play plane under `screen`.
    pub fn to_plane(&self, screen: Vec2) -> Option<Vec2> {
        let ray = self
            .camera
            .viewport_to_world(self.camera_transform, screen)
            .ok()?;
        let distance = (BEAM_Z - ray.origin.z) / ray.direction.z;
        Some(ray.get_point(distance).truncate())
    }

    /// Draws a line between two places on the screen, as far as it lies in the view.
    pub fn line(&self, gizmos: &mut Gizmos<ScreenMarkGizmos>, from: Vec2, to: Vec2, color: Color) {
        self.line_gradient(gizmos, [from, to], [color; 2]);
    }

    /// Like [`Self::line`], between two points of the play plane.
    pub fn plane_line(
        &self,
        gizmos: &mut Gizmos<ScreenMarkGizmos>,
        from: Vec2,
        to: Vec2,
        color: Color,
    ) {
        self.plane_line_gradient(gizmos, [from, to], [color; 2]);
    }

    /// Like [`Self::plane_line`], from one colour to another.
    pub fn plane_line_gradient(
        &self,
        gizmos: &mut Gizmos<ScreenMarkGizmos>,
        [from, to]: [Vec2; 2],
        colors: [Color; 2],
    ) {
        if let (Some(from), Some(to)) = (self.to_screen(from), self.to_screen(to)) {
            self.line_gradient(gizmos, [from, to], colors);
        }
    }

    fn line_gradient(
        &self,
        gizmos: &mut Gizmos<ScreenMarkGizmos>,
        [from, to]: [Vec2; 2],
        [from_color, to_color]: [Color; 2],
    ) {
        let Some([enter, leave]) = part_inside(self.size(), from, to) else {
            return;
        };
        gizmos.line_gradient_2d(
            self.in_composite(from.lerp(to, enter)),
            self.in_composite(from.lerp(to, leave)),
            from_color.mix(&to_color, enter),
            from_color.mix(&to_color, leave),
        );
    }

    /// Where the composite camera has a place on the screen: its origin is the window's
    /// centre, with +Y up.
    fn in_composite(&self, screen: Vec2) -> Vec2 {
        (self.area.min + screen - self.window_size / 2.0) * Vec2::new(1.0, -1.0)
    }
}

/// From where to where along it (0..1) a line is inside a rectangle of `size` with a corner at
/// the origin.
fn part_inside(size: Vec2, from: Vec2, to: Vec2) -> Option<[f32; 2]> {
    let along = to - from;
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    for axis in 0..2 {
        if along[axis] == 0.0 {
            if !(0.0..=size[axis]).contains(&from[axis]) {
                return None;
            }
            continue;
        }
        let at_start = -from[axis] / along[axis];
        let at_end = (size[axis] - from[axis]) / along[axis];
        enter = enter.max(at_start.min(at_end));
        leave = leave.min(at_start.max(at_end));
    }
    (enter < leave).then_some([enter, leave])
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Vec2 = Vec2::new(100.0, 50.0);

    #[test]
    fn a_line_is_cut_off_at_the_views_edges() {
        let part = |from: [f32; 2], to: [f32; 2]| part_inside(SIZE, from.into(), to.into());
        assert_eq!(part([10.0, 10.0], [90.0, 40.0]), Some([0.0, 1.0]), "inside");
        assert_eq!(
            part([50.0, 25.0], [150.0, 25.0]),
            Some([0.0, 0.5]),
            "into the other view"
        );
        assert_eq!(
            part([-50.0, 25.0], [150.0, 25.0]),
            Some([0.25, 0.75]),
            "right across"
        );
    }

    #[test]
    fn a_line_beside_the_view_is_not_drawn() {
        let part = |from: [f32; 2], to: [f32; 2]| part_inside(SIZE, from.into(), to.into());
        assert_eq!(part([120.0, 10.0], [120.0, 40.0]), None);
        assert_eq!(part([-50.0, 10.0], [-10.0, 40.0]), None);
        assert_eq!(part([-20.0, 20.0], [20.0, -30.0]), None, "past a corner");
    }
}
