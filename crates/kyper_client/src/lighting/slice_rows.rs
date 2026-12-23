//! Slice visibility rows (PLAN §7.4): what the plane's cross-sections hide from each lamp
//! and from each view's ship. A row is a circle of directions around a point in the plane,
//! each with the distance to the first cross-section that way and which body's it is.
//! Each frame, one compute dispatch (`slice_rows_pipeline`) builds a row for every lamp (a
//! Bevy light marked [`PlaneLamp`], 1024 directions) and a sight row for every view's
//! ship (4096, so the fog of war stays sharp up close), from the outlines.
//!
//! Every material that draws things in the world binds the rows (`SceneBuffers`) and reads
//! them with `slice_visibility.wesl`: scene materials multiply each lamp by the share of it
//! that gets past the cross-sections (soft by the lamp's size), all of them fog what the
//! view's ship can't see. The rows are the sim's tests (light and sight blocked by the
//! cross-section in the plane), so what looks lit or in sight is.
//!
//! A pixel on a solid body is never blocked by that body's own cross-section: its surface
//! faces the lamp or not, which Bevy's lighting decides. Bodies carry their occluder id
//! ([`occluder_id`]) in the upper half of their meshes' `MeshTag` for that.

use bevy::{
    app::Propagate,
    asset::embedded_asset,
    camera::visibility::RenderLayers,
    ecs::system::SystemParam,
    mesh::MeshTag,
    prelude::*,
    render::{
        RenderApp,
        extract_component::{ExtractComponent, ExtractComponentPlugin},
        extract_resource::{ExtractResource, ExtractResourcePlugin},
        render_resource::ShaderType,
        sync_component::SyncComponent,
    },
    transform::TransformSystems,
};
use kyper_sim::prelude::*;
use kyper_sim::slice::CrossSection;

use crate::camera::{FollowCamera, MAX_VIEWS, PlayerView};
use crate::render::RevealAll;

/// Lamps beyond this many (by Bevy's clustered light index) are not blocked by anything.
pub const MAX_LAMPS: usize = 256;
/// Directions in a lamp's row and in a sight row. Must match `slice_visibility.wesl`.
pub(super) const LAMP_DIRECTIONS: u32 = 1024;
pub(super) const SIGHT_DIRECTIONS: u32 = 4096;
/// Marks a lamp or a view without a row. Must match `slice_visibility.wesl`.
pub(super) const NO_ROW: u32 = u32::MAX;
/// How far (m) a sight row looks: past the corner of any view.
pub(super) const SIGHT_RANGE: f32 = 200.0;
/// Bodies farther than this (m) from every camera are left out of the rows: farther than
/// any lamp that lights the view, or than a sight row looks, reaches.
const BODY_REACH: f32 = SIGHT_RANGE + 50.0;

pub(super) fn plugin(app: &mut App) {
    embedded_asset!(app, "slice_rows.wesl");
    app.init_resource::<SliceFrame>()
        .add_observer(tag_occluder)
        .add_systems(
            PostUpdate,
            update_slice_frame.after(TransformSystems::Propagate),
        );
    if app.get_sub_app(RenderApp).is_some() {
        app.add_plugins((
            ExtractResourcePlugin::<SliceFrame>::default(),
            ExtractResourcePlugin::<super::OcclusionLooks>::default(),
            ExtractComponentPlugin::<PlaneLamp>::default(),
        ));
        super::slice_rows_pipeline::build(app);
    }
}

/// A Bevy light of the game's lamps (`crate::lighting::lamps`), shining from the plane as
/// the sim's `kyper_sim::Lamp` does: the cross-sections block it, and it is softened near
/// its source like the sim's lamp (`lamp_softening` in `slice_visibility.wesl`).
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct PlaneLamp {
    /// `kyper_sim::Lamp::softening` (m).
    pub softening: f32,
    pub shows: LampShows,
    pub place: LampPlace,
}

/// Whether a lamp shines from within the body it is a child of.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LampPlace {
    /// Every cross-section blocks it.
    #[default]
    Outside,
    /// Its body's own cross-section doesn't block it: the body glows, and lights what lies
    /// around it.
    WithinBody,
}

/// Where a view that doesn't draw a lamp's owner still draws its light.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LampShows {
    /// Nowhere: the light is as faint as its owner is drawn, so a glow never tells of a
    /// hidden ship.
    #[default]
    WithOwner,
    /// Wherever the view's ship sees what it lights: a headlight shines out from behind a
    /// rock that hides its ship.
    InSight,
}

