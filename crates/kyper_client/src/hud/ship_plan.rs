//! Plans of ships in the HUD, bow to the right: every module as a box, the parts that can
//! break ([`ShipStats::breakable_parts`]) filled by their condition. The own ship's is in the
//! strip; the ship the player aims at gets one in the view's top right corner, so that where
//! to hit it is a choice. That one shows only what the ship itself shows (sparks, smoke,
//! burnt parts): nothing of the shield or the main parts.

use bevy::prelude::*;
use kyper_sim::fitting::Module;
use kyper_sim::prelude::*;

use super::{EDGE_INSET, viewed_ship};
use crate::GameState;
use crate::camera::PlayerView;
use crate::render::LocalSight;
use crate::ui::{self, UiFont, colors};

/// The box (logical px) a plan fits in.
const PLAN_SIZE: Vec2 = Vec2::new(54.0, 30.0);
/// At most this many logical px per metre, so a small ship is drawn smaller than a big one.
const MAX_SCALE: f32 = 9.0;
/// How thick (logical px) a pair of jets is drawn along the flanks of its module.
const JETS_THICKNESS: f32 = 3.0;

/// The ship aimed at lies within this far (m) of the turret's line, up to this far off.
const AIM_WIDTH: f32 = 4.0;
const AIM_RANGE: f32 = 60.0;
/// The last ship aimed at stays shown this long (s).
const TARGET_KEPT_SECS: f32 = 1.5;

pub(super) fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (pick_targets, draw_plans, color_plans)
            .chain()
            .run_if(in_state(GameState::Match)),
    );
}

/// Whose plan a node shows.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq)]
enum ShipPlan {
    /// The view's own ship.
    Own,
    /// The one its player aims at.
    Target,
}

/// The ship and the layout a [`ShipPlan`]'s boxes were drawn for.
#[derive(Component)]
struct DrawnPlan {
    ship: Entity,
    modules: Vec<PlacedModule>,
}

/// A box of a plan that shows this part's condition.
#[derive(Component)]
struct PlanPart(usize);

/// A view's panel for the ship aimed at.
#[derive(Component, Default)]
struct TargetPanel {
    target: Option<AimedAt>,
}

#[derive(Clone, Copy)]
struct AimedAt {
    ship: Entity,
    /// When (elapsed s) it was last aimed at.
    at_secs: f32,
}

/// The own ship's plan, for the strip.
pub(super) fn spawn_own_plan(commands: &mut Commands) -> Entity {
    spawn_plan(commands, ShipPlan::Own)
}

fn spawn_plan(commands: &mut Commands, plan: ShipPlan) -> Entity {
    commands
        .spawn((
            plan,
            Node {
                width: px(PLAN_SIZE.x),
                height: px(PLAN_SIZE.y),
                flex_shrink: 0.0,
                ..default()
            },
        ))
        .id()
}

pub(super) fn spawn_target_panel(commands: &mut Commands, font: &UiFont, camera: Entity) {
    let label = commands
        .spawn(font.text("TARGET", ui::TEXT_SIZE, colors::HUD_LINE))
        .id();
    let plan = spawn_plan(commands, ShipPlan::Target);
    commands
        .spawn((
            DespawnOnExit(GameState::Match),
            UiTargetCamera(camera),
            TargetPanel::default(),
            Node {
                display: Display::None,
                position_type: PositionType::Absolute,
                top: px(EDGE_INSET),
                right: px(EDGE_INSET),
                flex_direction: FlexDirection::Column,
                align_items: AlignItems::Center,
                row_gap: px(4),
                padding: UiRect::axes(px(8), px(5)),
                border: UiRect::all(px(1)),
                ..default()
            },
            BackgroundColor(colors::HUD_BACKGROUND),
            BorderColor::all(colors::HUD_LINE),
        ))
        .add_children(&[label, plan]);
}

/// How far off its line a shot from `from` along `aim` (a unit vector) passes `target`, if it
/// lies ahead in range.
fn off_aim(from: Vec2, aim: Vec2, target: Vec2) -> Option<f32> {
    let offset = target - from;
    let ahead = aim.dot(offset);
    let aside = aim.perp_dot(offset).abs();
    (ahead > 0.0 && ahead < AIM_RANGE && aside < AIM_WIDTH).then_some(aside)
}

