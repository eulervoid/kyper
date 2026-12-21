//! The Guards on the client (`docs/PLAN.md` §9.4).
//!
//! - **Look:** a GuardShip is no box of modules but one smooth, symmetric hull over the
//!   same footprint, near-black, with cold white running lights and one accent colour
//!   ([`GUARD_ACCENT`]) along its spine. The accent shows the ship's part in its squad: dim
//!   in formation, steady in a fight, and the flanker's blinks bright as it breaks off
//!   (`audio` plays a signal with it), so a player sees "one is going round".
//! - **GuardProbes:** a squat dark hexagonal buoy with three vanes, an accent ring and a
//!   cold white light, in the same style. Each scan sends a ring out to where it reaches,
//!   and a faint ring marks that reach for as long as the view sees the probe. When it
//!   finds a ship, the ring and the accent flash; when it finds the view's own ship, a
//!   notice says so and `audio` plays a deep chirp ([`GuardProbeFoundShip`]).
//! - **HUD:** the match bar shows the alert stage and when the next one starts; a stage
//!   change and every squad warping in are notices ([`HudNotice`]), and `render` points an
//!   arrow at the view's edge to where the squad came in for as long as the notice shows.
//!   Kept apart from `hud` so its layout can be restyled freely.

use std::f32::consts::{FRAC_PI_2, TAU};

use avian2d::prelude::*;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use kyper_sim::guards::GUARD_ARRIVAL_TICKS;
use kyper_sim::slice::CrossSection;
use kyper_sim::{TICK_HZ, prelude::*};

use crate::GameState;
use crate::camera::PlayerView;
use crate::hud::{HudNotice, MatchBar, QUIET, column_rule};
use crate::lighting::{Finish, SceneBuffers, SceneMaterial, SightFog, scene_material};
use crate::render::{BEAM_Z, LocalSight, SightGizmos};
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

/// A GuardProbe's accent: dim while it only scans, bright for a moment when it finds a
/// ship.
const PROBE_ACCENT_SCANNING: f32 = 2.0;
const PROBE_ACCENT_FOUND: f32 = 16.0;
/// How long (s) a probe's find shows: the flash, and the brighter ring.
const PROBE_FOUND_SECS: f32 = 0.6;
/// How long (s) the ring of a scan takes to reach the scan's range, and how bright it
/// starts; the faint ring that marks the range.
const PROBE_PULSE_SECS: f32 = 1.0;
const PROBE_PULSE_ALPHA: f32 = 0.35;
const PROBE_RANGE_ALPHA: f32 = 0.07;
/// A ship found again within this long (s) of its last find isn't news.
const PROBE_FIND_NEWS_SECS: f32 = 4.0;

