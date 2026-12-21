//! The Guards on the client (`docs/PLAN.md` §9.4).
//!
//! - **Look:** a GuardShip is no box of modules but one smooth, symmetric hull over the
//!   same footprint, near-black, with cold white running lights and one accent colour
//!   ([`GUARD_ACCENT`]) along its spine. The accent shows the ship's part in its squad: dim
//!   in formation, steady in a fight, and the flanker's blinks bright as it breaks off
//!   (`audio` plays a signal with it), so a player sees "one is going round".
//! - **HUD:** the match bar shows the alert stage and when the next one starts; a stage
//!   change and every squad warping in are notices ([`HudNotice`]), and `render` points an
//!   arrow at the view's edge to where the squad came in for as long as the notice shows.
//!   Kept apart from `hud` so its layout can be restyled freely.

use bevy::prelude::*;
use kyper_sim::guards::GUARD_ARRIVAL_TICKS;
use kyper_sim::{TICK_HZ, prelude::*};

use crate::GameState;
use crate::camera::PlayerView;
use crate::hud::{HudNotice, MatchBar, QUIET, column_rule};
use crate::lighting::{Finish, SceneBuffers, SceneMaterial, SightFog, scene_material};
use crate::ship_model::{ShipModelPart, prism};
use crate::ui::{self, UiFont};

/// The Guards' one accent colour: signals, the flanker, the HUD's alert. An ice violet,
/// apart from the players' cyan and red-orange and the shield's blue.
pub const GUARD_ACCENT: Color = Color::srgb(0.5, 0.45, 1.0);
/// Their running lights and engine flames: cold white.
pub const GUARD_LIGHT: Color = Color::srgb(0.85, 0.92, 1.0);

/// How brightly the accent glows, by role; the flanker's blinks between its two levels.
const ACCENT_FORMATION: f32 = 1.2;
const ACCENT_ENGAGED: f32 = 3.0;
const ACCENT_FLANKER: [f32; 2] = [2.0, 14.0];
const FLANKER_BLINK_HZ: f32 = 3.0;
const RUNNING_LIGHT_BRIGHTNESS: f32 = 6.0;

pub fn plugin(app: &mut App) {
    app.init_resource::<GuardModelAssets>()
        .add_observer(add_alert_cell)
        .add_systems(
            Update,
            (
                show_guard_roles,
                show_alert,
                notice_alert_changes,
                notice_arrivals,
            )
                .run_if(in_state(GameState::Match)),
        );
}

/// Materials the GuardShip models share; each ship has its own accent copy.
#[derive(Resource)]
pub struct GuardModelAssets {
    hull: Handle<SceneMaterial>,
    spine: Handle<SceneMaterial>,
    running_light: Handle<SceneMaterial>,
    accent: Handle<SceneMaterial>,
}

impl FromWorld for GuardModelAssets {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        let mut lit = |finish: Finish, base_color: Color, emissive: LinearRgba| {
            let base = finish.apply(StandardMaterial {
                base_color,
                emissive,
                ..default()
            });
            materials.add(scene_material(&scene_buffers, base, SightFog::Fogged))
        };
        Self {
            // Near-black and glossy, so the lights and the star's sheen draw its shape.
            hull: lit(
                Finish::PAINT,
                Color::srgb(0.07, 0.075, 0.09),
                LinearRgba::BLACK,
            ),
            spine: lit(
                Finish::HULL,
                Color::srgb(0.09, 0.095, 0.11),
                LinearRgba::BLACK,
            ),
            running_light: lit(
                Finish::PAINT,
                Color::BLACK,
                GUARD_LIGHT.to_linear() * RUNNING_LIGHT_BRIGHTNESS,
            ),
            accent: lit(
                Finish::PAINT,
                Color::BLACK,
                GUARD_ACCENT.to_linear() * ACCENT_FORMATION,
            ),
        }
    }
}

/// The ship's own accent material, which [`show_guard_roles`] brightens.
#[derive(Component)]
struct GuardAccent(Handle<SceneMaterial>);

/// How tall (m) the hull and the spine on it stand.
const HULL_HEIGHT: f32 = 0.2;
const SPINE_HEIGHT: f32 = 0.3;
const LIGHT_SIZE: f32 = 0.09;