/// A lamp as the rows and the media grid see it, in the render world.
#[derive(Component, Clone, Debug)]
pub struct ExtractedSliceLamp {
    pub(super) position: Vec3,
    pub(super) range: f32,
    /// Its colour times its brightness at 1 m (`kyper_sim::Lamp::intensity`).
    pub(super) color: Vec3,
    /// Its size (m), which softens the edges of what blocks it.
    pub(super) radius: f32,
    /// `PlaneLamp::softening`.
    pub(super) softening: f32,
    /// A spotlight's cone; none for a point light.
    pub(super) cone: Option<ExtractedCone>,
    /// Per view, a byte of how faint its owner is drawn (`DrawnClarity::mesh_tag`).
    pub(super) faintness: u32,
    pub(super) shows: LampShows,
    /// The occluder id of the body it shines out of (`LampPlace::WithinBody`), 0 for none.
    pub(super) within: u32,
    /// The views that draw it: only they get its light.
    pub(super) layers: RenderLayers,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ExtractedCone {
    /// Unit vector along its axis.
    pub(super) direction: Vec3,
    pub(super) inner_angle: f32,
    pub(super) outer_angle: f32,
}

impl SyncComponent<RenderApp> for PlaneLamp {
    type Target = ExtractedSliceLamp;
}

impl ExtractComponent<RenderApp> for PlaneLamp {
    type QueryData = (
        &'static PlaneLamp,
        &'static GlobalTransform,
        Option<&'static PointLight>,
        Option<&'static SpotLight>,
        Option<&'static MeshTag>,
        Option<&'static RenderLayers>,
    );
    type QueryFilter = ();
    type Out = ExtractedSliceLamp;

