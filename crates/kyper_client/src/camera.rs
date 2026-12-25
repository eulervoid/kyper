use avian2d::prelude::PhysicsSystems;
use bevy::{
    app::{HierarchyPropagatePlugin, Propagate},
    camera::{Hdr, ImageRenderTarget, RenderTarget, ShadowLodOrigin, visibility::RenderLayers},
    core_pipeline::{prepass::DepthPrepass, tonemapping::Tonemapping},
    pbr::ScreenSpaceTransmission,
    prelude::*,
    render::render_resource::TextureFormat,
    transform::TransformSystems,
    window::PrimaryWindow,
};
use kyper_sim::arena::ArenaConfig;

use crate::graphics::RenderScale;
use crate::lighting::SceneLooks;
pub use retro::RetroLooks;
use retro::{RetroMaterial, RetroParams};

mod retro;
use crate::roster::MAX_LOCAL_PLAYERS;

/// Most views on screen at once: one per local player (split-screen).
pub const MAX_VIEWS: usize = MAX_LOCAL_PLAYERS;
/// Camera height (m) with one view, and with the screen split: each half is narrow, so
/// the camera rises to show more around the ship.
const SINGLE_VIEW_HEIGHT: f32 = 70.0;
const SPLIT_VIEW_HEIGHT: f32 = 85.0;
/// A view's vertical field of view (degrees).
const FIELD_OF_VIEW: f32 = 45.0;
/// The widest window (width / height) that never shows where the backdrop ends: 32:9.
const WIDEST_WINDOW: f32 = 32.0 / 9.0;
/// How far (m) past the arena's edge a ship, and so its camera, can get. The boundary is soft
/// (`kyper_sim::arena`): the fastest fitting (about 100 m/s²), at full thrust straight across
/// the whole arena, turns back only after about 260 m, the medium one after about 110 m.
const FARTHEST_OVERSHOOT: f32 = 300.0;
/// Black seam between split views (physical px).
const SPLIT_SEAM: u32 = 2;
/// Render layers `VIEW_LAYERS_START + index` are seen by one view only (per-view gizmos).
const VIEW_LAYERS_START: usize = 1;
/// The composite camera's render layer, after the views' and the ship previews' layers:
/// it sees only the views' tiles and the marks over them (`crate::screen_marks`).
pub const COMPOSITE_LAYER: usize = VIEW_LAYERS_START + 2 * MAX_VIEWS;
/// The composite camera renders after the views, whose orders are their indices.
const COMPOSITE_CAMERA_ORDER: isize = MAX_VIEWS as isize;

/// The camera that draws to the window: each view camera's image as a tile at the view's
/// place, each view's HUD over it ([`ViewUi`]), and the menus and screens over all of them
/// (the default UI camera). It draws at the window's resolution, whatever the views'
/// [`RenderScale`].
///
/// Views don't share the window through viewports: Bevy 0.20's full-screen passes, TAA's
/// resolve among them, cover the whole render target and so squeezed each view into its
/// own part of it.
#[derive(Component, Debug)]
pub struct CompositeCamera;

/// Where a view camera's image shows in the window (logical px from its top left corner),
/// to turn the cursor into a point of the view.
#[derive(Component, Debug, Default)]
pub struct ViewArea(pub Rect);

/// On a tile of the composite: the view camera whose image it shows.
#[derive(Component, Debug)]
#[relationship(relationship_target = ShownBy)]
struct TileOf(Entity);

/// On a view camera: the tile that shows its image, which goes with it.
#[derive(Component, Debug)]
#[relationship_target(relationship = TileOf, linked_spawn)]
struct ShownBy(Entity);

/// On each UI node shown over a view (its HUD, labels and prompts): the view's camera.
/// Spawn its topmost node with [`ViewUi::root`]; its descendants get it from there.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
pub struct ViewUi(pub Entity);

impl ViewUi {
    /// For the topmost node of a UI over the view of `camera`: laid out in the view's area
    /// (`add_ui_area`), as if that were the whole window.
    pub fn root(camera: Entity) -> impl Bundle {
        (ViewUi(camera), Propagate(ViewUi(camera)))
    }
}

