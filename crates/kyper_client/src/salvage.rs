//! Derelicts and salvaging: their models (see `models`), a blinking marker on every sealed
//! hatch (dark once spent), a progress ring around each hatch a local ship's beam
//! salvages, what comes out of it travelling along the beam into the ship, and each view's
//! prompt. Derelicts are always visible, like asteroids.

use std::f32::consts::{FRAC_PI_2, TAU};

use avian2d::prelude::{Position, SpatialQuery, SpatialQueryFilter};
use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::button_labels::ButtonLabels;
use crate::camera::PlayerView;
use crate::hud::HudLayout;
use crate::input::ControlledShip;
use crate::lighting::{SceneBuffers, SceneMaterial, SightFog, scene_material};
use crate::models::{Model, Models};
use crate::render::{
    BEAM_Z, CANNON_COLOR, CHARGE_CANNON_COLOR, CRYSTAL_COLOR, DECOY_COLOR, FLARE_COLOR,
    GRENADE_LAUNCHER_COLOR, LocalSight, MINE_COLOR, MINING_LASER_COLOR, MINING_RIG_COLOR,
    MODULE_COLOR, PROBE_COLOR, REPAIR_KIT_COLOR, ROCKET_COLOR, SHIELD_CHARGE_COLOR, SMOKE_COLOR,
};
use crate::roster::InputDevice;
use crate::ship_model::{ShipModelAssets, insert_ship_model};
use crate::ui::{self, UiFont};
use crate::{GameState, LocalShip};

const MARKER_COLOR: Color = Color::srgb(0.5, 1.0, 0.6);
/// Radius of the progress ring around a hatch being salvaged.
const RING_RADIUS: f32 = 0.9;
/// How long (s) loot takes from the hatch into the ship.
const REEL_SECS: f32 = 0.6;
/// How long (s) after a hatch opens a ship's hold gaining something counts as its loot
/// arriving. Covers the round trip to the server, which fills the hold.
const LOOT_WINDOW_SECS: f32 = 1.0;

pub fn plugin(app: &mut App) {
    app.init_resource::<SalvageAssets>()
        .add_observer(add_derelict_visuals)
        .add_systems(
            OnEnter(GameState::Match),
            spawn_prompts.after(crate::start_match),
        )
        .add_systems(Update, update_spot_markers)
        .add_systems(
            Update,
            (
                draw_progress_ring,
                update_prompt,
                (watch_salvage, move_reeled_loot).chain(),
            )
                .run_if(in_state(GameState::Match)),
        );
}

#[derive(Resource)]
struct SalvageAssets {
    marker: Handle<Mesh>,
    sealed: Handle<SceneMaterial>,
    spent: Handle<SceneMaterial>,
    /// Loot on its way into a ship, one glowing material per kind of contents.
    loot: Handle<Mesh>,
    crystals: Handle<SceneMaterial>,
    shield_charge: Handle<SceneMaterial>,
    repair_kit: Handle<SceneMaterial>,
    probe: Handle<SceneMaterial>,
    rocket: Handle<SceneMaterial>,
    mine: Handle<SceneMaterial>,
    flare: Handle<SceneMaterial>,
    smoke: Handle<SceneMaterial>,
    decoy: Handle<SceneMaterial>,
    mining_rig: Handle<SceneMaterial>,
    mining_laser: Handle<SceneMaterial>,
    cannon: Handle<SceneMaterial>,
    charge_cannon: Handle<SceneMaterial>,
    grenade_launcher: Handle<SceneMaterial>,
    module: Handle<SceneMaterial>,
}

