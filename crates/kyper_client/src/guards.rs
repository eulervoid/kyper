//! The Guards on the client (`docs/PLAN.md` §9.4).
//!
//! - **Look:** a GuardShip is no box of modules but one smooth, symmetric hull over the
//!   same footprint, near-black, with cold white running lights and one accent colour
//!   ([`GUARD_ACCENT`]) along its spine. The accent shows the ship's part in its squad: dim
//!   in formation, steady in a fight, and the flanker's blinks bright as it breaks off
//!   (`audio` plays a signal with it), so a player sees "one is going round".
//! - **Data cores:** one aboard glows through a slit on either flank of the GuardShip, in the
//!   colour of its class, small enough that only who looks closely knows which ship to hunt.
//! - **GuardProbes:** a squat dark hexagonal buoy with three vanes, an accent ring and a
//!   cold white light, in the same style. Each scan sends a ring out to where it reaches,
//!   and a faint ring marks that reach for as long as the view sees the probe. When it
//!   finds a ship, the ring and the accent flash; when it finds the view's own ship, a
//!   notice says so and `audio` plays a deep chirp ([`GuardProbeFoundShip`]).
//! - **Scouts:** a small dark kite in the same paint, with a cold white tail light and an
//!   accent lens. While a scout signals, the lens flashes, a ring of the accent spreads
//!   from it and it lights its surroundings with every pulse (`audio` beeps with them,
//!   rising as the signal nears its end), and the player it signals about gets a notice.
//! - **HUD:** the match bar shows the alert stage and when the next one starts; a stage
//!   change and every squad warping in are notices ([`HudNotice`]), and `render` points an
//!   arrow at the view's edge to where the squad came in for as long as the notice shows.
//!   Kept apart from `hud` so its layout can be restyled freely.

use std::f32::consts::FRAC_PI_2;

use avian2d::prelude::*;
use bevy::platform::collections::HashMap;
use bevy::prelude::*;
use kyper_sim::guards::GUARD_ARRIVAL_TICKS;
use kyper_sim::slice::CrossSection;
use kyper_sim::{TICK_HZ, prelude::*};

use crate::GameState;
use crate::camera::PlayerView;
use crate::hud::{HudNotice, MatchBar, column_rule};
use crate::lighting::{
    Finish, LightPool, ModelTexture, SceneBuffers, SceneMaterial, SightFog, model_scene_material,
};
use crate::models::{Model, Models, load_module_model};
use crate::render::{BEAM_Z, LocalSight, SightGizmos};
use crate::ship_model::ShipModelPart;
use crate::ui::{self, UiFont, colors};
use crate::units;

/// The Guards' one accent colour: signals, the flanker, the HUD's alert. An ice violet,
/// apart from every ship colour and the shield's blue.
pub const GUARD_ACCENT: Color = Color::srgb(0.5, 0.45, 1.0);
/// Their running lights and engine flames: cold white.
pub const GUARD_LIGHT: Color = Color::srgb(0.85, 0.92, 1.0);

/// How brightly the accent glows, by role; the flanker's blinks between its two levels.
const ACCENT_FORMATION: f32 = 1.2;
const ACCENT_ENGAGED: f32 = 3.0;
const ACCENT_FLANKER: [f32; 2] = [2.0, 14.0];
const FLANKER_BLINK_HZ: f32 = 3.0;
const RUNNING_LIGHT_BRIGHTNESS: f32 = 6.0;
/// The slits a data core aboard glows through: how brightly, their size (m), and where the
/// right one sits (m) from the middle of the footprint.
const CORE_LIGHT_BRIGHTNESS: f32 = 3.0;
const CORE_LIGHT_SIZE: Vec3 = Vec3::new(0.07, 0.42, 0.04);
const CORE_LIGHT_PLACE: Vec3 = Vec3::new(0.2, -0.76, 0.2);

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
/// How long (ticks) one pulse of a scout's signal lasts.
pub const SIGNAL_PULSE_TICKS: u64 = 16;
/// How brightly a scout's lens glows: roaming, shadowing a ship, and at a pulse's flash.
const SCOUT_LENS_ROAMING: f32 = 1.5;
const SCOUT_LENS_SHADOWING: f32 = 4.0;
const SCOUT_LENS_FLASH: f32 = 24.0;
/// How far (m) a pulse's ring spreads.
const SIGNAL_RING_RADIUS: f32 = 5.0;
/// The light a pulse casts round the scout, at its flash.
const SIGNAL_LIGHT: LightPool = LightPool {
    radius: 7.0,
    brightness: 0.9,
    color: LinearRgba::rgb(0.8, 0.7, 1.9),
};