/// The node that covers a view camera's part of the window and holds the view's UI.
#[derive(Component, Debug)]
#[relationship(relationship_target = UiArea)]
struct UiAreaOf(Entity);

/// On a view camera: the node that holds the view's UI, which goes with it.
#[derive(Component, Debug)]
#[relationship_target(relationship = UiAreaOf, linked_spawn)]
struct UiArea(Entity);

/// Top-down camera that follows its view's ship in the XY plane. One is there for the
/// whole session and shows the menus; each match gives it the first local player's view and
/// adds a camera per further local player. Without a [`PlayerView`] it stays put.
#[derive(Component, Reflect, Debug)]
#[reflect(Component)]
pub struct FollowCamera {
    /// Set by the screen layout.
    pub height: f32,
    /// Exponential smoothing rate (1/s). Higher = snappier.
    pub smoothing: f32,
}

/// A local player's view of the match, on the camera that follows their ship. The view's HUD
/// and prompts show over it ([`ViewUi`]), its evac pointers are drawn in it, and the lighting
/// fills a media grid around each.
#[derive(Component, Debug, Clone, Copy)]
pub struct PlayerView {
    /// Position on screen, from the left; also the view's own render layer.
    pub index: usize,
    pub ship: Entity,
}

impl PlayerView {
    /// What the view's camera renders: everything shared, plus its own layer.
    pub fn render_layers(&self) -> RenderLayers {
        RenderLayers::from_layers(&[0, Self::own_layer(self.index)])
    }

    /// The layer only view `index` renders.
    pub fn own_layer(index: usize) -> usize {
        VIEW_LAYERS_START + index
    }

    /// The layer of the base station's ship preview, which no view renders.
    pub const PREVIEW_LAYER: usize = VIEW_LAYERS_START + MAX_VIEWS;
}

pub fn plugin(app: &mut App) {
    app.add_plugins(retro::plugin)
        .register_type::<FollowCamera>()
        .add_plugins(HierarchyPropagatePlugin::<ViewUi>::new(PostUpdate))
        .add_observer(add_tile)
        .add_observer(add_ui_area)
        .add_observer(put_in_ui_area)
        .add_systems(Startup, (spawn_composite_camera, spawn_session_camera))
        .add_systems(Update, lay_out_views)
        .add_systems(PostUpdate, apply_retro_looks.after(follow_target))
        .add_systems(
            PostUpdate,
            follow_target
                .after(PhysicsSystems::Writeback)
                .before(TransformSystems::Propagate),
        );
}

/// How far (m) from the origin, along x and y, any view ever sees at `height` (m) over
/// the plane: what is laid out over the arena as a backdrop reaches this far, so that its end
/// is never in view.
pub fn farthest_seen(arena: &ArenaConfig, height: f32) -> Vec2 {
    let bounds = arena.bounds();
    let edge = bounds.max.max(-bounds.min);
    edge + FARTHEST_OVERSHOOT + widest_view(height)
}

/// How far (m) from its camera, along x and y, any view ever sees at `height` (m) over the
/// plane, in windows up to [`WIDEST_WINDOW`].
pub fn widest_view(height: f32) -> Vec2 {
    let view = |camera_height: f32, aspect_ratio: f32| {
        let projection = PerspectiveProjection {
            aspect_ratio,
            ..view_projection()
        };
        seen_from(&projection, camera_height - height)
    };
    let single = view(SINGLE_VIEW_HEIGHT, WIDEST_WINDOW);
    let split = view(SPLIT_VIEW_HEIGHT, WIDEST_WINDOW / MAX_VIEWS as f32);
    single.max(split)
}

/// How far (m) from its middle, along x and y, a view with `projection` sees at `distance` (m)
/// below its camera.
pub fn seen_from(projection: &PerspectiveProjection, distance: f32) -> Vec2 {
    let half_height = distance * (projection.fov / 2.0).tan();
    Vec2::new(half_height * projection.aspect_ratio, half_height)
}

/// Every view's projection; Bevy keeps its aspect ratio on the size of the view's image.
fn view_projection() -> PerspectiveProjection {
    PerspectiveProjection {
        fov: FIELD_OF_VIEW.to_radians(),
        ..default()
    }
}