impl FromWorld for SalvageAssets {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        let spent = materials.add(scene_material(
            &scene_buffers,
            StandardMaterial::from_color(Color::srgb(0.12, 0.12, 0.12)),
            SightFog::Unfogged,
        ));
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let marker = meshes.add(Sphere::new(0.18).mesh().ico(1).unwrap());
        let loot = meshes.add(Sphere::new(0.22).mesh().ico(1).unwrap());
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        let mut glowing = |color: Color, glow: f32| {
            let base = StandardMaterial {
                base_color: color,
                emissive: color.to_linear() * glow,
                unlit: true,
                ..default()
            };
            materials.add(scene_material(&scene_buffers, base, SightFog::Fogged))
        };
        Self {
            marker,
            sealed: glowing(MARKER_COLOR, 2.0),
            spent,
            loot,
            crystals: glowing(CRYSTAL_COLOR, 3.0),
            shield_charge: glowing(SHIELD_CHARGE_COLOR, 3.0),
            repair_kit: glowing(REPAIR_KIT_COLOR, 3.0),
            probe: glowing(PROBE_COLOR, 3.0),
            rocket: glowing(ROCKET_COLOR, 3.0),
            mine: glowing(MINE_COLOR, 3.0),
            flare: glowing(FLARE_COLOR, 3.0),
            smoke: glowing(SMOKE_COLOR, 3.0),
            decoy: glowing(DECOY_COLOR, 3.0),
            mining_rig: glowing(MINING_RIG_COLOR, 3.0),
            mining_laser: glowing(MINING_LASER_COLOR, 3.0),
            cannon: glowing(CANNON_COLOR, 3.0),
            charge_cannon: glowing(CHARGE_CANNON_COLOR, 3.0),
            grenade_launcher: glowing(GRENADE_LAUNCHER_COLOR, 3.0),
            module: glowing(MODULE_COLOR, 3.0),
        }
    }
}

/// The marker on top of a derelict's hatch, by index into `Derelict::spots`.
#[derive(Component)]
struct SpotMarker(usize);

fn add_derelict_visuals(
    add: On<Add<Derelict>>,
    derelicts: Query<&Derelict>,
    assets: Res<SalvageAssets>,
    models: Res<Models>,
    ship_models: Res<ShipModelAssets>,
    modules: Res<ModuleConfig>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut commands: Commands,
) {
    let Ok(derelict) = derelicts.get(add.entity) else {
        return;
    };
    let kind = &derelict.kind;
    let mut entity = commands.entity(add.entity);
    match (Model::of_derelict(kind), kind) {
        (Some(model), _) => models.insert_visuals(model, &mut entity, None),
        // Without livery: nobody flies it any more.
        (None, DerelictKind::Ship(fitting)) => {
            let stats = ShipStats::new(fitting, &modules);
            insert_ship_model(
                &mut entity,
                &stats,
                &modules,
                &ship_models,
                None,
                &mut meshes,
            );
        }
        (None, DerelictKind::Wreck | DerelictKind::Satellite) => {}
    }
    for (index, spot) in derelict.spots.iter().enumerate() {
        commands.entity(add.entity).with_child((
            SpotMarker(index),
            Mesh3d(assets.marker.clone()),
            // Starts glowing; `update_spot_markers` darkens it once spent.
            MeshMaterial3d(assets.sealed.clone()),
            Transform::from_translation(spot.offset.extend(kind.height() * 0.5 + 0.1)),
        ));
    }
}

/// Sealed hatches blink. Once spent, a marker goes dark for good: it swaps its glowing
/// material for a dull one.
fn update_spot_markers(
    time: Res<Time>,
    assets: Res<SalvageAssets>,
    derelicts: Query<(&Derelict, &Children)>,
    mut markers: Query<(&SpotMarker, &mut Visibility, &MeshMaterial3d<SceneMaterial>)>,
    mut commands: Commands,
) {
    let blink_on = time.elapsed_secs().fract() < 0.5;
    for (derelict, children) in &derelicts {
        for &child in children {
            let Ok((SpotMarker(index), mut visibility, material)) = markers.get_mut(child) else {
                continue;
            };
            if material.0 == assets.spent {
                continue;
            }
            match derelict.spots.get(*index).map(|spot| spot.state) {
                Some(SpotState::Sealed) => {
                    visibility.set_if_neq(if blink_on {
                        Visibility::Inherited
                    } else {
                        Visibility::Hidden
                    });
                }
                Some(SpotState::Spent) | None => {
                    *visibility = Visibility::Inherited;
                    commands
                        .entity(child)
                        .insert(MeshMaterial3d(assets.spent.clone()));
                }
            }
        }
    }
}