/// Shows each view the ship its player aims at, among those the view draws.
fn pick_targets(
    time: Res<Time>,
    views: Query<&PlayerView>,
    sight: LocalSight,
    turrets: Query<&Turret, Without<ShipInactive>>,
    ships: Query<(Entity, &Transform), (With<Ship>, Without<ShipInactive>)>,
    mut panels: Query<(&mut TargetPanel, &mut Node, &UiTargetCamera)>,
) {
    let now = time.elapsed_secs();
    for (mut panel, mut node, camera) in &mut panels {
        let Ok(view) = views.get(camera.entity()) else {
            continue;
        };
        let aimed_at = turrets
            .get(view.ship)
            .ok()
            .zip(ships.get(view.ship).ok())
            .and_then(|(turret, (_, own))| {
                ships
                    .iter()
                    .filter(|&(ship, _)| ship != view.ship && sight.draws(view, ship))
                    .filter_map(|(ship, transform)| {
                        let from = own.translation.truncate();
                        let at = transform.translation.truncate();
                        Some((ship, off_aim(from, turret.direction(), at)?))
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
            });
        if let Some((ship, _)) = aimed_at {
            panel.target = Some(AimedAt { ship, at_secs: now });
        } else if panel.target.is_some_and(|target| {
            now - target.at_secs > TARGET_KEPT_SECS
                || !ships.contains(target.ship)
                || !sight.draws(view, target.ship)
        }) {
            panel.target = None;
        }
        super::set_display(
            &mut node,
            if panel.target.is_some() {
                Display::Flex
            } else {
                Display::None
            },
        );
    }
}

/// A ship-local rectangle (bow towards `+Y`) on the plan, bow to the right.
fn on_plan(centre: Vec2, size: Vec2, bounds: Rect, scale: f32) -> Rect {
    let centre = centre - bounds.center();
    // The ship's left flank (`-X`) comes out on top.
    let at = PLAN_SIZE / 2.0 + Vec2::new(centre.y, centre.x) * scale;
    Rect::from_center_size(at, Vec2::new(size.y, size.x) * scale)
}

/// Draws a plan's boxes whenever it shows another ship, or that ship another layout.
fn draw_plans(
    views: Query<&PlayerView>,
    panels: Query<&TargetPanel>,
    ships: Query<&ShipStats, With<Ship>>,
    plans: Query<(
        Entity,
        &ShipPlan,
        &ComputedUiTargetCamera,
        &ChildOf,
        Option<&DrawnPlan>,
    )>,
    mut commands: Commands,
) {
    for (node, plan, camera, child_of, drawn) in &plans {
        let ship = match plan {
            ShipPlan::Own => viewed_ship(&views, camera),
            ShipPlan::Target => panels
                .get(child_of.parent())
                .ok()
                .and_then(|panel| panel.target)
                .map(|target| target.ship),
        };
        let Some((ship, stats)) = ship.and_then(|ship| Some((ship, ships.get(ship).ok()?))) else {
            continue;
        };
        if drawn.is_some_and(|drawn| drawn.ship == ship && drawn.modules == stats.modules) {
            continue;
        }
        let bounds = stats.bounds();
        let fit = PLAN_SIZE / Vec2::new(bounds.height(), bounds.width());
        let scale = fit.min_element().min(MAX_SCALE);
        let mut boxes: Vec<(Rect, Option<usize>)> = stats
            .modules
            .iter()
            .map(|placed| {
                (
                    on_plan(placed.centre, placed.size, bounds, scale),
                    stats.breakable_part_at(placed.module, placed.centre),
                )
            })
            .collect();
        for mount in &stats.jet_mounts {
            let part = stats.breakable_part_at(Module::Jets(mount.jets), mount.centre);
            let Some(size) = part.map(|part| stats.breakable_parts[part].size) else {
                continue;
            };
            let host = on_plan(mount.centre, size, bounds, scale);
            for flank in [host.min.y, host.max.y] {
                boxes.push((
                    Rect::from_center_size(
                        Vec2::new(host.center().x, flank),
                        Vec2::new(host.width() * 0.7, JETS_THICKNESS),
                    ),
                    part,
                ));
            }
        }
        commands
            .entity(node)
            .despawn_children()
            .insert(DrawnPlan {
                ship,
                modules: stats.modules.clone(),
            })
            .with_children(|parent| {
                for (area, part) in boxes {
                    let mut plan_box = parent.spawn((
                        Node {
                            position_type: PositionType::Absolute,
                            left: px(area.min.x),
                            top: px(area.min.y),
                            width: px(area.width()),
                            height: px(area.height()),
                            border: UiRect::all(px(1)),
                            ..default()
                        },
                        BackgroundColor(Color::NONE),
                        BorderColor::all(colors::HUD_LINE),
                    ));
                    if let Some(part) = part {
                        plan_box.insert(PlanPart(part));
                    }
                }
            });
    }
}

/// The fill and the outline of a part in this `condition`.
fn part_colors(condition: &Health) -> (Color, Color) {
    if condition.is_gone() {
        (Color::NONE, colors::BROKEN_PART)
    } else if condition.damage() > 0.0 {
        let alpha = 0.3 + 0.7 * (1.0 - condition.fraction());
        (colors::DAMAGED_PART.with_alpha(alpha), colors::DAMAGED_PART)
    } else {
        (colors::WHOLE_PART, colors::HUD_TEXT)
    }
}

fn color_plans(
    plans: Query<&DrawnPlan>,
    ships: Query<&PartConditions>,
    mut boxes: Query<(&PlanPart, &ChildOf, &mut BackgroundColor, &mut BorderColor)>,
) {
    for (part, child_of, mut fill, mut outline) in &mut boxes {
        let Some(condition) = plans
            .get(child_of.parent())
            .ok()
            .and_then(|plan| ships.get(plan.ship).ok())
            .and_then(|conditions| conditions.get(part.0))
        else {
            continue;
        };
        let (fill_now, outline_now) = part_colors(condition);
        fill.set_if_neq(BackgroundColor(fill_now));
        outline.set_if_neq(BorderColor::all(outline_now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plans_lie_with_the_bow_to_the_right_and_the_left_flank_on_top() {
        let bounds = Rect::from_center_size(Vec2::new(0.0, 1.0), Vec2::new(2.0, 6.0));
        let bow = on_plan(Vec2::new(0.0, 3.5), Vec2::splat(1.0), bounds, 5.0);
        let left = on_plan(Vec2::new(-0.5, 1.0), Vec2::splat(1.0), bounds, 5.0);
        assert!(bow.center().x > PLAN_SIZE.x / 2.0);
        assert!(left.center().y < PLAN_SIZE.y / 2.0);
    }

    #[test]
    fn only_ships_ahead_along_the_aim_are_aimed_at() {
        let off = |target: Vec2| off_aim(Vec2::ZERO, Vec2::Y, target);
        assert_eq!(off(Vec2::new(1.0, 20.0)), Some(1.0));
        assert_eq!(off(Vec2::new(0.0, -20.0)), None);
        assert_eq!(off(Vec2::new(9.0, 20.0)), None);
        assert_eq!(off(Vec2::new(0.0, 90.0)), None);
    }
}