/// A camera looking straight down from above `position`, rendering in `order` into an
/// image of its own, which the composite camera shows (`lay_out_views`). Lit by Bevy's 3D
/// pipeline (PLAN §7.4): HDR with an AgX tone curve and bloom. `crate::graphics` adds what
/// depends on the graphics mode: anti-aliasing, shadow filtering and SSAO.
pub fn follow_camera(position: Vec2, order: isize) -> impl Bundle {
    let looks = SceneLooks::default();
    (
        Name::new("Camera"),
        Camera3d::default(),
        Camera { order, ..default() },
        (
            Hdr,
            Msaa::Off,
            // Fog clouds stop their march at the depth (`crate::lighting::FogMaterial`).
            DepthPrepass,
            // A warp bends the picture behind it (`crate::lighting::WarpMaterial`). Costs
            // nothing while there is none.
            ScreenSpaceTransmission::default(),
            Tonemapping::AgX,
            // Kept on the knobs by `SceneLooks`.
            looks.bloom(),
            looks.exposure(),
            // Each view's camera; Bevy picks one of them for the shadows' level of detail.
            ShadowLodOrigin,
        ),
        Projection::Perspective(view_projection()),
        // Identity rotation looks down -Z with +Y up: a straight top-down view.
        Transform::from_translation(position.extend(SINGLE_VIEW_HEIGHT)),
        FollowCamera {
            height: SINGLE_VIEW_HEIGHT,
            smoothing: 8.0,
        },
    )
}

fn spawn_composite_camera(mut commands: Commands) {
    commands.spawn((
        Name::new("Composite camera"),
        CompositeCamera,
        Camera2d,
        Camera {
            order: COMPOSITE_CAMERA_ORDER,
            // Shows in the seam between split views.
            clear_color: ClearColorConfig::Custom(Color::BLACK),
            ..default()
        },
        // The views' images are tone mapped already.
        Tonemapping::None,
        Msaa::Off,
        RenderLayers::layer(COMPOSITE_LAYER),
        IsDefaultUiCamera,
    ));
}

fn spawn_session_camera(mut commands: Commands) {
    // The menus and results show over it, full screen.
    commands.spawn(follow_camera(Vec2::ZERO, 0));
}

/// A view camera's tile in the composite, which `lay_out_views` gives its image, size and
/// place: a unit square scaled to the view's size, drawing the image through the retro pass
/// (`retro`).
fn add_tile(
    add: On<Add<FollowCamera>>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<RetroMaterial>>,
) {
    commands.entity(add.entity).insert(ViewArea::default());
    commands.spawn((
        Name::new("View tile"),
        TileOf(add.entity),
        Mesh2d(meshes.add(Rectangle::new(1.0, 1.0))),
        MeshMaterial2d(materials.add(RetroMaterial {
            params: RetroParams::default(),
            image: Handle::default(),
        })),
        RenderLayers::layer(COMPOSITE_LAYER),
    ));
}

/// The node a view's UI is laid out in, which `lay_out_views` puts over the view's tile.
fn add_ui_area(add: On<Add<FollowCamera>>, mut commands: Commands) {
    commands.spawn((
        Name::new("View UI"),
        UiAreaOf(add.entity),
        Node {
            position_type: PositionType::Absolute,
            overflow: Overflow::clip(),
            ..default()
        },
        // Under the menus.
        GlobalZIndex(-1),
    ));
}

fn put_in_ui_area(
    add: On<Add<Propagate<ViewUi>>>,
    mut commands: Commands,
    roots: Query<&ViewUi>,
    cameras: Query<&UiArea>,
) {
    if let Ok(&ViewUi(camera)) = roots.get(add.entity)
        && let Ok(&UiArea(area)) = cameras.get(camera)
    {
        commands.entity(add.entity).insert(ChildOf(area));
    }
}