/// A ring around each hatch a local ship's beam is salvaging, filling up as it works.
fn draw_progress_ring(
    tick: Res<SimTick>,
    config: Res<SalvageConfig>,
    ships: Query<&Salvage, With<LocalShip>>,
    derelicts: Query<(&Derelict, &Children)>,
    markers: Query<(&SpotMarker, &GlobalTransform)>,
    mut gizmos: Gizmos,
) {
    for salvage in &ships {
        let Salvage::Working {
            body,
            spot,
            done_tick,
        } = *salvage
        else {
            continue;
        };
        let Ok((derelict, children)) = derelicts.get(body) else {
            continue;
        };
        let Some(center) = children
            .iter()
            .filter_map(|child| markers.get(child).ok())
            .find(|(SpotMarker(index), _)| *index == spot)
            .map(|(_, transform)| transform.translation())
        else {
            continue;
        };
        let total = config.salvage_ticks(&derelict.kind).max(1) as f32;
        let progress = (1.0 - done_tick.saturating_sub(tick.0) as f32 / total).clamp(0.0, 1.0);
        gizmos
            .circle(Isometry3d::from_translation(center), RING_RADIUS, ui::RULE)
            .resolution(48);
        // Grows clockwise from the top. `arc_3d` lies in the XZ plane and sweeps
        // counter-clockwise from +X: tilt it into the screen plane and start it so it ends
        // at the top.
        let start = FRAC_PI_2 - progress * TAU;
        let rotation = Quat::from_rotation_z(start) * Quat::from_rotation_x(FRAC_PI_2);
        gizmos
            .arc_3d(
                progress * TAU,
                RING_RADIUS,
                Isometry3d::new(center, rotation),
                MARKER_COLOR,
            )
            .resolution(48);
    }
}

#[derive(Component)]
struct SalvagePrompt;

/// One prompt per view, above its HUD.
fn spawn_prompts(
    mut commands: Commands,
    font: Res<UiFont>,
    views: Query<Entity, With<PlayerView>>,
) {
    let layout = HudLayout::for_split(views.iter().count() > 1);
    for camera in &views {
        commands.spawn((
            DespawnOnExit(GameState::Match),
            UiTargetCamera(camera),
            Node {
                position_type: PositionType::Absolute,
                width: percent(100),
                bottom: px(layout.prompt_bottom()),
                justify_content: JustifyContent::Center,
                ..default()
            },
            children![(SalvagePrompt, font.text("", ui::TEXT, MARKER_COLOR))],
        ));
    }
}

/// "Hold LT to salvage" while the view's ship aims its beam at a derelict with sealed
/// hatches, with the button of the view's player; "SALVAGING" while the beam works one.
fn update_prompt(
    beam_config: Res<BeamConfig>,
    labels: ButtonLabels,
    spatial: SpatialQuery,
    views: Query<&PlayerView>,
    controllers: Query<(&InputDevice, &ControlledShip)>,
    ships: Query<(Entity, &Position, &Turret, &TractorBeam, &Salvage), Without<ShipInactive>>,
    derelicts: Query<&Derelict>,
    mut prompts: Query<(&mut Text, &ComputedUiTargetCamera), With<SalvagePrompt>>,
) {
    for (mut text, camera) in &mut prompts {
        let view = camera.get().and_then(|camera| views.get(camera).ok());
        let ship = view.and_then(|view| ships.get(view.ship).ok());
        let content = match ship {
            None => String::new(),
            Some((.., Salvage::Working { .. })) => "SALVAGING".to_string(),
            Some((entity, position, turret, beam, Salvage::Idle)) => {
                let device = controllers
                    .iter()
                    .find(|(_, controlled)| controlled.0 == entity)
                    .map(|(device, _)| *device);
                let aimed_at_derelict = || {
                    let filter = SpatialQueryFilter::from_excluded_entities([entity]);
                    let direction = Dir2::new(turret.direction()).ok()?;
                    let hit = spatial.cast_ray(
                        position.0,
                        direction,
                        beam_config.range,
                        true,
                        &filter,
                    )?;
                    Some(
                        derelicts
                            .get(hit.entity)
                            .is_ok_and(Derelict::has_sealed_spots),
                    )
                };
                let ready = match beam {
                    TractorBeam::Idle | TractorBeam::Searching { .. } => true,
                    TractorBeam::Attached { .. } | TractorBeam::Broken => false,
                };
                match device {
                    Some(device) if ready && aimed_at_derelict() == Some(true) => {
                        format!(
                            "HOLD {} TO SALVAGE",
                            labels.label(device, "RMB", GamepadButton::LeftTrigger2)
                        )
                    }
                    Some(_) | None => String::new(),
                }
            }
        };
        if text.0 != content {
            text.0 = content;
        }
    }
}

