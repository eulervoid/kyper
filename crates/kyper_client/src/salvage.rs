//! Derelicts and salvaging: their models (see `models`), a lamp on each that blinks until
//! it has been searched, a progress ring around the lamp while a local ship's beam searches
//! it, what comes out of it travelling along the beam into the ship, and each view's
//! prompt. Derelicts are always visible, like asteroids.

use std::f32::consts::{FRAC_PI_2, TAU};

use avian2d::prelude::{Position, SpatialQuery, SpatialQueryFilter};
use bevy::prelude::*;
use kyper_sim::prelude::*;
use kyper_sim::salvage::{HatchContents, Stowage};

use crate::bindings::ShipAction;
use crate::button_labels::ButtonCaps;
use crate::camera::{PlayerView, ViewUi};
use crate::glimpse::BeamClarity;
use crate::guards::{GuardModelAssets, insert_derelict_guard_model};
use crate::hud::HudPrompts;
use crate::icons::material_color;
use crate::input::ControlledShip;
use crate::lighting::{
    SceneBuffers, SceneMaterial, ShadowlessLamp, SightFog, additive_glow, scene_material,
};
use crate::models::{Model, Models};
use crate::prompt::{PromptText, prompt};
use crate::render::{
    BEAM_Z, CANNON_COLOR, CHARGE_CANNON_COLOR, COLLECTOR_DRONE_COLOR, COMPRESSING_RIG_COLOR,
    DECOY_COLOR, DROPPED_MINE_COLOR, EMP_COLOR, FLARE_COLOR, GRENADE_LAUNCHER_COLOR,
    ION_CANNON_COLOR, LocalSight, MINING_LASER_COLOR, MINING_RIG_COLOR, MODULE_COLOR, PROBE_COLOR,
    REPAIR_KIT_COLOR, ROCKET_COLOR, SENTRY_KIT_COLOR, SHIELD_CHARGE_COLOR, SMOKE_COLOR,
    SUBSTANCE_COLOR, SYNTHESIZER_COLOR, WARP_BEACON_COLOR, glow_disc,
};
use crate::roster::InputDevice;
use crate::ship_model::{ShipFinish, ShipModelAssets, insert_ship_model};
use crate::ui::{self, UiFont, colors};
use crate::{GameState, LocalShip};

const MARKER_COLOR: Color = Color::srgb(0.5, 1.0, 0.6);
/// Radius (m) of the halo round a lit lamp.
const LAMP_HALO_RADIUS: f32 = 1.2;
/// How often (Hz) a lamp blinks.
const LAMP_BLINK_HZ: f32 = 1.0;
/// Radius of the progress ring around the lamp of a derelict being searched.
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
            spawn_prompts.after(crate::hud::spawn_huds),
        )
        .add_systems(Update, blink_search_lamps)
        .add_systems(
            Update,
            (
                draw_search_rings,
                update_prompt,
                (watch_salvage, watch_rivals_salvage, move_reeled_loot).chain(),
            )
                .run_if(in_state(GameState::Match)),
        )
        .add_systems(
            FixedPostUpdate,
            note_opened_hatches.run_if(in_state(GameState::Match)),
        );
}

#[derive(Resource)]
struct SalvageAssets {
    marker: Handle<Mesh>,
    /// The lamp's halo while it is lit.
    halo: Handle<Mesh>,
    halo_glow: Handle<SceneMaterial>,
    lit: Handle<SceneMaterial>,
    unlit: Handle<SceneMaterial>,
    /// Loot on its way into a ship, one glowing material per kind of contents.
    loot: Handle<Mesh>,
    substances: Handle<SceneMaterial>,
    shield_charge: Handle<SceneMaterial>,
    repair_kit: Handle<SceneMaterial>,
    probe: Handle<SceneMaterial>,
    rocket: Handle<SceneMaterial>,
    mine: Handle<SceneMaterial>,
    emp: Handle<SceneMaterial>,
    flare: Handle<SceneMaterial>,
    smoke: Handle<SceneMaterial>,
    decoy: Handle<SceneMaterial>,
    mining_rig: Handle<SceneMaterial>,
    collector_drone: Handle<SceneMaterial>,
    compressing_rig: Handle<SceneMaterial>,
    synthesizer: Handle<SceneMaterial>,
    sentry_kit: Handle<SceneMaterial>,
    warp_beacon: Handle<SceneMaterial>,
    mining_laser: Handle<SceneMaterial>,
    cannon: Handle<SceneMaterial>,
    charge_cannon: Handle<SceneMaterial>,
    grenade_launcher: Handle<SceneMaterial>,
    ion_cannon: Handle<SceneMaterial>,
    module: Handle<SceneMaterial>,
    valuables: [(Valuable, Handle<SceneMaterial>); Valuable::ALL.len()],
    materials: [(MaterialKind, Handle<SceneMaterial>); MaterialKind::BY_WORTH.len()],
}