pub fn plugin(app: &mut App) {
    app.init_resource::<GuardModelAssets>()
        .add_message::<GuardProbeFoundShip>()
        .add_observer(add_alert_cell)
        .add_observer(add_guard_probe_model)
        .add_observer(add_scout_visuals)
        .add_systems(
            Update,
            (
                (show_guard_roles, show_data_cores),
                (turn_scouts, show_scout_signals),
                notice_scout_signals,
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
    /// The GuardShips' hull; `None` if it failed to load.
    ship: Option<GuardShipModel>,
    /// White, for the hull's vertex colours and finishes: near-black and glossy, so the lights
    /// and the star's sheen draw its shape.
    hull: Handle<SceneMaterial>,
    running_light: Handle<SceneMaterial>,
    accent: Handle<SceneMaterial>,
    core_light: Handle<Mesh>,
    /// The light of a data core of each class.
    rare_core: Handle<SceneMaterial>,
    exotic_core: Handle<SceneMaterial>,
    legendary_core: Handle<SceneMaterial>,
}

/// `tools/cad/kyper_cad/hazards.py`'s `guard_ship`, uploaded.
struct GuardShipModel {
    body: Handle<Mesh>,
    accent: Option<Handle<Mesh>>,
    running_lights: Option<Handle<Mesh>>,
}

/// The footprint (m) the GuardShip is built to (`GUARD_HALF_WIDTH`, `GUARD_LENGTH`), centred
/// on it; placed, it is stretched over the ship's modules.
const GUARD_SHIP_SIZE: Vec2 = Vec2::new(1.5, 3.3);

impl FromWorld for GuardModelAssets {
    fn from_world(world: &mut World) -> Self {
        let ship = load_module_model(world.resource(), "guard_ship.glb");
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let ship = ship.map(|model| GuardShipModel {
            body: meshes.add(model.body),
            accent: model.team_paint.map(|mesh| meshes.add(mesh)),
            running_lights: model.glow.map(|mesh| meshes.add(mesh)),
        });
        let core_light = meshes.add(Cuboid::from_size(CORE_LIGHT_SIZE));
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let model_texture = world.resource::<ModelTexture>().clone();
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        let mut lit = |finish: Finish, base_color: Color, emissive: LinearRgba| {
            let base = finish.apply(StandardMaterial {
                base_color,
                emissive,
                ..default()
            });
            materials.add(model_scene_material(
                &scene_buffers,
                base,
                &model_texture,
                SightFog::Fogged,
            ))
        };
        let mut core = |class: Rarity| {
            let glow = colors::rarity(class).to_linear() * CORE_LIGHT_BRIGHTNESS;
            lit(Finish::PAINT, Color::BLACK, glow)
        };
        let [rare_core, exotic_core, legendary_core] =
            [Rarity::Rare, Rarity::Exotic, Rarity::Legendary].map(&mut core);
        Self {
            ship,
            core_light,
            rare_core,
            exotic_core,
            legendary_core,
            hull: lit(Finish::PAINT, Color::WHITE, LinearRgba::BLACK),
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

/// Puts a GuardShip's model on `entity` as children: a black interceptor stretched over the
/// footprint of its modules, with running lights at the wingtips and glowing accent strips.
pub fn insert_guard_model(
    entity: &mut EntityCommands,
    stats: &ShipStats,
    assets: &GuardModelAssets,
    materials: &mut Assets<SceneMaterial>,
) {
    let accent = materials
        .get(&assets.accent)
        .cloned()
        .map(|material| materials.add(material))
        .unwrap_or_else(|| assets.accent.clone());
    entity.insert((Visibility::default(), GuardAccent(accent.clone())));
    let Some(ship) = &assets.ship else {
        return;
    };
    let materials = [&assets.hull, &accent, &assets.running_light];
    insert_guard_parts(entity, stats, ship, materials);
}

/// The same hull for a GuardShip's derelict, all its lights out.
pub fn insert_derelict_guard_model(
    entity: &mut EntityCommands,
    stats: &ShipStats,
    assets: &GuardModelAssets,
) {
    entity.insert_if_new(Visibility::default());
    if let Some(ship) = &assets.ship {
        insert_guard_parts(entity, stats, ship, [&assets.hull; 3]);
    }
}

/// `ship`'s body, accent strips and running lights, in `materials`.
fn insert_guard_parts(
    entity: &mut EntityCommands,
    stats: &ShipStats,
    ship: &GuardShipModel,
    materials: [&Handle<SceneMaterial>; 3],
) {
    let footprint = stats.bounds();
    let transform = Transform::from_translation(footprint.center().extend(0.0))
        .with_scale((footprint.size() / GUARD_SHIP_SIZE).extend(1.0));
    let meshes = [
        Some(&ship.body),
        ship.accent.as_ref(),
        ship.running_lights.as_ref(),
    ];
    for (mesh, material) in meshes.into_iter().zip(materials) {
        if let Some(mesh) = mesh {
            entity.with_child((
                ShipModelPart,
                Mesh3d(mesh.clone()),
                MeshMaterial3d(material.clone()),
                transform,
            ));
        }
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

/// One of the slits on a GuardShip that the data core aboard glows through.
#[derive(Component)]
struct CoreLight(Rarity);

/// A GuardShip with a data core aboard shows it in the colour of its class, until it is
/// destroyed and the core is out of its hold.
fn show_data_cores(
    guards: Query<(Entity, &Hold, &ShipStats, Option<&Children>), With<GuardShip>>,
    lights: Query<&CoreLight>,
    assets: Res<GuardModelAssets>,
    mut commands: Commands,
) {
    for (guard, hold, stats, children) in &guards {
        let aboard = hold.valuables().iter().find_map(|kind| match kind {
            Valuable::DataCore(class) => Some(*class),
            Valuable::Relic => None,
        });
        let shown = || {
            let children = children.into_iter().flatten().copied();
            children.filter_map(|child| Some((child, lights.get(child).ok()?.0)))
        };
        if shown().next().map(|(_, class)| class) == aboard {
            continue;
        }
        for (light, _) in shown() {
            commands.entity(light).despawn();
        }
        let Some(class) = aboard else {
            continue;
        };
        let material = match class {
            // There is none.
            Rarity::Common => continue,
            Rarity::Rare => &assets.rare_core,
            Rarity::Exotic => &assets.exotic_core,
            Rarity::Legendary => &assets.legendary_core,
        };
        let footprint = stats.bounds();
        let scale = footprint.size() / GUARD_SHIP_SIZE;
        for side in [-1.0, 1.0] {
            let place = CORE_LIGHT_PLACE * Vec3::new(side * scale.x, scale.y, 1.0);
            commands.entity(guard).with_child((
                CoreLight(class),
                Mesh3d(assets.core_light.clone()),
                MeshMaterial3d(material.clone()),
                Transform::from_translation(footprint.center().extend(0.0) + place),
            ));
        }
    }
}

/// The side (m) of a scout's tail light.
const LIGHT_SIZE: f32 = 0.09;

/// A GuardProbe's own accent material, which [`show_probe_finds`] flashes.
#[derive(Component)]
struct GuardProbeAccent(Handle<SceneMaterial>);

/// A GuardProbe as a child of `add.entity`: a dark hexagonal buoy with three vanes, an
/// accent ring and a cold white light on top.
fn add_guard_probe_model(
    add: On<Add<GuardProbe>>,
    config: Res<GuardConfig>,
    assets: Res<GuardModelAssets>,
    models: Res<Models>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut commands: Commands,
) {
    let accent = materials
        .get(&assets.accent)
        .cloned()
        .map(|mut material| {
            material.base.emissive = GUARD_ACCENT.to_linear() * PROBE_ACCENT_SCANNING;
            materials.add(material)
        })
        .unwrap_or_else(|| assets.accent.clone());
    let mut entity = commands.entity(add.entity);
    entity.insert((Visibility::default(), GuardProbeAccent(accent.clone())));
    entity.with_children(|parent| {
        let mut buoy = parent.spawn(Transform::from_scale(Vec3::splat(config.probe_radius)));
        models.insert_visuals(Model::GuardProbe, &mut buoy, Some(&accent));
    });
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
        .spawn((AlertCell, font.text("", ui::TEXT_SIZE, colors::HUD_TEXT)))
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
        None => ("GUARDS OFF".to_string(), colors::HUD_TEXT),
        Some(stage) => {
            let text = match running.next_guard_alert(&config, tick.0) {
                Some(next) => {
                    let secs = next.tick.saturating_sub(tick.0) as f64 / TICK_HZ;
                    format!("{} T-{}", stage.label(), ui::clock(secs))
                }
                None => stage.label().to_string(),
            };
            let color = match stage {
                GuardAlert::Unaware | GuardAlert::Patrol => colors::HUD_TEXT,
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
    arrivals: Query<(&GuardArrival, &Position), Added<GuardArrival>>,
    views: Query<&PlayerView>,
    ships: Query<&Transform>,
    mut notices: MessageWriter<HudNotice>,
) {
    for (arrival, position) in &arrivals {
        // One that came in long ago (seen on joining) is no news.
        if tick.0.saturating_sub(arrival.tick) > GUARD_ARRIVAL_TICKS / 2 {
            continue;
        }
        let at = position.0;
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
                    "{} GUARDS WARPED IN / {} {}",
                    arrival.ships.len(),
                    compass(offset),
                    units::length(offset.length())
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

/// Where a scout's pulse is (0 at its flash, towards 1 as it fades), while it signals.
pub fn signal_pulse(scout: &GuardScout, tick: u64) -> Option<f32> {
    match *scout {
        GuardScout::Signalling { done_tick, .. } => {
            let left = done_tick.saturating_sub(tick);
            let into = (SIGNAL_PULSE_TICKS - left % SIGNAL_PULSE_TICKS) % SIGNAL_PULSE_TICKS;
            Some(into as f32 / SIGNAL_PULSE_TICKS as f32)
        }
        GuardScout::Roaming { .. }
        | GuardScout::Investigating { .. }
        | GuardScout::Shadowing { .. } => None,
    }
}

/// The parts of a scout's model that show what it does.
#[derive(Component)]
struct ScoutModel {
    /// Turns the hull to where the scout flies (its body doesn't steer by turning).
    frame: Entity,
    /// The lens and the ring share it, so a pulse flashes and fades on both.
    signal: Handle<SceneMaterial>,
    ring: Entity,
    light: Entity,
}

/// A small dark split kite (`Model::GuardScout`), with a tail light and an accent lens; the
/// ring and the light of its pulses are hidden until it signals. All of it stays hidden
/// with the scout itself.
fn add_scout_visuals(
    add: On<Add<GuardScout>>,
    config: Res<GuardConfig>,
    assets: Res<GuardModelAssets>,
    models: Res<Models>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    // Drawn a little larger than its body, so it reads at the follow camera's height.
    let size = config.scout.radius * 2.0;
    let signal = materials
        .get(&assets.accent)
        .cloned()
        .map(|material| materials.add(material))
        .unwrap_or_else(|| assets.accent.clone());
    let lens = meshes.add(Sphere::new(size * 0.2).mesh().ico(3).unwrap());
    let light = meshes.add(Cuboid::from_length(LIGHT_SIZE));
    let ring = meshes.add(Torus::new(0.96, 1.0));

    let ring = commands
        .spawn((
            Mesh3d(ring),
            MeshMaterial3d(signal.clone()),
            Transform::from_rotation(Quat::from_rotation_x(FRAC_PI_2)),
            Visibility::Hidden,
        ))
        .id();
    let pulse_light = commands
        .spawn((
            LightPool {
                brightness: 0.0,
                ..SIGNAL_LIGHT
            },
            Transform::from_xyz(0.0, 0.0, 0.5),
        ))
        .id();
    let frame = commands
        .spawn((Transform::default(), Visibility::default()))
        .with_children(|frame| {
            let mut hull = frame.spawn(Transform::from_scale(Vec3::splat(size)));
            models.insert_visuals(Model::GuardScout, &mut hull, None);
            frame.spawn((
                Mesh3d(lens),
                MeshMaterial3d(signal.clone()),
                Transform::from_xyz(0.0, size * 0.25, size * 0.18),
            ));
            frame.spawn((
                Mesh3d(light),
                MeshMaterial3d(assets.running_light.clone()),
                Transform::from_xyz(0.0, -size * 0.55, size * 0.24),
            ));
        })
        .id();
    commands
        .entity(add.entity)
        .insert((
            Visibility::default(),
            ScoutModel {
                frame,
                signal,
                ring,
                light: pulse_light,
            },
        ))
        .add_children(&[frame, ring, pulse_light]);
}

/// A scout's hull turns to where it flies.
fn turn_scouts(
    time: Res<Time>,
    scouts: Query<(&ScoutModel, &Transform, &LinearVelocity), With<GuardScout>>,
    mut frames: Query<&mut Transform, Without<GuardScout>>,
) {
    let ease = 1.0 - (-8.0 * time.delta_secs()).exp();
    for (model, transform, velocity) in &scouts {
        if velocity.0.length() < 0.5 {
            continue;
        }
        let Ok(mut frame) = frames.get_mut(model.frame) else {
            continue;
        };
        let heading = Quat::from_rotation_z(Vec2::Y.angle_to(velocity.0));
        let wanted = transform.rotation.inverse() * heading;
        frame.rotation = frame.rotation.slerp(wanted, ease);
    }
}

/// A signalling scout pulses: the lens flashes, a ring spreads and fades, and it lights
/// its surroundings; otherwise the lens glows dim, brighter while it shadows a ship.
fn show_scout_signals(
    tick: Res<SimTick>,
    scouts: Query<(&GuardScout, &ScoutModel)>,
    mut rings: Query<(&mut Transform, &mut Visibility), Without<LightPool>>,
    mut lights: Query<&mut LightPool>,
    mut materials: ResMut<Assets<SceneMaterial>>,
) {
    for (scout, model) in &scouts {
        let pulse = signal_pulse(scout, tick.0);
        let (lens, light) = match (pulse, scout) {
            (Some(pulse), _) => {
                let fade = (1.0 - pulse).powi(2);
                (
                    SCOUT_LENS_SHADOWING + (SCOUT_LENS_FLASH - SCOUT_LENS_SHADOWING) * fade,
                    SIGNAL_LIGHT.brightness * fade,
                )
            }
            (None, GuardScout::Shadowing { .. }) => (SCOUT_LENS_SHADOWING, 0.0),
            (None, GuardScout::Roaming { .. } | GuardScout::Investigating { .. }) => {
                (SCOUT_LENS_ROAMING, 0.0)
            }
            (None, GuardScout::Signalling { .. }) => (SCOUT_LENS_ROAMING, 0.0),
        };
        let emissive = GUARD_ACCENT.to_linear() * lens;
        if let Some(material) = materials.get(&model.signal)
            && material.base.emissive != emissive
            && let Some(mut material) = materials.get_mut(&model.signal)
        {
            material.base.emissive = emissive;
        }
        if let Ok((mut transform, mut visibility)) = rings.get_mut(model.ring) {
            visibility.set_if_neq(match pulse {
                Some(_) => Visibility::Inherited,
                None => Visibility::Hidden,
            });
            let radius = 0.5 + (SIGNAL_RING_RADIUS - 0.5) * pulse.unwrap_or(0.0).sqrt();
            transform.scale = Vec3::new(radius, 1.0, radius);
        }
        if let Ok(mut pool) = lights.get_mut(model.light)
            && pool.brightness != light
        {
            pool.brightness = light;
        }
    }
}

/// The last signal of a scout that the client noticed, told from others by the tick it is done.
/// It stays when the scout does something else, so a signal that a rollback takes back and
/// replays isn't noticed again.
#[derive(Component, Clone, Copy)]
enum NoticedSignal {
    Signalling { done_tick: u64 },
    Reported { done_tick: u64 },
}

impl NoticedSignal {
    fn done_tick(self) -> u64 {
        match self {
            NoticedSignal::Signalling { done_tick } | NoticedSignal::Reported { done_tick } => {
                done_tick
            }
        }
    }
}

/// The player a scout starts signalling about is told (also when the scout first shows up
/// mid-signal), and told again if the signal finished and the Guards know where they are.
fn notice_scout_signals(
    mut commands: Commands,
    scouts: Query<(Entity, &GuardScout, Option<&NoticedSignal>), Changed<GuardScout>>,
    views: Query<&PlayerView>,
    mut notices: MessageWriter<HudNotice>,
) {
    for (entity, scout, noticed) in &scouts {
        let noticed = noticed.copied();
        let (target, text, now_noticed) = match (*scout, noticed) {
            (GuardScout::Signalling { target, done_tick }, _)
                if noticed.map(NoticedSignal::done_tick) != Some(done_tick) =>
            {
                (
                    target,
                    "GUARD SCOUT SIGNALLING",
                    NoticedSignal::Signalling { done_tick },
                )
            }
            (GuardScout::Shadowing { target }, Some(NoticedSignal::Signalling { done_tick })) => (
                target,
                "GUARD SCOUT REPORTED YOU",
                NoticedSignal::Reported { done_tick },
            ),
            (
                GuardScout::Signalling { .. }
                | GuardScout::Shadowing { .. }
                | GuardScout::Roaming { .. }
                | GuardScout::Investigating { .. },
                _,
            ) => continue,
        };
        commands.entity(entity).insert(now_noticed);
        for view in views.iter().filter(|view| view.ship == target) {
            notices.write(HudNotice {
                ship: view.ship,
                text: text.to_string(),
                color: GUARD_ACCENT,
            });
        }
    }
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

    const SIGNALLING: &str = "GUARD SCOUT SIGNALLING";
    const REPORTED: &str = "GUARD SCOUT REPORTED YOU";

    /// The notices the player of the watched ship gets as a scout goes through `states`, one
    /// per frame. A second player, whom the scout doesn't watch, gets none.
    fn scout_notices(states: impl Fn(Entity) -> Vec<GuardScout>) -> Vec<Vec<String>> {
        let mut app = App::new();
        app.add_message::<HudNotice>()
            .add_systems(Update, notice_scout_signals);
        let [watched, other] = [0, 1].map(|index| {
            let ship = app.world_mut().spawn_empty().id();
            app.world_mut().spawn(PlayerView { index, ship });
            ship
        });
        let scout = app.world_mut().spawn_empty().id();
        states(watched)
            .into_iter()
            .map(|state| {
                app.world_mut().entity_mut(scout).insert(state);
                app.update();
                let mut messages = app.world_mut().resource_mut::<Messages<HudNotice>>();
                let notices: Vec<HudNotice> = messages.drain().collect();
                assert!(notices.iter().all(|notice| notice.ship != other));
                notices.into_iter().map(|notice| notice.text).collect()
            })
            .collect()
    }

    const ROAMING: GuardScout = GuardScout::Roaming {
        waypoint: Vec2::ZERO,
    };

    #[test]
    fn a_player_is_told_of_each_scout_signal_and_report() {
        let notices = scout_notices(|target| {
            vec![
                ROAMING,
                GuardScout::Signalling {
                    target,
                    done_tick: 100,
                },
                GuardScout::Shadowing { target },
                ROAMING,
                // Another signal, which is broken off.
                GuardScout::Signalling {
                    target,
                    done_tick: 300,
                },
                ROAMING,
                GuardScout::Signalling {
                    target,
                    done_tick: 500,
                },
            ]
        });
        let expected: [&[&str]; 7] = [
            &[],
            &[SIGNALLING],
            &[REPORTED],
            &[],
            &[SIGNALLING],
            &[],
            &[SIGNALLING],
        ];
        assert_eq!(notices, expected);
    }

    /// A rollback can take a signal or its report back and replay it.
    #[test]
    fn a_replayed_scout_signal_is_not_told_again() {
        let notices = scout_notices(|target| {
            let signalling = GuardScout::Signalling {
                target,
                done_tick: 100,
            };
            let shadowing = GuardScout::Shadowing { target };
            vec![
                signalling, ROAMING, signalling, shadowing, signalling, shadowing,
            ]
        });
        let expected: [&[&str]; 6] = [&[SIGNALLING], &[], &[], &[REPORTED], &[], &[]];
        assert_eq!(notices, expected);
    }
}