pub fn plugin(app: &mut App) {
    app.init_resource::<GuardModelAssets>()
        .add_message::<GuardProbeFoundShip>()
        .add_observer(add_alert_cell)
        .add_observer(add_guard_probe_model)
        .add_systems(
            Update,
            (
                show_guard_roles,
                show_alert,
                notice_alert_changes,
                notice_arrivals,
                (notice_probe_finds, show_probe_finds),
                draw_probe_scans::<0>,
                draw_probe_scans::<1>,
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

/// A GuardProbe's own accent material, which [`show_probe_finds`] flashes.
#[derive(Component)]
struct GuardProbeAccent(Handle<SceneMaterial>);

/// A GuardProbe as children of `add.entity`: a squat dark hexagonal buoy with a raised
/// cap, three vanes, an accent ring and a cold white light on top.
fn add_guard_probe_model(
    add: On<Add<GuardProbe>>,
    config: Res<GuardConfig>,
    assets: Res<GuardModelAssets>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    let radius = config.probe_radius;
    let upright = Quat::from_rotation_x(FRAC_PI_2);
    let accent = materials
        .get(&assets.accent)
        .cloned()
        .map(|mut material| {
            material.base.emissive = GUARD_ACCENT.to_linear() * PROBE_ACCENT_SCANNING;
            materials.add(material)
        })
        .unwrap_or_else(|| assets.accent.clone());
    let body = meshes.add(
        Cylinder::new(radius, radius * 0.7)
            .mesh()
            .resolution(6)
            .build()
            .rotated_by(upright),
    );
    let cap = meshes.add(
        Cylinder::new(radius * 0.55, radius * 1.3)
            .mesh()
            .resolution(6)
            .build()
            .rotated_by(upright),
    );
    let ring = meshes.add(Torus::new(radius * 0.72, radius * 0.86).mesh().build());
    let vane = meshes.add(Cuboid::new(radius * 0.9, radius * 0.14, radius * 0.18));
    let light = meshes.add(Cuboid::from_length(LIGHT_SIZE * 1.4));
    let mut entity = commands.entity(add.entity);
    entity.insert((Visibility::default(), GuardProbeAccent(accent.clone())));
    entity.with_child((
        Mesh3d(body),
        MeshMaterial3d(assets.hull.clone()),
        Transform::default(),
    ));
    entity.with_child((
        Mesh3d(cap),
        MeshMaterial3d(assets.spine.clone()),
        Transform::default(),
    ));
    entity.with_child((
        Mesh3d(ring),
        MeshMaterial3d(accent),
        Transform::from_xyz(0.0, 0.0, radius * 0.36).with_rotation(upright),
    ));
    for index in 0..3 {
        let angle = index as f32 * TAU / 3.0 + FRAC_PI_2;
        let out = Vec2::from_angle(angle) * radius * 1.2;
        entity.with_child((
            Mesh3d(vane.clone()),
            MeshMaterial3d(assets.hull.clone()),
            Transform::from_translation(out.extend(0.0))
                .with_rotation(Quat::from_rotation_z(angle)),
        ));
    }
    entity.with_child((
        Mesh3d(light),
        MeshMaterial3d(assets.running_light.clone()),
        Transform::from_xyz(0.0, 0.0, radius * 0.7),
    ));
}

/// Seconds since `probe` last found a ship, if it has.
fn secs_since_find(probe: &GuardProbe, tick: u64) -> Option<f32> {
    probe
        .found_tick
        .map(|found| tick.saturating_sub(found) as f32 / TICK_HZ as f32)
}

/// A probe's accent flashes when its scan finds a ship.
fn show_probe_finds(
    tick: Res<SimTick>,
    probes: Query<(&GuardProbe, &GuardProbeAccent)>,
    mut materials: ResMut<Assets<SceneMaterial>>,
) {
    for (probe, accent) in &probes {
        let brightness = match secs_since_find(probe, tick.0) {
            Some(secs) if secs < PROBE_FOUND_SECS => {
                let fade = 1.0 - secs / PROBE_FOUND_SECS;
                PROBE_ACCENT_SCANNING + (PROBE_ACCENT_FOUND - PROBE_ACCENT_SCANNING) * fade
            }
            Some(_) | None => PROBE_ACCENT_SCANNING,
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

/// Each scan of a probe the view sees sends a ring out to where it reaches, brighter when
/// it finds a ship, and a faint ring marks that reach.
fn draw_probe_scans<const VIEW: usize>(
    mut gizmos: Gizmos<SightGizmos<VIEW>>,
    sight: LocalSight,
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    views: Query<&PlayerView>,
    probes: Query<(Entity, &GuardProbe, &Transform)>,
) {
    let Some(view) = views.iter().find(|view| view.index == VIEW) else {
        return;
    };
    let interval = config.probe_scan_interval_ticks.max(1) as u64;
    for (entity, probe, transform) in &probes {
        let clarity = sight.clarity(view, entity);
        if clarity <= 0.0 {
            continue;
        }
        let centre = Isometry3d::from_translation(transform.translation.truncate().extend(BEAM_Z));
        gizmos
            .circle(
                centre,
                config.probe_scan_range,
                GUARD_ACCENT.with_alpha(PROBE_RANGE_ALPHA * clarity),
            )
            .resolution(96);
        let since_scan = tick.0.saturating_sub(probe.dropped_tick) % interval;
        let along = since_scan as f32 / TICK_HZ as f32 / PROBE_PULSE_SECS;
        if along >= 1.0 {
            continue;
        }
        // Eases out, fading as it goes.
        let reach = 1.0 - (1.0 - along) * (1.0 - along);
        let found = secs_since_find(probe, tick.0).is_some_and(|secs| secs < PROBE_PULSE_SECS);
        let strength = if found { 2.5 } else { 1.0 };
        gizmos
            .circle(
                centre,
                (config.probe_scan_range * reach).max(config.probe_radius),
                GUARD_ACCENT.with_alpha(PROBE_PULSE_ALPHA * strength * (1.0 - along) * clarity),
            )
            .resolution(96);
    }
}

/// A probe's scan found a view's own ship: anew, not again within
/// [`PROBE_FIND_NEWS_SECS`]. `audio` plays a deep chirp at the probe.
#[derive(Message, Debug, Clone, Copy)]
pub struct GuardProbeFoundShip {
    pub ship: Entity,
    pub probe_position: Vec2,
}

/// When a probe finds a ship, the views whose ship it could have found (within its range,
/// no rock in between, the same test as the sim's) are told.
#[allow(clippy::too_many_arguments)]
fn notice_probe_finds(
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    spatial: SpatialQuery,
    sections: Query<(), With<CrossSection>>,
    probes: Query<(Entity, &GuardProbe, &Position), Changed<GuardProbe>>,
    views: Query<&PlayerView>,
    ships: Query<&Position, (With<Ship>, Without<ShipInactive>)>,
    mut last_found: Local<HashMap<Entity, u64>>,
    mut found: MessageWriter<GuardProbeFoundShip>,
    mut notices: MessageWriter<HudNotice>,
) {
    let news_ticks = (PROBE_FIND_NEWS_SECS * TICK_HZ as f32) as u64;
    for (probe, guard_probe, here) in &probes {
        // Only a fresh find: not an old one seen on joining.
        if !secs_since_find(guard_probe, tick.0).is_some_and(|secs| secs < PROBE_FOUND_SECS) {
            continue;
        }
        let Some(found_tick) = guard_probe.found_tick else {
            continue;
        };
        for view in &views {
            let Ok(ship) = ships.get(view.ship) else {
                continue;
            };
            if ship.0.distance(here.0) > config.probe_scan_range {
                continue;
            }
            let filter = SpatialQueryFilter::from_excluded_entities([probe, view.ship]);
            if kyper_sim::light::blocked_by_cross_section(
                &spatial, &sections, here.0, ship.0, &filter,
            ) {
                continue;
            }
            let before = last_found.insert(view.ship, found_tick);
            if before.is_some_and(|before| found_tick.saturating_sub(before) < news_ticks) {
                continue;
            }
            found.write(GuardProbeFoundShip {
                ship: view.ship,
                probe_position: here.0,
            });
            notices.write(HudNotice {
                ship: view.ship,
                text: "GUARD PROBE FOUND YOU".to_string(),
                color: GUARD_ACCENT,
            });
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