    fn extract_component(
        (lamp, transform, point, spot, tag, layers): (
            &PlaneLamp,
            &GlobalTransform,
            Option<&PointLight>,
            Option<&SpotLight>,
            Option<&MeshTag>,
            Option<&RenderLayers>,
        ),
    ) -> Option<ExtractedSliceLamp> {
        let (color, intensity, range, radius, cone) = match (point, spot) {
            (Some(light), _) => (
                light.color,
                light.intensity,
                light.range,
                light.radius,
                None,
            ),
            (None, Some(light)) => {
                let cone = ExtractedCone {
                    direction: transform.forward().into(),
                    inner_angle: light.inner_angle,
                    outer_angle: light.outer_angle,
                };
                (
                    light.color,
                    light.intensity,
                    light.range,
                    light.radius,
                    Some(cone),
                )
            }
            (None, None) => return None,
        };
        Some(ExtractedSliceLamp {
            position: transform.translation(),
            range,
            color: color.to_linear().to_vec3() * lamp_intensity(intensity),
            radius,
            softening: lamp.softening,
            cone,
            // The upper half carries the occluder id of the body it is a child of
            // (`tag_occluder`).
            faintness: tag.map_or(0, |tag| tag.value & 0xffff),
            shows: lamp.shows,
            within: match lamp.place {
                LampPlace::Outside => 0,
                LampPlace::WithinBody => tag.map_or(0, |tag| tag.value >> 16),
            },
            layers: layers.cloned().unwrap_or_default(),
        })
    }
}

/// A Bevy light's brightness at 1 m (`kyper_sim::Lamp::intensity`) from its intensity in
/// lumens: the inverse of `lamps::bevy_intensity`.
fn lamp_intensity(lumens: f32) -> f32 {
    lumens / (4.0 * std::f32::consts::PI * std::f32::consts::PI)
}

/// Directions in all rows together: the views' sight rows first, then the lamps'.
pub(super) const ROW_ENTRIES: u32 =
    MAX_VIEWS as u32 * SIGHT_DIRECTIONS + MAX_LAMPS as u32 * LAMP_DIRECTIONS;

/// The first direction of view `view`'s sight row.
pub(super) fn sight_row(view: usize) -> u32 {
    view as u32 * SIGHT_DIRECTIONS
}

/// The first direction of the row of Bevy light `index` (its clustered index).
pub(super) fn lamp_row(index: usize) -> u32 {
    MAX_VIEWS as u32 * SIGHT_DIRECTIONS + index as u32 * LAMP_DIRECTIONS
}

/// Must match `SliceView` in `slice_visibility.wesl`.
#[derive(ShaderType, Clone, Copy, Debug, Default, PartialEq)]
pub(super) struct GpuSliceView {
    pub(super) camera: Vec2,
    pub(super) sight_origin: Vec2,
    pub(super) sight_row: u32,
}

/// Must match `LampSlice` in `slice_visibility.wesl`.
#[derive(ShaderType, Clone, Copy, Debug)]
pub(super) struct GpuLampSlice {
    pub(super) row: u32,
    pub(super) faintness: u32,
    pub(super) softening: f32,
    /// 1 for [`LampShows::InSight`], else 0.
    pub(super) shows_in_sight: u32,
}

impl GpuLampSlice {
    pub(super) const NONE: Self = Self {
        row: NO_ROW,
        faintness: 0,
        softening: 0.0,
        shows_in_sight: 0,
    };
}

/// Must match `SliceLamps` in `slice_visibility.wesl`.
#[derive(ShaderType, Clone, Debug)]
pub(super) struct GpuSliceLamps {
    pub(super) view_count: u32,
    pub(super) views: [GpuSliceView; MAX_VIEWS],
    pub(super) lamps: [GpuLampSlice; MAX_LAMPS],
    pub(super) occlusion: GpuOcclusionLooks,
}

/// `OcclusionLooks` for the shaders. Must match `OcclusionLooks` in
/// `slice_visibility.wesl`.
#[derive(ShaderType, Clone, Copy, Debug)]
pub(super) struct GpuOcclusionLooks {
    /// rgb the veil's colour, a the cover.
    pub(super) veil: LinearRgba,
    /// rgb the edge's colour, a its width (px).
    pub(super) edge: LinearRgba,
    /// rgb the hatching's and dots' colour, a their spacing (m).
    pub(super) pattern: LinearRgba,
    /// rgb the tint of things out of sight, a the dots' radius (px).
    pub(super) tint: LinearRgba,
    pub(super) style: u32,
    pub(super) saturation: f32,
    pub(super) brightness: f32,
}

/// Must match `SectionPart` in `slice_rows.wesl`.
#[derive(ShaderType, Clone, Copy, Debug)]
pub(super) struct GpuSectionPart {
    pub(super) center: Vec2,
    pub(super) radius: f32,
    pub(super) first_vertex: u32,
    pub(super) vertex_count: u32,
    pub(super) occluder: u32,
}

/// What the rows are built from this frame.
#[derive(Resource, Clone, Default, ExtractResource)]
#[extract_app(RenderApp)]
pub(super) struct SliceFrame {
    /// One per view, in the order of the cameras.
    pub(super) views: Vec<SliceFrameView>,
    /// The convex parts of the cross-sections near a camera.
    pub(super) parts: Vec<GpuSectionPart>,
    /// Their vertices, in world space, counter-clockwise.
    pub(super) vertices: Vec<Vec2>,
}

/// How much there is for the shaders to loop over: the lamps for the rows and the media
/// grid, the parts for each row's directions. Read by the GPU watchdog (`crate::gpu_watchdog`).
#[derive(SystemParam)]
pub(crate) struct GpuInputs<'w, 's> {
    lamps: Query<'w, 's, &'static GlobalTransform, With<PlaneLamp>>,
    frame: Res<'w, SliceFrame>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct SliceInputs {
    lamps: usize,
    /// Lamps whose place is no finite number.
    broken_lamps: usize,
    parts: usize,
    vertices: usize,
    broken_vertices: usize,
}

impl GpuInputs<'_, '_> {
    pub(crate) fn count(&self) -> SliceInputs {
        let lamps = self.lamps.iter();
        SliceInputs {
            lamps: lamps.len(),
            broken_lamps: lamps
                .filter(|transform| !transform.translation().is_finite())
                .count(),
            parts: self.frame.parts.len(),
            vertices: self.frame.vertices.len(),
            broken_vertices: self
                .frame
                .vertices
                .iter()
                .filter(|vertex| !vertex.is_finite())
                .count(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SliceFrameView {
    pub(super) camera: Vec2,
    /// Where the view's ship sees from; none without fog of war (no ship to see from, or
    /// everything revealed).
    pub(super) sight_origin: Option<Vec2>,
}

/// The id the rows tell a body's cross-section by (never 0, which means none): its
/// entity's index, folded into 16 bits. Two bodies share one only 65535 entities apart.
pub fn occluder_id(body: Entity) -> u32 {
    body.index_u32() % 0xffff + 1
}

/// A body's meshes carry its occluder id in the upper half of their `MeshTag`, so its own
/// cross-section never hides a lamp from its surface (`slice_visibility.wesl`). Bodies are
/// never glimpsed, so the lower half (`DrawnClarity::mesh_tag`) stays clear.
fn tag_occluder(insert: On<Insert<CrossSection>>, mut commands: Commands) {
    let tag = MeshTag::new(occluder_id(insert.entity) << 16);
    commands.entity(insert.entity).insert(Propagate(tag));
}

/// Collect the views and the cross-sections near them. Uses the interpolated transforms,
/// so the rows stay on the meshes.
fn update_slice_frame(
    reveal: Res<RevealAll>,
    cameras: Query<(&Camera, &GlobalTransform, Option<&PlayerView>), With<FollowCamera>>,
    ships: Query<&GlobalTransform, (With<Ship>, Without<ShipInactive>)>,
    bodies: Query<(Entity, &GlobalTransform, &CrossSection)>,
    mut frame: ResMut<SliceFrame>,
) {
    let frame = &mut *frame;
    let mut cameras: Vec<_> = cameras
        .iter()
        .filter(|(camera, ..)| camera.is_active)
        .collect();
    cameras.sort_by_key(|(camera, ..)| camera.order);
    cameras.truncate(MAX_VIEWS);
    frame.views = cameras
        .iter()
        .map(|(_, transform, view)| SliceFrameView {
            camera: transform.translation().truncate(),
            // Fog only from an active ship, and none while everything is revealed.
            sight_origin: view
                .and_then(|view| ships.get(view.ship).ok())
                .filter(|_| !reveal.0)
                .map(|ship| ship.translation().truncate()),
        })
        .collect();

    frame.parts.clear();
    frame.vertices.clear();
    for (body, transform, section) in &bodies {
        let position = transform.translation().truncate();
        let near_a_camera = frame
            .views
            .iter()
            .any(|view| view.camera.distance(position) < BODY_REACH);
        if !near_a_camera {
            continue;
        }
        for part in section.parts() {
            let first_vertex = frame.vertices.len();
            frame.vertices.extend(
                part.iter()
                    .map(|vertex| transform.transform_point(vertex.extend(0.0)).truncate()),
            );
            let corners = &frame.vertices[first_vertex..];
            let center = corners.iter().sum::<Vec2>() / corners.len() as f32;
            let radius = corners
                .iter()
                .map(|corner| corner.distance(center))
                .fold(0.0, f32::max);
            frame.parts.push(GpuSectionPart {
                center,
                radius,
                first_vertex: first_vertex as u32,
                vertex_count: corners.len() as u32,
                occluder: occluder_id(body),
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    fn view_camera_of(app: &mut App, index: usize, ship: Entity) {
        let view = PlayerView { index, ship };
        app.world_mut().spawn((
            Camera {
                order: index as isize,
                ..default()
            },
            GlobalTransform::default(),
            FollowCamera {
                height: 0.0,
                smoothing: 0.0,
            },
            view.render_layers(),
            view,
        ));
    }

    /// Where each view's sight row looks from, in view order.
    fn sight_origins(app: &mut App) -> Vec<Option<Vec2>> {
        app.world_mut().run_system_once(update_slice_frame).unwrap();
        let frame = app.world().resource::<SliceFrame>();
        frame.views.iter().map(|view| view.sight_origin).collect()
    }

    #[test]
    fn each_view_sees_from_its_own_active_ship_unless_revealed() {
        let mut app = App::new();
        app.init_resource::<RevealAll>()
            .init_resource::<SliceFrame>();
        let ship = |app: &mut App, x: f32| {
            app.world_mut()
                .spawn((
                    Ship,
                    GlobalTransform::from_translation(Vec3::new(x, 0.0, 0.0)),
                ))
                .id()
        };
        let (first, second) = (ship(&mut app, 1.0), ship(&mut app, 2.0));
        view_camera_of(&mut app, 0, first);
        view_camera_of(&mut app, 1, second);
        assert_eq!(
            sight_origins(&mut app),
            vec![Some(Vec2::X), Some(Vec2::new(2.0, 0.0))]
        );

        app.world_mut()
            .entity_mut(second)
            .insert(ShipInactive::Aboard);
        assert_eq!(sight_origins(&mut app), vec![Some(Vec2::X), None]);

        app.world_mut().resource_mut::<RevealAll>().0 = true;
        assert_eq!(sight_origins(&mut app), vec![None, None]);
    }

    #[test]
    fn rows_get_the_cross_sections_near_a_camera_tagged_by_body() {
        let mut app = App::new();
        app.init_resource::<RevealAll>()
            .init_resource::<SliceFrame>();
        view_camera_of(&mut app, 0, Entity::PLACEHOLDER);
        let square = [
            Vec2::new(-1.0, -1.0),
            Vec2::new(1.0, -1.0),
            Vec2::new(1.0, 1.0),
            Vec2::new(-1.0, 1.0),
        ];
        let body = |app: &mut App, x: f32| {
            app.world_mut()
                .spawn((
                    CrossSection::convex(&square),
                    GlobalTransform::from_translation(Vec3::new(x, 0.0, 0.0)),
                ))
                .id()
        };
        let near = body(&mut app, 10.0);
        body(&mut app, BODY_REACH + 10.0);
        app.world_mut().run_system_once(update_slice_frame).unwrap();
        let frame = app.world().resource::<SliceFrame>();
        assert_eq!(frame.parts.len(), 1);
        let part = frame.parts[0];
        assert_eq!(part.occluder, occluder_id(near));
        assert_eq!(part.center, Vec2::new(10.0, 0.0));
        assert!((part.radius - 2f32.sqrt()).abs() < 1e-5);
        assert_eq!(part.vertex_count, 4);
        assert_eq!(frame.vertices[0], Vec2::new(9.0, -1.0));
    }
}