impl FromWorld for SalvageAssets {
    fn from_world(world: &mut World) -> Self {
        let scene_buffers = world.resource::<SceneBuffers>().clone();
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        let unlit = materials.add(scene_material(
            &scene_buffers,
            StandardMaterial::from_color(Color::srgb(0.12, 0.12, 0.12)),
            SightFog::Unfogged,
        ));
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        let marker = meshes.add(Sphere::new(0.18).mesh().ico(1).unwrap());
        let halo = meshes.add(glow_disc(LAMP_HALO_RADIUS));
        let loot = meshes.add(Sphere::new(0.22).mesh().ico(1).unwrap());
        let mut materials = world.resource_mut::<Assets<SceneMaterial>>();
        let halo_glow = materials.add(scene_material(
            &scene_buffers,
            additive_glow(MARKER_COLOR.to_linear()),
            SightFog::Unfogged,
        ));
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
            halo,
            halo_glow,
            lit: glowing(MARKER_COLOR, 2.0),
            unlit,
            loot,
            substances: glowing(SUBSTANCE_COLOR, 3.0),
            shield_charge: glowing(SHIELD_CHARGE_COLOR, 3.0),
            repair_kit: glowing(REPAIR_KIT_COLOR, 3.0),
            probe: glowing(PROBE_COLOR, 3.0),
            rocket: glowing(ROCKET_COLOR, 3.0),
            mine: glowing(DROPPED_MINE_COLOR, 3.0),
            emp: glowing(EMP_COLOR, 3.0),
            flare: glowing(FLARE_COLOR, 3.0),
            smoke: glowing(SMOKE_COLOR, 3.0),
            decoy: glowing(DECOY_COLOR, 3.0),
            mining_rig: glowing(MINING_RIG_COLOR, 3.0),
            collector_drone: glowing(COLLECTOR_DRONE_COLOR, 3.0),
            compressing_rig: glowing(COMPRESSING_RIG_COLOR, 3.0),
            synthesizer: glowing(SYNTHESIZER_COLOR, 3.0),
            sentry_kit: glowing(SENTRY_KIT_COLOR, 3.0),
            warp_beacon: glowing(WARP_BEACON_COLOR, 3.0),
            mining_laser: glowing(MINING_LASER_COLOR, 3.0),
            cannon: glowing(CANNON_COLOR, 3.0),
            charge_cannon: glowing(CHARGE_CANNON_COLOR, 3.0),
            grenade_launcher: glowing(GRENADE_LAUNCHER_COLOR, 3.0),
            ion_cannon: glowing(ION_CANNON_COLOR, 3.0),
            module: glowing(MODULE_COLOR, 3.0),
            valuables: Valuable::ALL.map(|kind| {
                let class = Thing::Valuable(kind).rarity();
                (kind, glowing(colors::rarity(class), 3.0))
            }),
            materials: MaterialKind::BY_WORTH
                .map(|kind| (kind, glowing(material_color(kind), 3.0))),
        }
    }
}

/// The lamp on a derelict that shows whether it has been searched. One for all its hatches,
/// so it doesn't tell how much is inside.
#[derive(Component)]
struct SearchLamp;