/// Keeps each tile's retro pass on the looks (F2), with its dither pattern anchored to the
/// plane under the view's camera.
fn apply_retro_looks(
    looks: Res<RetroLooks>,
    window: Single<&Window, With<PrimaryWindow>>,
    cameras: Query<(&Transform, &Projection, &ViewArea, &ShownBy), With<FollowCamera>>,
    tiles: Query<&MeshMaterial2d<RetroMaterial>>,
    mut materials: ResMut<Assets<RetroMaterial>>,
) {
    for (transform, projection, area, shown_by) in &cameras {
        let Ok(tile) = tiles.get(shown_by.0) else {
            continue;
        };
        let Projection::Perspective(perspective) = projection else {
            continue;
        };
        let screen_size = (area.0.size() * window.scale_factor()).round();
        // The plane lies at z = 0, `translation.z` below the camera.
        let visible_height = 2.0 * transform.translation.z * (perspective.fov / 2.0).tan();
        let pixels_per_metre = screen_size.y / visible_height.max(1e-3);
        let params = RetroParams::new(
            &looks,
            transform.translation.truncate(),
            pixels_per_metre,
            screen_size,
        );
        if let Some(mut material) = materials.get_mut(&tile.0) {
            material.params = params;
        }
    }
}

/// One view fills the window; two split it side by side, which suits a top-down view
/// better than one above the other. Each view camera renders into an image of the size its
/// part of the window has, times the [`RenderScale`], which is made anew when that size
/// changes; its tile shows it there, with the view's UI over it.
fn lay_out_views(
    window: Single<&Window, With<PrimaryWindow>>,
    render_scale: Res<RenderScale>,
    mut cameras: Query<(
        &mut RenderTarget,
        &mut FollowCamera,
        &mut ViewArea,
        &ShownBy,
        &UiArea,
        Option<&PlayerView>,
    )>,
    mut ui_areas: Query<&mut Node, With<UiAreaOf>>,
    mut tiles: Query<(&MeshMaterial2d<RetroMaterial>, &mut Transform), Without<FollowCamera>>,
    mut images: ResMut<Assets<Image>>,
    mut materials: ResMut<Assets<RetroMaterial>>,
) {
    let window_size = window.physical_size();
    if window_size.cmpeq(UVec2::ZERO).any() {
        return; // minimised
    }
    let scale_factor = window.scale_factor();
    // Fewer pixels per logical one, so the view's logical size stays its part of the window.
    let image_scale_factor = scale_factor * render_scale.share();
    let split = cameras.iter().filter(|(.., view)| view.is_some()).count() > 1;
    for (mut target, mut follow, mut area, shown_by, ui_area, view) in &mut cameras {
        let physical_area = match view {
            Some(view) if split => {
                let width = window_size.x / MAX_VIEWS as u32;
                let left = width * view.index as u32;
                // The seam comes off the inner edges.
                let inner = |side: bool| if side { SPLIT_SEAM / 2 } else { 0 };
                let start = left + inner(view.index > 0);
                let end = left + width - inner(view.index + 1 < MAX_VIEWS);
                URect::new(start, 0, end, window_size.y)
            }
            Some(_) | None => URect::from_corners(UVec2::ZERO, window_size),
        };
        let size = (physical_area.size().as_vec2() * render_scale.share())
            .round()
            .as_uvec2()
            .max(UVec2::ONE);
        let fits = match &*target {
            RenderTarget::Image(image_target) => {
                image_target.scale_factor == image_scale_factor
                    && images
                        .get(&image_target.handle)
                        .is_some_and(|image| image.size() == size)
            }
            RenderTarget::Window(_) | RenderTarget::TextureView(_) | RenderTarget::None { .. } => {
                false
            }
        };
        let logical_area = Rect::from_corners(
            physical_area.min.as_vec2() / scale_factor,
            physical_area.max.as_vec2() / scale_factor,
        );
        if !fits {
            *target = RenderTarget::Image(ImageRenderTarget {
                handle: images.add(Image::new_target_texture(
                    size.x,
                    size.y,
                    TextureFormat::Rgba8UnormSrgb,
                    None,
                )),
                scale_factor: image_scale_factor,
            });
        }
        if (!fits || area.0 != logical_area)
            && let RenderTarget::Image(image_target) = &*target
            && let Ok((tile, mut transform)) = tiles.get_mut(shown_by.0)
        {
            area.0 = logical_area;
            if let Some(mut material) = materials.get_mut(&tile.0) {
                material.image = image_target.handle.clone();
            }
            // The composite camera's origin is the window's centre, with +Y up.
            let centre = logical_area.center() - window.size() / 2.0;
            transform.translation = Vec3::new(centre.x, -centre.y, 0.0);
            transform.scale = logical_area.size().extend(1.0);
            if let Ok(mut node) = ui_areas.get_mut(ui_area.0) {
                node.left = px(logical_area.min.x);
                node.top = px(logical_area.min.y);
                node.width = px(logical_area.width());
                node.height = px(logical_area.height());
            }
        }
        let height = if split {
            SPLIT_VIEW_HEIGHT
        } else {
            SINGLE_VIEW_HEIGHT
        };
        let height = crate::debug::camera_height().unwrap_or(height);
        if follow.height != height {
            follow.height = height;
        }
    }
}

