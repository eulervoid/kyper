//! Names written on the plane, in the HUD's font at its own size, so they stay crisp: each
//! grid cell's (`GridCell`) in its north-west corner, faint, and each extraction zone's
//! (its cell's) in its middle, in the zones' colour. One set per view, on that view's UI,
//! placed every frame where the plane's points are on its screen. Only what is in the view
//! shows.

use bevy::prelude::*;
use kyper_sim::{
    arena::{ArenaConfig, ArenaPart, GridCell},
    prelude::*,
};

use crate::GameState;
use crate::camera::PlayerView;
use crate::render::{GRID_Z, ZONE_COLOR};
use crate::ui::{self, UiFont, colors};

/// From a cell's north-west corner to its name (logical px), right and down.
const CELL_LABEL_INSET: Vec2 = Vec2::new(4.0, 3.0);
/// How far (logical px) past the view's edges a name may sit and still show, so names
/// don't pop in at the edge.
const VIEW_MARGIN: f32 = 40.0;

pub(super) fn plugin(app: &mut App) {
    // After the camera has followed its ship, so the names stay put on the world as it
    // moves.
    app.add_systems(
        PostUpdate,
        (spawn_plane_labels, place_plane_labels)
            .chain()
            .after(crate::camera::follow_target)
            .before(bevy::ui::UiSystems::Layout)
            .run_if(in_state(GameState::Match)),
    );
}

/// What a name on the plane names, and so where it sits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Named {
    /// A grid cell: its name in its north-west corner.
    Cell(GridCell),
    /// An extraction zone (this entity): its cell's name in its middle.
    Zone(Entity),
}

/// A name on the plane, on the UI of the view its `UiTargetCamera` targets.
#[derive(Component)]
struct PlaneLabel(Named);

/// Gives each view the cells' names once, and each zone's name as the zone arrives (a
/// server's zones replicate in after the match starts).
fn spawn_plane_labels(
    mut commands: Commands,
    font: Res<UiFont>,
    arena: Res<ArenaConfig>,
    views: Query<Entity, With<PlayerView>>,
    zones: Query<(Entity, &ExtractionZone)>,
    labels: Query<(&PlaneLabel, &UiTargetCamera)>,
) {
    for camera in &views {
        let has = |named: Named| {
            labels
                .iter()
                .any(|(label, target)| target.entity() == camera && label.0 == named)
        };
        let cells = arena
            .cells(ArenaPart::Whole)
            .map(|cell| (Named::Cell(cell), cell));
        let zones = zones
            .iter()
            .map(|(entity, zone)| (Named::Zone(entity), zone.cell()));
        for (named, cell) in cells.chain(zones) {
            if has(named) {
                continue;
            }
            let (color, justify) = match named {
                Named::Cell(_) => (colors::CELL_LABEL, JustifyContent::Start),
                Named::Zone(_) => (
                    Color::from(ZONE_COLOR.to_linear() * 4.0),
                    JustifyContent::Center,
                ),
            };
            commands
                .spawn((
                    Name::new("Plane label"),
                    PlaneLabel(named),
                    DespawnOnExit(GameState::Match),
                    UiTargetCamera(camera),
                    // Under the rest of the HUD.
                    ZIndex(-1),
                    Node {
                        position_type: PositionType::Absolute,
                        width: px(0),
                        justify_content: justify,
                        display: Display::None,
                        ..default()
                    },
                ))
                .with_child((
                    font.text(arena.cell_name(cell), ui::TEXT_SIZE, color),
                    TextLayout::no_wrap(),
                ));
        }
    }
}

/// Puts each name where its point is on its view's screen, on whole pixels, and hides it
/// when the point is out of the view, or its zone has gone.
fn place_plane_labels(
    mut commands: Commands,
    views: Query<(&Camera, &GlobalTransform), With<PlayerView>>,
    zones: Query<&ExtractionZone>,
    mut labels: Query<(Entity, &PlaneLabel, &UiTargetCamera, &mut Node)>,
) {
    for (entity, label, target, mut node) in &mut labels {
        let Ok((camera, camera_transform)) = views.get(target.entity()) else {
            commands.entity(entity).despawn();
            continue;
        };
        let (point, offset) = match label.0 {
            Named::Cell(cell) => (Vec2::new(cell.min().x, cell.max().y), CELL_LABEL_INSET),
            Named::Zone(zone) => {
                let Ok(zone) = zones.get(zone) else {
                    commands.entity(entity).despawn();
                    continue;
                };
                // Centred on its middle: half the font's line height up.
                (zone.centre(), Vec2::new(0.0, -ui::TEXT_SIZE * 0.5))
            }
        };
        let screen = camera.logical_viewport_rect().and_then(|viewport| {
            let screen = camera
                .world_to_viewport(camera_transform, point.extend(GRID_Z))
                .ok()?;
            viewport
                .inflate(VIEW_MARGIN)
                .contains(screen)
                .then(|| (screen - viewport.min + offset).round())
        });
        match screen {
            Some(screen) => {
                node.display = Display::Flex;
                node.left = px(screen.x);
                node.top = px(screen.y);
            }
            None => node.display = Display::None,
        }
    }
}