/// Puts a GuardShip's model on `entity` as children: an arrowhead hull with swept wings
/// over the footprint of its modules, a raised spine, running lights at the wingtips and
/// the tail, and an accent strip along the spine.
pub fn insert_guard_model(
    entity: &mut EntityCommands,
    stats: &ShipStats,
    modules: &ModuleConfig,
    assets: &GuardModelAssets,
    materials: &mut Assets<SceneMaterial>,
    meshes: &mut Assets<Mesh>,
) {
    let (min, max) = stats
        .modules
        .iter()
        .flat_map(|placed| placed.outline(modules))
        .fold(
            (Vec2::splat(f32::MAX), Vec2::splat(f32::MIN)),
            |(min, max), corner| (min.min(corner), max.max(corner)),
        );
    if min.x > max.x {
        return;
    }
    let half_width = (max.x - min.x) / 2.0;
    let centre_x = (max.x + min.x) / 2.0;
    let length = max.y - min.y;
    let at =
        |across: f32, along: f32| Vec2::new(centre_x + across * half_width, min.y + along * length);
    // Counter-clockwise, from the nose.
    let hull = [
        at(0.0, 1.0),
        at(-0.42, 0.62),
        at(-1.0, 0.12),
        at(-0.86, 0.0),
        at(-0.32, 0.1),
        at(0.0, 0.04),
        at(0.32, 0.1),
        at(0.86, 0.0),
        at(1.0, 0.12),
        at(0.42, 0.62),
    ];
    let spine = [
        at(0.0, 0.86),
        at(-0.2, 0.5),
        at(-0.16, 0.14),
        at(0.16, 0.14),
        at(0.2, 0.5),
    ];
    let accent = materials
        .get(&assets.accent)
        .cloned()
        .map(|material| materials.add(material))
        .unwrap_or_else(|| assets.accent.clone());
    entity.insert((Visibility::default(), GuardAccent(accent.clone())));
    entity.with_child((
        ShipModelPart,
        Mesh3d(meshes.add(prism(&hull, HULL_HEIGHT))),
        MeshMaterial3d(assets.hull.clone()),
        Transform::default(),
    ));
    entity.with_child((
        ShipModelPart,
        Mesh3d(meshes.add(prism(&spine, SPINE_HEIGHT))),
        MeshMaterial3d(assets.spine.clone()),
        Transform::default(),
    ));
    let light = meshes.add(Cuboid::from_length(LIGHT_SIZE));
    for spot in [at(-0.97, 0.1), at(0.97, 0.1), at(0.0, 0.06)] {
        entity.with_child((
            ShipModelPart,
            Mesh3d(light.clone()),
            MeshMaterial3d(assets.running_light.clone()),
            Transform::from_translation(spot.extend(HULL_HEIGHT)),
        ));
    }
    // Along the spine, clear of the turret in the middle; and a mark on each shoulder.
    let strip = meshes.add(Cuboid::new(0.07, length * 0.16, 0.02));
    for along in [0.74, 0.24] {
        entity.with_child((
            ShipModelPart,
            Mesh3d(strip.clone()),
            MeshMaterial3d(accent.clone()),
            Transform::from_translation(at(0.0, along).extend(SPINE_HEIGHT + 0.01)),
        ));
    }
    let mark = meshes.add(Cuboid::new(0.18, 0.05, 0.02));
    for side in [-1.0, 1.0] {
        entity.with_child((
            ShipModelPart,
            Mesh3d(mark.clone()),
            MeshMaterial3d(accent.clone()),
            Transform::from_translation(at(side * 0.5, 0.5).extend(HULL_HEIGHT + 0.01))
                .with_rotation(Quat::from_rotation_z(side * -0.9)),
        ));
    }
}

/// The accent glows with the ship's role; the flanker's blinks.
fn show_guard_roles(
    time: Res<Time>,
    guards: Query<(&GuardShip, &GuardAccent, Option<&ShipInactive>)>,
    mut materials: ResMut<Assets<SceneMaterial>>,
) {
    let blink = (time.elapsed_secs() * FLANKER_BLINK_HZ).fract() < 0.5;
    for (guard, accent, inactive) in &guards {
        let brightness = match (guard.role, inactive) {
            (_, Some(_)) => 0.0,
            (GuardRole::Formation | GuardRole::Searching, None) => ACCENT_FORMATION,
            (GuardRole::Anchor | GuardRole::Cutter, None) => ACCENT_ENGAGED,
            (GuardRole::Flanker, None) => ACCENT_FLANKER[blink as usize],
        };
        let emissive = GUARD_ACCENT.to_linear() * brightness;
        if let Some(material) = materials.get(&accent.0)
            && material.base.emissive != emissive
            && let Some(mut material) = materials.get_mut(&accent.0)
        {
            material.base.emissive = emissive;
        }
    }
}