/// What the client last saw of a ship's salvage and hold, to tell when its beam opened a
/// hatch and what came out of it. The hold fills on the server, so on a network client it
/// changes a little after the (predicted) hatch opens.
#[derive(Component)]
struct SalvageWatch {
    /// The hatch the beam worked on last frame.
    working: Option<(Entity, usize)>,
    /// The hatch it opened last, while what the hold gains counts as coming out of it.
    opened: Option<OpenedHatch>,
    hold: HoldCount,
}

#[derive(Clone, Copy)]
struct OpenedHatch {
    body: Entity,
    spot: usize,
    /// Elapsed time (s) until which the hold's gains are this hatch's loot.
    until_secs: f32,
}

/// What a hold carries, to tell what salvage added to it.
#[derive(Clone, PartialEq)]
struct HoldCount {
    crystals: Crystals,
    gear: Gear,
}

impl HoldCount {
    fn of(hold: &Hold) -> Self {
        Self {
            crystals: hold.crystals(),
            gear: hold.gear(),
        }
    }

    /// The kinds of loot that `self` holds more of than `before`.
    fn gained_since(&self, before: &HoldCount) -> impl Iterator<Item = Pickup> {
        let (now, before_crystals) = (self.crystals, before.crystals);
        let crystals = CrystalKind::BY_WORTH.into_iter().filter_map(move |kind| {
            let gained = now
                .units_of(kind)
                .saturating_sub(before_crystals.units_of(kind));
            (gained > 0).then_some(Pickup::Crystals {
                kind,
                units: gained,
            })
        });
        let items = ItemKind::ALL
            .into_iter()
            .filter(|&kind| self.gear.count(kind) > before.gear.count(kind))
            .map(Pickup::Item);
        let weapons = WeaponKind::ALL
            .into_iter()
            .filter(|&kind| self.gear.weapon_count(kind) > before.gear.weapon_count(kind))
            .map(Pickup::Weapon);
        let modules = Module::ALL
            .into_iter()
            .filter(|&module| self.gear.module_count(module) > before.gear.module_count(module))
            .map(Pickup::Module);
        crystals.chain(items).chain(weapons).chain(modules)
    }
}

/// Loot on its way from a hatch along the beam into a ship. Only drawn.
#[derive(Component)]
struct ReeledLoot {
    ship: Entity,
    body: Entity,
    spot: usize,
    started_secs: f32,
}