/// Runs once the bodies are where this frame draws them. What marks places in the world on a
/// view's UI runs after it and before the UI's layout. That can't wait for transform propagation
/// (`base_station::exterior` lays out the UI before it), so it reads the `Transform`s of the
/// camera and the bodies, which have no parents: their `GlobalTransform`s are still the last
/// frame's.
pub(crate) fn follow_target(
    time: Res<Time>,
    targets: Query<&Transform, Without<FollowCamera>>,
    mut cameras: Query<(&mut Transform, &FollowCamera, Option<&PlayerView>)>,
) {
    for (mut cam_tf, follow, view) in &mut cameras {
        let Some(Ok(target)) = view.map(|view| targets.get(view.ship)) else {
            continue;
        };
        let goal = target.translation.truncate();
        let current = cam_tf.translation.truncate();
        let t = 1.0 - (-follow.smoothing * time.delta_secs()).exp();
        cam_tf.translation = current.lerp(goal, t).extend(follow.height);
        cam_tf.rotation = Quat::IDENTITY;
    }
}

#[cfg(test)]
mod tests {
    use bevy::window::WindowResolution;

    use super::*;

    /// At every render scale, alone and split: a view's logical size stays that of its part
    /// of the window, so the cursor and places in the world land where they are drawn, and
    /// its UI covers that part.
    #[test]
    fn views_keep_their_logical_size_at_every_render_scale() {
        for render_scale in [
            RenderScale::Full,
            RenderScale::ThreeQuarters,
            RenderScale::Half,
        ] {
            for view_count in [1, 2] {
                let mut app = App::new();
                app.add_plugins(AssetPlugin::default())
                    .init_asset::<Image>()
                    .init_asset::<Mesh>()
                    .init_asset::<RetroMaterial>()
                    .insert_resource(render_scale)
                    .add_observer(add_tile)
                    .add_observer(add_ui_area)
                    .add_systems(Update, lay_out_views);
                let resolution = WindowResolution::new(2560, 1440).with_scale_factor_override(2.0);
                app.world_mut().spawn((
                    Window {
                        resolution,
                        ..default()
                    },
                    PrimaryWindow,
                ));
                for index in 0..view_count {
                    let ship = app.world_mut().spawn_empty().id();
                    app.world_mut().spawn((
                        follow_camera(Vec2::ZERO, index as isize),
                        PlayerView { index, ship },
                    ));
                }
                app.update();

                let world = app.world_mut();
                let mut views = world.query::<(&RenderTarget, &ViewArea, &UiArea)>();
                assert_eq!(views.iter(world).count(), view_count);
                for (target, area, ui_area) in views.iter(world) {
                    let RenderTarget::Image(target) = target else {
                        panic!("a view renders into an image");
                    };
                    let image = world.resource::<Assets<Image>>().get(&target.handle);
                    let size = image.unwrap().size().as_vec2();
                    let share = size / (area.0.size() * 2.0);
                    assert!((share - render_scale.share()).abs().max_element() < 1e-3);
                    // Within a pixel on screen (images have whole pixels).
                    let logical_size = size / target.scale_factor;
                    assert!((logical_size - area.0.size()).abs().max_element() <= 0.5);
                    let node = world.get::<Node>(ui_area.0).unwrap();
                    assert_eq!(node.left, px(area.0.min.x));
                    assert_eq!(node.width, px(area.0.width()));
                }
            }
        }
    }
}