/// The halo of a lit [`SearchLamp`], a child of it.
#[derive(Component)]
struct LampHalo;

fn add_derelict_visuals(
    add: On<Add<Derelict>>,
    derelicts: Query<&Derelict>,
    assets: Res<SalvageAssets>,
    models: Res<Models>,
    (ship_models, guard_models): (Res<ShipModelAssets>, Res<GuardModelAssets>),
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
        (None, DerelictKind::Ship(fitting)) => {
            let stats = ShipStats::new(fitting, &modules);
            insert_ship_model(
                &mut entity,
                &(&stats).into(),
                &modules,
                &ship_models,
                ShipFinish::Derelict,
                &mut meshes,
            );
        }
        (None, DerelictKind::GuardShip(fitting)) => {
            let stats = ShipStats::new(fitting, &modules);
            insert_derelict_guard_model(&mut entity, &stats, &guard_models);
        }
        (None, DerelictKind::Wreck | DerelictKind::Satellite) => {}
    }
    // At the first place a hatch can be, whether or not this one has it.
    let Some(&at) = kind.hatches(&modules).first() else {
        return;
    };
    commands.entity(add.entity).with_child((
        SearchLamp,
        ShadowlessLamp,
        Mesh3d(assets.marker.clone()),
        MeshMaterial3d(assets.unlit.clone()),
        Transform::from_translation(at.extend(kind.height() * 0.5 + 0.1)),
        children![(
            LampHalo,
            ShadowlessLamp,
            Mesh3d(assets.halo.clone()),
            MeshMaterial3d(assets.halo_glow.clone()),
            Transform::from_xyz(0.0, 0.0, 0.2),
            Visibility::Hidden,
        )],
    ));
}

/// A derelict's lamp blinks while any of its hatches is sealed and stays dark once all have
/// been searched. Only its light goes on and off: the lamp itself stays.
fn blink_search_lamps(
    time: Res<Time>,
    assets: Res<SalvageAssets>,
    derelicts: Query<&Derelict>,
    mut lamps: Query<(&ChildOf, &Children, &mut MeshMaterial3d<SceneMaterial>), With<SearchLamp>>,
    mut halos: Query<&mut Visibility, With<LampHalo>>,
) {
    let blink_on = (time.elapsed_secs() * LAMP_BLINK_HZ).fract() < 0.5;
    for (parent, children, mut material) in &mut lamps {
        let lit = blink_on
            && derelicts
                .get(parent.0)
                .is_ok_and(Derelict::has_sealed_spots);
        let (bulb, halo_visibility) = if lit {
            (&assets.lit, Visibility::Inherited)
        } else {
            (&assets.unlit, Visibility::Hidden)
        };
        if material.0 != *bulb {
            material.0 = bulb.clone();
        }
        for &child in children {
            if let Ok(mut visibility) = halos.get_mut(child) {
                visibility.set_if_neq(halo_visibility);
            }
        }
    }
}

/// How far (`0..=1`) a ship is with the hatch it searches; `None` if it searches none.
pub(crate) fn search_progress(
    salvage: &Salvage,
    fitting: &Fitting,
    tick: SimTick,
    config: &SalvageConfig,
    derelicts: &Query<&Derelict>,
) -> Option<f32> {
    let Salvage::Working {
        body, done_tick, ..
    } = *salvage
    else {
        return None;
    };
    let derelict = derelicts.get(body).ok()?;
    let total = config
        .salvage_ticks(&derelict.kind, fitting.spine().bow)
        .max(1) as f32;
    Some((1.0 - done_tick.saturating_sub(tick.0) as f32 / total).clamp(0.0, 1.0))
}