/// The match bar's cell with the alert stage and when the next one starts.
#[derive(Component)]
struct AlertCell;

fn add_alert_cell(trigger: On<Add<MatchBar>>, font: Res<UiFont>, mut commands: Commands) {
    let rule = commands.spawn(column_rule()).id();
    let text = commands
        .spawn((AlertCell, font.text("", ui::TEXT, QUIET)))
        .id();
    commands.entity(trigger.entity).add_children(&[rule, text]);
}

fn show_alert(
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    running: Option<Res<RunningMatch>>,
    mut cells: Query<(&mut Text, &mut TextColor), With<AlertCell>>,
) {
    let Some(running) = running else {
        return;
    };
    let (text, color) = match running.guard_alert(&config, tick.0) {
        None => ("GUARDS OFF".to_string(), QUIET),
        Some(stage) => {
            let text = match running.next_guard_alert(&config, tick.0) {
                Some(next) => {
                    let secs = next.tick.saturating_sub(tick.0) as f64 / TICK_HZ;
                    format!("{} T-{}", stage.label(), ui::clock(secs))
                }
                None => stage.label().to_string(),
            };
            let color = match stage {
                GuardAlert::Unaware | GuardAlert::Patrol => QUIET,
                GuardAlert::Search | GuardAlert::Lockdown => GUARD_ACCENT,
            };
            (text, color)
        }
    };
    for (mut shown, mut shown_color) in &mut cells {
        if shown.0 != text {
            shown.0.clone_from(&text);
        }
        shown_color.set_if_neq(TextColor(color));
    }
}

/// A notice in every view when the alert rises.
fn notice_alert_changes(
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    running: Option<Res<RunningMatch>>,
    views: Query<&PlayerView>,
    mut last: Local<Option<GuardAlert>>,
    mut notices: MessageWriter<HudNotice>,
) {
    let stage = running.and_then(|running| running.guard_alert(&config, tick.0));
    let before = std::mem::replace(&mut *last, stage);
    let (Some(before), Some(stage)) = (before, stage) else {
        return;
    };
    if stage <= before {
        return;
    }
    let text = match stage {
        GuardAlert::Unaware => return,
        GuardAlert::Patrol => "GUARD PATROLS INBOUND",
        GuardAlert::Search => "GUARD ALERT: SEARCH",
        GuardAlert::Lockdown => "GUARD ALERT: LOCKDOWN",
    };
    for view in &views {
        notices.write(HudNotice {
            ship: view.ship,
            text: text.to_string(),
            color: GUARD_ACCENT,
        });
    }
}

/// A notice in every view where a squad warped in, as seen from its ship.
fn notice_arrivals(
    tick: Res<SimTick>,
    arrivals: Query<(&GuardArrival, &Transform), Added<GuardArrival>>,
    views: Query<&PlayerView>,
    ships: Query<&Transform>,
    mut notices: MessageWriter<HudNotice>,
) {
    for (arrival, transform) in &arrivals {
        // One that came in long ago (seen on joining) is no news.
        if tick.0.saturating_sub(arrival.tick) > GUARD_ARRIVAL_TICKS / 2 {
            continue;
        }
        let at = transform.translation.truncate();
        info!(
            "Guards: {} warped in at ({:.0}, {:.0}), heading {:?}",
            arrival.ships.len(),
            at.x,
            at.y,
            arrival.inward
        );
        for view in &views {
            let Ok(ship) = ships.get(view.ship) else {
                continue;
            };
            let offset = at - ship.translation.truncate();
            notices.write(HudNotice {
                ship: view.ship,
                text: format!(
                    "{} GUARDS WARPED IN / {} {:.0} M",
                    arrival.ships.len(),
                    compass(offset),
                    offset.length()
                ),
                color: GUARD_ACCENT,
            });
        }
    }
}

/// The compass point of `offset`, up the screen being north.
fn compass(offset: Vec2) -> &'static str {
    const POINTS: [&str; 8] = ["N", "NW", "W", "SW", "S", "SE", "E", "NE"];
    let turns = Vec2::Y.angle_to(offset) / std::f32::consts::TAU;
    let index = (turns * 8.0).round().rem_euclid(8.0) as usize;
    POINTS[index % 8]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compass_points_go_round_from_north() {
        assert_eq!(compass(Vec2::Y), "N");
        assert_eq!(compass(Vec2::X), "E");
        assert_eq!(compass(Vec2::new(1.0, 1.0)), "NE");
        assert_eq!(compass(Vec2::NEG_X), "W");
        assert_eq!(compass(Vec2::new(-1.0, -1.0)), "SW");
    }
}