/// Spots the hatches ships open and sends what their holds gain from them along the beam.
fn watch_salvage(
    time: Res<Time>,
    assets: Res<SalvageAssets>,
    mut ships: Query<(Entity, &Salvage, &Hold, Option<&mut SalvageWatch>)>,
    derelicts: Query<&Derelict>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs();
    for (ship, salvage, hold, watch) in &mut ships {
        let hold = HoldCount::of(hold);
        let Some(mut watch) = watch else {
            commands.entity(ship).insert(SalvageWatch {
                working: salvage.hatch(),
                opened: None,
                hold,
            });
            continue;
        };
        let spent = |(body, spot): (Entity, usize)| {
            derelicts.get(body).is_ok_and(|derelict| {
                derelict
                    .spots
                    .get(spot)
                    .is_some_and(|s| s.state == SpotState::Spent)
            })
        };
        if let Some((body, spot)) = watch.working.filter(|&hatch| spent(hatch)) {
            watch.opened = Some(OpenedHatch {
                body,
                spot,
                until_secs: now + LOOT_WINDOW_SECS,
            });
        }
        watch.working = salvage.hatch();
        if let Some(opened) = watch.opened.filter(|opened| now < opened.until_secs) {
            for pickup in hold.gained_since(&watch.hold) {
                let material = match pickup {
                    Pickup::Crystals { .. } => &assets.crystals,
                    Pickup::Item(ItemKind::ShieldCharge) => &assets.shield_charge,
                    Pickup::Item(ItemKind::RepairKit) => &assets.repair_kit,
                    Pickup::Item(ItemKind::BasicProbe | ItemKind::DroneProbe) => &assets.probe,
                    Pickup::Item(ItemKind::Rocket) => &assets.rocket,
                    Pickup::Item(ItemKind::Mine) => &assets.mine,
                    Pickup::Item(ItemKind::Flare) => &assets.flare,
                    Pickup::Item(ItemKind::Smoke) => &assets.smoke,
                    Pickup::Item(ItemKind::Decoy) => &assets.decoy,
                    Pickup::Item(ItemKind::MiningRig) => &assets.mining_rig,
                    Pickup::Weapon(WeaponKind::MiningLaser) => &assets.mining_laser,
                    Pickup::Weapon(WeaponKind::Cannon) => &assets.cannon,
                    Pickup::Weapon(WeaponKind::ChargeCannon) => &assets.charge_cannon,
                    Pickup::Weapon(WeaponKind::GrenadeLauncher) => &assets.grenade_launcher,
                    Pickup::Module(_) => &assets.module,
                };
                commands.spawn((
                    Name::new("Reeled loot"),
                    ReeledLoot {
                        ship,
                        body: opened.body,
                        spot: opened.spot,
                        started_secs: now,
                    },
                    Mesh3d(assets.loot.clone()),
                    MeshMaterial3d(material.clone()),
                    Transform::default(),
                    // Placed by `move_reeled_loot` before it is drawn.
                    Visibility::Hidden,
                    DespawnOnExit(GameState::Match),
                ));
            }
        }
        watch.hold = hold;
    }
}

/// Reeled loot slides from the hatch to the beam's anchor, then along the beam into the
/// ship, faster as it goes. It shows only in the views that see the ship.
fn move_reeled_loot(
    time: Res<Time>,
    sight: LocalSight,
    mut loot: Query<(Entity, &ReeledLoot, &mut Transform, &mut Visibility)>,
    ships: Query<(&Transform, &TractorBeam), Without<ReeledLoot>>,
    derelicts: Query<(&Derelict, &Transform), Without<ReeledLoot>>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs();
    for (entity, reeled, mut transform, mut visibility) in &mut loot {
        let progress = (now - reeled.started_secs) / REEL_SECS;
        let (Ok((ship_transform, beam)), Ok((derelict, derelict_transform))) =
            (ships.get(reeled.ship), derelicts.get(reeled.body))
        else {
            commands.entity(entity).despawn();
            continue;
        };
        if progress >= 1.0 {
            commands.entity(entity).despawn();
            continue;
        }
        let in_plane = |local: Vec2| {
            derelict_transform
                .transform_point(local.extend(0.0))
                .truncate()
        };
        let hatch = in_plane(
            derelict
                .spots
                .get(reeled.spot)
                .map_or(Vec2::ZERO, |spot| spot.offset),
        );
        let anchor = match *beam {
            TractorBeam::Attached {
                target,
                local_anchor,
                ..
            } if target == reeled.body => in_plane(local_anchor),
            TractorBeam::Idle
            | TractorBeam::Searching { .. }
            | TractorBeam::Attached { .. }
            | TractorBeam::Broken => hatch,
        };
        let ship = ship_transform.translation.truncate();
        let to_anchor = hatch.distance(anchor);
        let length = to_anchor + anchor.distance(ship);
        let travelled = progress * progress * length;
        let position = if travelled < to_anchor {
            hatch.lerp(anchor, travelled / to_anchor.max(1e-4))
        } else {
            anchor.lerp(
                ship,
                (travelled - to_anchor) / (length - to_anchor).max(1e-4),
            )
        };
        transform.translation = position.extend(BEAM_Z);
        visibility.set_if_neq(Visibility::Inherited);
        commands
            .entity(entity)
            .insert(sight.layers_drawing(reeled.ship));
    }
}