/// A ring around the lamp of each derelict a local ship's beam searches, filling up once
/// for each thing it finds.
fn draw_search_rings(
    tick: Res<SimTick>,
    config: Res<SalvageConfig>,
    ships: Query<(&Salvage, &Fitting), With<LocalShip>>,
    derelicts: Query<&Derelict>,
    lamps: Query<(&ChildOf, &GlobalTransform), With<SearchLamp>>,
    mut gizmos: Gizmos,
) {
    for (salvage, fitting) in &ships {
        let Some((body, _)) = salvage.hatch() else {
            continue;
        };
        let Some(progress) = search_progress(salvage, fitting, *tick, &config, &derelicts) else {
            continue;
        };
        let Some(center) = lamps
            .iter()
            .find(|(parent, _)| parent.0 == body)
            .map(|(_, transform)| transform.translation())
        else {
            continue;
        };
        draw_progress_ring(&mut gizmos, center, RING_RADIUS, progress, MARKER_COLOR);
    }
}

/// A ring at `center` that fills up clockwise from the top with `progress` (`0..=1`).
pub(crate) fn draw_progress_ring(
    gizmos: &mut Gizmos,
    center: Vec3,
    radius: f32,
    progress: f32,
    color: Color,
) {
    gizmos
        .circle(Isometry3d::from_translation(center), radius, colors::LINE)
        .resolution(48);
    // `arc_3d` lies in the XZ plane and sweeps counter-clockwise from +X: tilt it into the
    // screen plane and start it so it ends at the top.
    let start = FRAC_PI_2 - progress * TAU;
    let rotation = Quat::from_rotation_z(start) * Quat::from_rotation_x(FRAC_PI_2);
    gizmos
        .arc_3d(
            progress * TAU,
            radius,
            Isometry3d::new(center, rotation),
            color,
        )
        .resolution(48);
}

#[derive(Component)]
struct SalvagePrompt;

/// One prompt per view, in its HUD's prompt slot.
fn spawn_prompts(
    mut commands: Commands,
    font: Res<UiFont>,
    slots: Query<Entity, With<HudPrompts>>,
) {
    for slot in &slots {
        commands.spawn((
            SalvagePrompt,
            PromptText::default(),
            font.text("", ui::TEXT_SIZE, MARKER_COLOR),
            ChildOf(slot),
        ));
    }
}

/// "LT to salvage" while the view's ship aims its beam at a derelict with something left
/// in it (a press catches it, `crate::input`), with the button of the view's player;
/// "SALVAGING" while the beam works a hatch.
fn update_prompt(
    beam_config: Res<BeamConfig>,
    caps: ButtonCaps,
    spatial: SpatialQuery,
    views: Query<&PlayerView>,
    controllers: Query<(&InputDevice, &ControlledShip)>,
    ships: Query<(Entity, &Position, &Turret, &TractorBeam, &Salvage), Without<ShipInactive>>,
    derelicts: Query<&HatchContents, With<Derelict>>,
    mut prompts: Query<(&mut PromptText, &ViewUi), With<SalvagePrompt>>,
) {
    for (mut text, camera) in &mut prompts {
        let view = views.get(camera.0).ok();
        let ship = view.and_then(|view| ships.get(view.ship).ok());
        let content = match ship {
            None => PromptText::default(),
            Some((.., Salvage::Working { .. })) => prompt!["SALVAGING"],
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
                            .is_ok_and(HatchContents::may_hold_loot),
                    )
                };
                let ready = match beam {
                    TractorBeam::Idle | TractorBeam::Searching { .. } => true,
                    TractorBeam::Attached { .. } | TractorBeam::Broken => false,
                };
                match device {
                    Some(device) if ready && aimed_at_derelict() == Some(true) => {
                        prompt![caps.action(device, ShipAction::Beam), " TO SALVAGE"]
                    }
                    Some(_) | None => PromptText::default(),
                }
            }
        };
        text.set_if_neq(content);
    }
}

/// What the client last saw of a ship's salvage and hold, to tell when its beam opened a
/// hatch and what came out of it. The hold fills on the server, so on a network client it
/// changes a little after the (predicted) hatch opens.
#[derive(Component)]
struct SalvageWatch {
    /// The hatch it took from last, while what the hold gains counts as coming out of it.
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

/// What a hold or a hatch carries, to tell what salvage moved.
#[derive(Clone, PartialEq)]
struct HoldCount(Gear);

impl HoldCount {
    fn of(hold: &Hold) -> Self {
        Self(hold.gear())
    }

    fn of_hatch(stowage: Stowage) -> Self {
        let mut gear = Gear {
            materials: stowage.materials,
            ..default()
        };
        if let Some(pickup) = stowage.loot.pickup() {
            gear.add(pickup.thing(), pickup.units());
        }
        Self(gear)
    }

    /// The kinds of loot that `self` holds more of than `before`.
    fn gained_since(&self, before: &HoldCount) -> impl Iterator<Item = Pickup> {
        let (now, before_substances) = (self.0.substances, before.0.substances);
        let substances = SubstanceKind::BY_WORTH.into_iter().filter_map(move |kind| {
            let gained = now
                .units_of(kind)
                .saturating_sub(before_substances.units_of(kind));
            (gained > 0).then_some(Pickup::Substances {
                kind,
                units: gained,
            })
        });
        let items = ItemKind::ALL
            .into_iter()
            .filter(|&kind| self.0.count(kind) > before.0.count(kind))
            .map(Pickup::Item);
        let weapons = WeaponKind::ALL
            .into_iter()
            .filter(|&kind| self.0.weapon_count(kind) > before.0.weapon_count(kind))
            .map(Pickup::Weapon);
        let modules = Module::ALL
            .into_iter()
            .filter(|&module| self.0.module_count(module) > before.0.module_count(module))
            .map(Pickup::Module);
        let mut damaged = self.0.damaged_parts.clone();
        damaged.sort();
        damaged.dedup();
        let damaged = damaged
            .into_iter()
            .filter(|&part| {
                let count = |gear: &Gear| gear.count_of(Thing::DamagedPart(part));
                count(&self.0) > count(&before.0)
            })
            .map(Pickup::DamagedPart);
        let valuables = Valuable::ALL
            .into_iter()
            .filter(|&kind| {
                let count = |gear: &Gear| gear.count_of(Thing::Valuable(kind));
                count(&self.0) > count(&before.0)
            })
            .map(Pickup::Valuable);
        let materials = MaterialKind::BY_WORTH
            .into_iter()
            .filter(|&kind| self.0.materials.units_of(kind) > before.0.materials.units_of(kind))
            .map(Pickup::Material);
        substances
            .chain(items)
            .chain(weapons)
            .chain(modules)
            .chain(damaged)
            .chain(valuables)
            .chain(materials)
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

/// Notes the hatches ships take from. Every tick: an AI ship presses for a single one, and a
/// frame can span several.
fn note_opened_hatches(
    // Not the fixed clock, which this schedule's `Time` is: `watch_salvage` goes by this one.
    time: Res<Time<Virtual>>,
    mut ships: Query<(&ShipInput, &mut SalvageWatch)>,
) {
    for (input, mut watch) in &mut ships {
        if let Some(InventoryAction::TakeFromHatch { derelict, spot, .. }) = input.inventory {
            watch.opened = Some(OpenedHatch {
                body: derelict,
                spot,
                until_secs: time.elapsed_secs() + LOOT_WINDOW_SECS,
            });
        }
    }
}

/// Sends what ships' holds gain from the hatches they take from along the beam.
fn watch_salvage(
    time: Res<Time>,
    assets: Res<SalvageAssets>,
    mut ships: Query<(Entity, &Hold, Option<&mut SalvageWatch>), With<Ship>>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs();
    for (ship, hold, watch) in &mut ships {
        let hold = HoldCount::of(hold);
        let Some(mut watch) = watch else {
            commands
                .entity(ship)
                .insert(SalvageWatch { opened: None, hold });
            continue;
        };
        if let Some(opened) = watch.opened.filter(|opened| now < opened.until_secs) {
            for pickup in hold.gained_since(&watch.hold) {
                reel_in(
                    &mut commands,
                    &assets,
                    pickup,
                    ship,
                    opened.body,
                    opened.spot,
                    now,
                );
            }
        }
        watch.hold = hold;
    }
}

/// What the client last saw in a derelict's open hatches.
#[derive(Component)]
struct SeenContents(HatchContents);

/// A client doesn't know the holds of rivals, so what one takes from a hatch shows by what goes
/// missing there while its beam is on the derelict.
fn watch_rivals_salvage(
    time: Res<Time>,
    assets: Res<SalvageAssets>,
    mut derelicts: Query<
        (Entity, &HatchContents, Option<&mut SeenContents>),
        Changed<HatchContents>,
    >,
    rivals: Query<(Entity, &TractorBeam), (With<Ship>, Without<Hold>)>,
    watched: Query<&SalvageWatch>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs();
    for (body, contents, seen) in &mut derelicts {
        let Some(mut seen) = seen else {
            commands.entity(body).insert(SeenContents(contents.clone()));
            continue;
        };
        let before = std::mem::replace(&mut seen.0, contents.clone());
        let Some((rival, _)) = rivals.iter().find(|(_, beam)| beam.target() == Some(body)) else {
            continue;
        };
        for spot in 0..contents.0.len() {
            // Taken by a ship whose hold tells (`watch_salvage`).
            let is_own = watched.iter().any(|watch| {
                watch.opened.is_some_and(|opened| {
                    opened.body == body && opened.spot == spot && now < opened.until_secs
                })
            });
            if is_own {
                continue;
            }
            let left = HoldCount::of_hatch(contents.of(spot));
            for pickup in HoldCount::of_hatch(before.of(spot)).gained_since(&left) {
                reel_in(&mut commands, &assets, pickup, rival, body, spot, now);
            }
        }
    }
}

/// Sends `pickup` from the hatch `spot` of `body` along the beam of `ship`.
fn reel_in(
    commands: &mut Commands,
    assets: &SalvageAssets,
    pickup: Pickup,
    ship: Entity,
    body: Entity,
    spot: usize,
    now: f32,
) {
    let material = match pickup {
        Pickup::Substances { .. } => &assets.substances,
        Pickup::Item(ItemKind::ShieldCharge) => &assets.shield_charge,
        Pickup::Item(ItemKind::RepairKit) => &assets.repair_kit,
        Pickup::Item(ItemKind::BasicProbe | ItemKind::DroneProbe | ItemKind::Prospector) => {
            &assets.probe
        }
        Pickup::Item(ItemKind::CollectorDrone) => &assets.collector_drone,
        Pickup::Item(ItemKind::Rocket) => &assets.rocket,
        Pickup::Item(ItemKind::Mine) => &assets.mine,
        Pickup::Item(ItemKind::EmpRocket | ItemKind::EmpMine) => &assets.emp,
        Pickup::Item(ItemKind::Flare) => &assets.flare,
        Pickup::Item(ItemKind::Smoke) => &assets.smoke,
        Pickup::Item(ItemKind::Decoy) => &assets.decoy,
        Pickup::Item(ItemKind::MiningRig | ItemKind::CanisterDepot) => &assets.mining_rig,
        Pickup::Item(ItemKind::CompressingRig) => &assets.compressing_rig,
        Pickup::Item(ItemKind::Synthesizer) => &assets.synthesizer,
        Pickup::Item(ItemKind::SentryKit) => &assets.sentry_kit,
        Pickup::Item(ItemKind::WarpBeacon) => &assets.warp_beacon,
        Pickup::Weapon(WeaponKind::MiningLaser) => &assets.mining_laser,
        Pickup::Weapon(WeaponKind::Cannon) => &assets.cannon,
        Pickup::Weapon(WeaponKind::ChargeCannon) => &assets.charge_cannon,
        Pickup::Weapon(WeaponKind::GrenadeLauncher) => &assets.grenade_launcher,
        Pickup::Weapon(WeaponKind::IonCannon) => &assets.ion_cannon,
        Pickup::Module(_) | Pickup::DamagedPart(_) => &assets.module,
        Pickup::Valuable(kind) => match assets.valuables.iter().find(|(own, _)| *own == kind) {
            Some((_, material)) => material,
            None => return,
        },
        Pickup::Material(kind) => match assets.materials.iter().find(|(own, _)| *own == kind) {
            Some((_, material)) => material,
            None => return,
        },
    };
    commands.spawn((
        Name::new("Reeled loot"),
        ReeledLoot {
            ship,
            body,
            spot,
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

/// Reeled loot slides from the hatch to the beam's anchor, then along the beam into the
/// ship, faster as it goes. It shows in the views that draw the beam or the ship.
fn move_reeled_loot(
    time: Res<Time>,
    sight: LocalSight,
    mut loot: Query<(Entity, &ReeledLoot, &mut Transform, &mut Visibility)>,
    ships: Query<(&Transform, &TractorBeam, &BeamClarity), Without<ReeledLoot>>,
    derelicts: Query<(&Derelict, &Transform), Without<ReeledLoot>>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs();
    for (entity, reeled, mut transform, mut visibility) in &mut loot {
        let progress = (now - reeled.started_secs) / REEL_SECS;
        let (Ok((ship_transform, beam, beam_clarity)), Ok((derelict, derelict_transform))) =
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
        commands.entity(entity).insert(sight.layers_where(|view| {
            beam_clarity.of_view(view) > 0.0 || sight.draws(view, reeled.ship)
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An AI ship presses for one tick, and a frame can span several.
    #[test]
    fn a_press_in_an_earlier_tick_of_the_frame_opens_the_hatch() {
        let mut app = App::new();
        app.init_resource::<Time<Virtual>>()
            .add_systems(FixedPostUpdate, note_opened_hatches);
        let derelict = app.world_mut().spawn_empty().id();
        let ship = app
            .world_mut()
            .spawn((
                ShipInput {
                    inventory: Some(InventoryAction::TakeFromHatch {
                        derelict,
                        spot: 2,
                        part: kyper_sim::salvage::HatchPart::Loot,
                    }),
                    ..default()
                },
                SalvageWatch {
                    opened: None,
                    hold: HoldCount::of(&Hold::with_capacity(1)),
                },
            ))
            .id();
        app.world_mut().run_schedule(FixedPostUpdate);
        app.world_mut()
            .get_mut::<ShipInput>(ship)
            .unwrap()
            .inventory = None;
        app.world_mut().run_schedule(FixedPostUpdate);

        let watch = app.world().get::<SalvageWatch>(ship).unwrap();
        let opened = watch.opened.expect("noted");
        assert_eq!((opened.body, opened.spot), (derelict, 2));
    }

    /// A rival's hold isn't known, so what is gone from the hatch is what it reels in.
    #[test]
    fn what_a_rival_takes_from_a_hatch_is_reeled_in() {
        let mut app = App::new();
        app.init_resource::<Time>()
            .init_resource::<Assets<Mesh>>()
            .init_resource::<Assets<SceneMaterial>>()
            .init_resource::<Assets<bevy::render::storage::ShaderBuffer>>()
            .init_resource::<SceneBuffers>()
            .init_resource::<SalvageAssets>()
            .add_systems(Update, watch_rivals_salvage);
        let kit = Stowage::from(kyper_sim::salvage::Loot::Item(ItemKind::RepairKit));
        let derelict = app.world_mut().spawn(HatchContents(vec![None, None])).id();
        let rival = app
            .world_mut()
            .spawn((
                Ship,
                TractorBeam::Attached {
                    target: derelict,
                    local_anchor: Vec2::ZERO,
                    tension: 0.0,
                    pull: kyper_sim::beam::BeamPull::Rope { length: 5.0 },
                },
            ))
            .id();
        let mut reeled_after = |contents: Vec<Option<Stowage>>| {
            app.world_mut()
                .entity_mut(derelict)
                .insert(HatchContents(contents));
            app.update();
            app.world_mut()
                .query::<&ReeledLoot>()
                .iter(app.world())
                .map(|loot| (loot.ship, loot.spot))
                .collect::<Vec<_>>()
        };
        assert_eq!(reeled_after(vec![None, None]), []);
        assert_eq!(reeled_after(vec![None, Some(kit)]), [], "opened");
        assert_eq!(reeled_after(vec![None, Some(Stowage::EMPTY)]), [(rival, 1)]);
    }
}
