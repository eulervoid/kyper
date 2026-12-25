//! Mining on the client (`docs/PLAN.md` §6.2, §6.4): the drill a ship pushes into a rock,
//! mining rigs, and why a press of the interact button or a rig did nothing.
//!
//! A ship flying in to drill swings its clamp arms (`Model::ClampUpperArm`,
//! `Model::ClampForearm`) out from under its hull and holds them wide open; clamped on, they
//! close on the rock, then the rig's bit (`Model::RigBit`), smaller, runs out of its nose on a
//! boom into the rock and spins while it drills. Released, the bit pulls back, the arms let
//! go, and they fold back under the hull as the ship flies off. A rig's bit plunges in and
//! out of its guide while it drills.
//! Both throw billows of rock dust where they bite. A drilling rig is lit up to be seen from afar: its
//! beacon turns, sweeping an amber light round it, its running lamps chase towards the rock,
//! floodlights light the rock round the bit and the hopper glows in its substances' colour (the
//! sim's `LightSource` adds its work lights' pool, `lighting::lamps`); a loose rig is dark.
//! A compressing rig's jaws close on the glowing bed between them as the Brack for the next
//! unit come in, then slam shut with a flash and a thud, and open again ([`RigPressed`]).
//! Presentation only: the sim's `Drill` and `Rig` say what happens.

use std::f32::consts::{PI, TAU};

use avian2d::prelude::{Position, SpatialQuery};
use bevy::{
    app::Propagate, camera::visibility::RenderLayers, ecs::entity::EntityHashMap, prelude::*,
};
use kyper_sim::prelude::*;
use kyper_sim::weld::{Weld, Welded};

use crate::GameState;
use crate::camera::PlayerView;
use crate::docking::refusal_text;
use crate::hit::{HitAssets, spawn_drill_dust};
use crate::hud::HudNotice;
use crate::input::{AttachPressed, ItemUsed, WriteShipInput};
use crate::lighting::{LightPool, SceneBuffers, SceneMaterial, SightFog, scene_material};
use crate::machine::no_room_text;
use crate::models::{
    CLAMP_FOREARM_LENGTH, CLAMP_UPPER_ARM_LENGTH, COMPRESSING_RIG_BEACON_SEAT,
    COMPRESSING_RIG_BIT_SEAT, COMPRESSING_RIG_PRESS_AT, Model, ModelLamp, Models, RIG_BEACON_SEAT,
    RIG_BIT_LENGTH, RIG_BIT_SEAT,
};
use crate::render::{ETHRINE_COLOR, substance_light};
use crate::ui::{self, colors};
use crate::units;

pub fn plugin(app: &mut App) {
    app.add_message::<RigPressed>()
        .add_systems(Startup, create_boom_assets)
        .add_observer(add_rig_visuals)
        .add_observer(add_ship_drill_visuals)
        .add_systems(
            PreUpdate,
            // Before the fixed update takes it out of the hold.
            explain_refused_rigs
                .after(WriteShipInput)
                .run_if(in_state(GameState::Match)),
        )
        .add_systems(
            Update,
            (
                (explain_refused_attaching, explain_gas_under_clamps)
                    .run_if(in_state(GameState::Match)),
                (
                    run_ship_drills,
                    run_rig_bits,
                    (run_presses, run_rig_lights).chain(),
                ),
            ),
        );
}

/// How fast bits spin (rad/s).
const BIT_SPIN: f32 = 18.0;
/// A ship's bit, as a share of the model's.
const SHIP_BIT_SCALE: f32 = 0.7;
/// A rig's bit, as a share of the model's.
const RIG_BIT_SCALE: f32 = 1.5;
/// How far (m) a biting bit's tip is in the rock past its surface.
const BITE_DEPTH: f32 = 0.35;
/// How far (m) a rig's bit plunges past its seat, at least and at most, and how long (s) a
/// plunge takes.
const RIG_PLUNGE: (f32, f32) = (0.15, 0.4);
const RIG_PLUNGE_SECS: f32 = 2.4;
/// A drill throws a burst of dust this often (s).
const DUST_SECS: f32 = 0.3;
/// How fast (rad/s) a drilling rig's beacon turns.
const BEACON_SPIN: f32 = 4.5;
/// How far (m) out from the beacon its light falls, on the side it faces.
const BEACON_LIGHT_REACH: f32 = 3.0;
pub(crate) const BEACON_LIGHT: LightPool = LightPool {
    radius: 9.0,
    brightness: 3.0,
    color: LinearRgba::rgb(2.0, 0.95, 0.2),
};
/// Floodlights on the rock round the bit, this far (m) past the bit's seat.
const FLOOD_LIGHT_REACH: f32 = 0.4;
const FLOOD_LIGHT: LightPool = LightPool {
    radius: 6.0,
    brightness: 3.0,
    color: LinearRgba::rgb(1.4, 1.3, 1.1),
};
/// The hopper's glow, coloured by its substances.
const HOPPER_LIGHT_RADIUS: f32 = 3.5;
const HOPPER_LIGHT_BRIGHTNESS: f32 = 1.5;
/// How far (m) a press's jaws stand from the middle of its bed, open and pressing.
const JAW_GAP: (f32, f32) = (0.28, 0.05);
/// How far (0..1) they have closed when all but the last Brack for a unit are in: the rest
/// they do at once.
const JAWS_BEFORE_PRESSING: f32 = 0.7;
/// How fast (1/s) they follow what is in the store.
const JAW_SPEED: f32 = 7.0;
/// How long (s) the flash of a press lasts, and how long the jaws stay shut.
const PRESS_FLASH_SECS: f32 = 0.9;
const PRESS_SHUT_SECS: f32 = 0.35;
/// The light on a press's bed: with nothing in it, how much brighter it gets as it fills, and
/// the flash.
const PRESS_LIGHT_RADIUS: f32 = 5.0;
const PRESS_LIGHT_BRIGHTNESS: (f32, f32, f32) = (0.6, 1.2, 7.0);

/// Why a rig can't be set on a bare rock.
pub const NOTHING_TO_DRILL: &str = "NOTHING TO DRILL IN THIS ROCK: FIND ONE WITH VEINS";

/// Why a compressing rig can't be set on a rock with anything but Brack.
fn only_presses_brack() -> String {
    let brack = ui::substance_name(SubstanceKind::Brack);
    format!("THE COMPRESSING RIG PRESSES {brack} ONLY: FIND A ROCK WITH GREY TEAL SEAMS")
}

/// Why a synthesizer can't be packed up.
const NOT_EMPTY: &str = "EMPTY THE SYNTHESIZER TO PACK IT UP";

/// A press of the interact button that starts nothing says why in the HUD, by the sim's own
/// rules ([`dock_spot`], [`machine_to_pack`], [`clamp_spot`]).
fn explain_refused_attaching(
    mut presses: MessageReader<AttachPressed>,
    mut notices: MessageWriter<HudNotice>,
    config: Res<ClampConfig>,
    transport_config: Res<TransportConfig>,
    rocks: ClampRocks,
    transports: Query<&Transport>,
    hold_config: Res<HoldConfig>,
    machines: Query<(&Machine, Option<&Synthesizer>)>,
    ships: Query<(&TractorBeam, &Clamp, &ShipStats, &ShipOutput, &Hold), Without<ShipInactive>>,
) {
    for press in presses.read() {
        let Ok((beam, clamp, stats, output, hold)) = ships.get(press.ship) else {
            continue;
        };
        if *clamp != Clamp::Open || beam.docks_with().is_some() {
            continue;
        }
        let dock_refusal = match dock_spot(&transport_config, press.ship, beam, |target| {
            transports.get(target).ok()
        }) {
            Ok(_) => continue,
            Err(refusal) => refusal_text(refusal),
        };
        match machine_to_pack(beam, Some(hold), &hold_config, |entity| {
            machines.get(entity).ok()
        }) {
            Ok(_) => continue,
            Err(PackRefusal::NoRoom(kind)) => {
                notices.write(HudNotice {
                    ship: press.ship,
                    text: no_room_text(kind),
                    color: colors::REFUSAL,
                });
                continue;
            }
            Err(PackRefusal::SynthesizerNotEmpty) => {
                notices.write(HudNotice {
                    ship: press.ship,
                    text: NOT_EMPTY.to_string(),
                    color: colors::REFUSAL,
                });
                continue;
            }
            Err(PackRefusal::NoMachineOnBeam) => {}
        }
        let own_transport_waits = || {
            transports.iter().any(|transport| {
                transport.caller == press.ship
                    && matches!(transport.state, TransportState::Waiting { .. })
            })
        };
        let text = match clamp_spot(&config, &rocks, beam, stats, output) {
            Ok(_) => continue,
            Err(_) if let Some(text) = dock_refusal => text,
            // The prompt already says how to dock.
            Err(_) if own_transport_waits() => "NO TRANSPORT ON THE BEAM",
            Err(ClampRefusal::JetsBroken) => "JETS BROKEN: CAN'T CLAMP ONTO ROCKS",
            Err(ClampRefusal::NoRockOnBeam) => "BEAM A ROCK TO DRILL IT, OR A THING TO TAKE IT",
        };
        notices.write(HudNotice {
            ship: press.ship,
            text: text.to_string(),
            color: colors::REFUSAL,
        });
    }
}

/// A ship clamped onto a rock with gas doesn't drill, and its player is told why, once each time it
/// clamps on. The ship learns of the gas from the authority, a moment after it clamped on.
fn explain_gas_under_clamps(
    views: Query<&PlayerView>,
    ships: Query<(&Clamp, &Survey), Without<ShipInactive>>,
    mut told: Local<EntityHashMap<Entity>>,
    mut notices: MessageWriter<HudNotice>,
) {
    let clamped_rock = |ship| match ships.get(ship).ok()?.0 {
        Clamp::Clamped { weld, .. } => Some(weld.base),
        Clamp::Open
        | Clamp::Approaching { .. }
        | Clamp::Gripping { .. }
        | Clamp::Releasing { .. } => None,
    };
    told.retain(|&ship, rock| clamped_rock(ship) == Some(*rock));
    for view in &views {
        let Some(rock) = clamped_rock(view.ship) else {
            continue;
        };
        let has_gas = ships
            .get(view.ship)
            .is_ok_and(|(_, survey)| matches!(survey.finding_in(rock), Some(Finding::Gas(_))));
        if has_gas && told.insert(view.ship, rock).is_none() {
            notices.write(HudNotice {
                ship: view.ship,
                text: format!("{} IN THIS ROCK: A DRILL CAN'T CATCH GAS", ui::ETHRINE_NAME),
                color: ETHRINE_COLOR,
            });
        }
    }
}

/// Using a rig that sets none says why in the HUD, by the sim's own rule ([`rig_spot`]).
fn explain_refused_rigs(
    mut uses: MessageReader<ItemUsed>,
    mut notices: MessageWriter<HudNotice>,
    config: Res<MachineConfig>,
    spatial: SpatialQuery,
    rocks: RigRocks,
    ships: Query<(&Position, &Turret, &Hold, &Survey), Without<ShipInactive>>,
) {
    for used in uses.read() {
        let Some(kind) = RigKind::of_item(used.kind) else {
            continue;
        };
        let Ok((position, turret, hold, survey)) = ships.get(used.ship) else {
            continue;
        };
        let refusal = rig_spot(
            &config, kind, &spatial, &rocks, used.ship, position.0, turret, hold, survey,
        )
        .err();
        let text = match refusal {
            None => continue,
            Some(RigRefusal::NoRig) => "NO RIG IN THE HOLD".to_string(),
            Some(RigRefusal::NoRockInReach) => {
                format!(
                    "AIM AT A ROCK WITHIN {} TO SET THE RIG",
                    units::length(config.reach)
                )
            }
            Some(RigRefusal::NoSubstances) => NOTHING_TO_DRILL.to_string(),
            Some(RigRefusal::WrongSubstances) => only_presses_brack(),
        };
        notices.write(HudNotice {
            ship: used.ship,
            text,
            color: colors::REFUSAL,
        });
    }
}

/// The boom a ship's bit runs out on: a unit-long rod along Y, from its origin.
#[derive(Resource)]
struct BoomAssets {
    mesh: Handle<Mesh>,
    material: Handle<SceneMaterial>,
}

fn create_boom_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    scene_buffers: Res<SceneBuffers>,
) {
    let mesh = Cylinder::new(0.06, 1.0)
        .mesh()
        .resolution(8)
        .build()
        .translated_by(Vec3::Y * 0.5);
    let material = StandardMaterial {
        base_color: Color::srgb(0.13, 0.13, 0.15),
        perceptual_roughness: 0.5,
        ..default()
    };
    commands.insert_resource(BoomAssets {
        mesh: meshes.add(mesh),
        material: materials.add(scene_material(&scene_buffers, material, SightFog::Fogged)),
    });
}

/// A rig's bit, a child of the rig.
#[derive(Component, Default)]
struct RigBit {
    next_dust_secs: f32,
}

/// A rig's beacon, a child of the rig, turning while it drills.
#[derive(Component)]
struct RigBeacon;

/// A light a drilling rig shines, on a `LightPool` child of it; off while it is loose.
#[derive(Component, Clone, Copy, Debug)]
enum RigLight {
    /// The beacon's amber light, swept round with it.
    Beacon,
    /// The floodlights on the rock round the bit.
    Flood,
    /// The hopper's glow, in its substances' colour.
    Hopper,
    /// The bed of a compressing rig's press, brighter the more is on it, flashing as it presses.
    Press,
}

/// Where the parts of a kind of rig are, in its frame (m).
struct RigLayout {
    base: Model,
    /// Where the bit leaves its guide, on the y axis.
    bit_seat: f32,
    beacon_seat: Vec3,
    /// The middle of the window over its store.
    hopper_at: Vec2,
}

impl RigLayout {
    fn of(kind: RigKind) -> Self {
        match kind {
            RigKind::Mining => Self {
                base: Model::RigBase,
                bit_seat: RIG_BIT_SEAT,
                beacon_seat: RIG_BEACON_SEAT,
                hopper_at: Vec2::new(0.45, 0.43),
            },
            RigKind::Compressing => Self {
                base: Model::CompressingRigBase,
                bit_seat: COMPRESSING_RIG_BIT_SEAT,
                beacon_seat: COMPRESSING_RIG_BEACON_SEAT,
                hopper_at: Vec2::new(0.69, -0.4),
            },
        }
    }
}

/// A compressing rig pressed a unit of pressed Brack: its sound (`audio`).
#[derive(Message, Clone, Copy)]
pub struct RigPressed {
    pub rig: Entity,
    pub at: Vec2,
}

/// How a compressing rig's press is drawn now.
#[derive(Component, Default)]
struct PressLook {
    /// The Brack in its store when it was last drawn: fewer now means it has pressed.
    brack: u32,
    /// How far (0..1) the jaws have closed.
    closed: f32,
    /// Seconds since it last pressed, if it has lately.
    pressed_secs: Option<f32>,
}

/// One of the two jaws of a press, a child of its rig: the right one (`1`) or the left (`-1`).
#[derive(Component)]
struct RigJaw {
    side: f32,
}

/// On `Machine`, as that says which kind of rig it is.
fn add_rig_visuals(
    add: On<Add<Machine>>,
    machines: Query<&Machine>,
    models: Res<Models>,
    mut commands: Commands,
) {
    let Ok(machine) = machines.get(add.entity) else {
        return;
    };
    let MachineKind::Rig(kind) = machine.kind else {
        return;
    };
    let layout = RigLayout::of(kind);
    let mut rig = commands.entity(add.entity);
    models.insert_visuals(layout.base, &mut rig, None);
    match kind {
        RigKind::Mining => {}
        RigKind::Compressing => add_press(&mut rig, &models),
    }
    rig.with_children(|parent| {
        let mut bit = parent.spawn((
            RigBit::default(),
            Transform::from_xyz(0.0, layout.bit_seat, 0.0).with_scale(Vec3::splat(RIG_BIT_SCALE)),
            Visibility::default(),
        ));
        models.insert_visuals(Model::RigBit, &mut bit, None);
        let mut beacon = parent.spawn((
            RigBeacon,
            Transform::from_translation(layout.beacon_seat),
            Visibility::default(),
        ));
        models.insert_visuals(Model::RigBeacon, &mut beacon, None);
        // Off until `run_rig_lights` sees it drill.
        let off = |light: LightPool| LightPool {
            brightness: 0.0,
            ..light
        };
        parent.spawn((RigLight::Beacon, off(BEACON_LIGHT)));
        parent.spawn((
            RigLight::Flood,
            off(FLOOD_LIGHT),
            Transform::from_xyz(0.0, layout.bit_seat - FLOOD_LIGHT_REACH, 0.0),
        ));
        parent.spawn((
            RigLight::Hopper,
            off(LightPool {
                radius: HOPPER_LIGHT_RADIUS,
                brightness: HOPPER_LIGHT_BRIGHTNESS,
                color: LinearRgba::BLACK,
            }),
            Transform::from_translation(layout.hopper_at.extend(0.0)),
        ));
    });
}

/// The jaws of a compressing `rig`'s press and the light on its bed.
fn add_press(rig: &mut EntityCommands, models: &Models) {
    rig.insert(PressLook::default());
    rig.with_children(|parent| {
        for side in [1.0, -1.0] {
            let turn = if side > 0.0 { 0.0 } else { PI };
            let mut jaw = parent.spawn((
                RigJaw { side },
                jaw_place(side, 0.0).with_rotation(Quat::from_rotation_z(turn)),
                Visibility::default(),
            ));
            models.insert_visuals(Model::CompressingRigJaw, &mut jaw, None);
        }
        parent.spawn((
            RigLight::Press,
            LightPool {
                radius: PRESS_LIGHT_RADIUS,
                brightness: 0.0,
                color: LinearRgba::BLACK,
            },
            Transform::from_translation(COMPRESSING_RIG_PRESS_AT.extend(0.0)),
        ));
    });
}

/// Where the jaw on `side` is, `closed` (0..1) so far.
fn jaw_place(side: f32, closed: f32) -> Transform {
    let gap = JAW_GAP.0.lerp(JAW_GAP.1, closed);
    let at = COMPRESSING_RIG_PRESS_AT + Vec2::X * side * gap;
    Transform::from_translation(at.extend(0.0))
}

impl PressLook {
    /// Follows the `brack` in the store, which fill the press to `fill` (0..1), for `secs`.
    /// Returns whether it has just pressed.
    fn advance(&mut self, brack: u32, fill: f32, secs: f32) -> bool {
        let presses = brack < self.brack;
        self.brack = brack;
        self.pressed_secs = if presses {
            Some(0.0)
        } else {
            self.pressed_secs
                .map(|pressed_secs| pressed_secs + secs)
                .filter(|pressed_secs| *pressed_secs < PRESS_FLASH_SECS)
        };
        self.closed = match self.pressed_secs {
            Some(pressed_secs) if pressed_secs < PRESS_SHUT_SECS => 1.0,
            Some(_) | None => {
                let wanted = fill.min(1.0) * JAWS_BEFORE_PRESSING;
                self.closed + (wanted - self.closed) * (1.0 - (-JAW_SPEED * secs).exp())
            }
        };
        presses
    }

    fn light(&self, fill: f32) -> LightPool {
        let (idle, filled, flash) = PRESS_LIGHT_BRIGHTNESS;
        let flash_left = self
            .pressed_secs
            .map_or(0.0, |pressed_secs| 1.0 - pressed_secs / PRESS_FLASH_SECS);
        LightPool {
            radius: PRESS_LIGHT_RADIUS,
            brightness: idle + filled * fill + flash * flash_left.powi(2),
            color: substance_light(SubstanceKind::Pressed),
        }
    }
}

/// Moves the jaws of each compressing rig with what is in its store. A loose one's stop.
fn run_presses(
    time: Res<Time>,
    config: Res<RigConfig>,
    mut rigs: Query<(
        Entity,
        &Rig,
        &Machine,
        &GlobalTransform,
        &mut PressLook,
        &Children,
    )>,
    mut jaws: Query<(&RigJaw, &mut Transform)>,
    mut pressed: MessageWriter<RigPressed>,
) {
    for (entity, rig, machine, rig_transform, mut look, children) in &mut rigs {
        if !machine.is_working() {
            continue;
        }
        let brack = rig.store.units_of(SubstanceKind::Brack);
        let fill = config.press_fill(&rig.store);
        if look.advance(brack, fill, time.delta_secs()) {
            pressed.write(RigPressed {
                rig: entity,
                at: rig_transform.translation().truncate(),
            });
        }
        for &child in children {
            if let Ok((jaw, mut transform)) = jaws.get_mut(child) {
                transform.translation = jaw_place(jaw.side, look.closed).translation;
            }
        }
    }
}

/// A drilling rig's lights: the beacon turns and sweeps its light round, the lamps glow (the
/// running lamps chase by their blink, `models`), the hopper in its substances' colour. A loose
/// rig's are off and its beacon stands still.
#[allow(clippy::type_complexity)]
fn run_rig_lights(
    time: Res<Time>,
    models: Res<Models>,
    config: Res<RigConfig>,
    rigs: Query<(&Machine, &Rig, Option<&PressLook>, &Children)>,
    deposits: Query<&SubstanceDeposit>,
    mut beacons: Query<(&mut Transform, &Children), With<RigBeacon>>,
    mut lamps: Query<(
        &ModelLamp,
        &mut Visibility,
        &mut MeshMaterial3d<SceneMaterial>,
    )>,
    mut lights: Query<(&RigLight, &mut LightPool, &mut Transform), Without<RigBeacon>>,
) {
    let beacon_angle = time.elapsed_secs() * BEACON_SPIN;
    for (machine, rig, press, children) in &rigs {
        let MachineKind::Rig(kind) = machine.kind else {
            continue;
        };
        let layout = RigLayout::of(kind);
        let (drilling, deposit) = match machine.state {
            MachineState::OnRock { weld, .. } => (
                true,
                deposits.get(weld.base).ok().map(|deposit| deposit.kind),
            ),
            MachineState::Floating | MachineState::Loose => (false, None),
        };
        // What its hopper holds, and the look of the rim round it if that depends on the rock.
        let (substances, hopper) = match kind {
            RigKind::Mining => (
                deposit.map(DepositKind::substance),
                deposit.and_then(|kind| models.rig_hopper(kind)),
            ),
            RigKind::Compressing => (Some(SubstanceKind::Pressed), None),
        };
        switch_rig_lamps(&mut lamps, children, drilling, hopper);
        for &child in children {
            if let Ok((mut transform, beacon_children)) = beacons.get_mut(child) {
                if drilling {
                    transform.rotation = Quat::from_rotation_z(beacon_angle);
                }
                switch_rig_lamps(&mut lamps, beacon_children, drilling, hopper);
            }
            let Ok((light, mut pool, mut transform)) = lights.get_mut(child) else {
                continue;
            };
            let wanted = match light {
                RigLight::Beacon => {
                    let reach = Vec2::from_angle(beacon_angle) * BEACON_LIGHT_REACH;
                    transform.translation = (layout.beacon_seat.truncate() + reach).extend(0.0);
                    BEACON_LIGHT
                }
                RigLight::Flood => FLOOD_LIGHT,
                RigLight::Hopper => LightPool {
                    radius: HOPPER_LIGHT_RADIUS,
                    brightness: HOPPER_LIGHT_BRIGHTNESS,
                    color: substances.map_or(LinearRgba::BLACK, substance_light),
                },
                RigLight::Press => {
                    let Some(press) = press else { continue };
                    press.light(config.press_fill(&rig.store))
                }
            };
            *pool = if drilling {
                wanted
            } else {
                LightPool {
                    brightness: 0.0,
                    ..wanted
                }
            };
        }
    }
}

/// Shows or hides the model lamps among `children`, and gives the hopper rim `hopper`.
fn switch_rig_lamps(
    lamps: &mut Query<(
        &ModelLamp,
        &mut Visibility,
        &mut MeshMaterial3d<SceneMaterial>,
    )>,
    children: &Children,
    on: bool,
    hopper: Option<&Handle<SceneMaterial>>,
) {
    let visibility = if on {
        Visibility::Inherited
    } else {
        Visibility::Hidden
    };
    for &child in children {
        let Ok((lamp, mut lamp_visibility, mut material)) = lamps.get_mut(child) else {
            continue;
        };
        lamp_visibility.set_if_neq(visibility);
        if lamp.is_hopper()
            && let Some(hopper) = hopper
            && material.0 != *hopper
        {
            material.0 = hopper.clone();
        }
    }
}

/// While its rig drills, a bit spins and plunges in and out past its seat, throwing dust
/// at the rock; a loose rig's bit stands still, pulled in.
fn run_rig_bits(
    time: Res<Time>,
    hit_assets: Res<HitAssets>,
    rigs: Query<(&Machine, &GlobalTransform, Option<&Propagate<RenderLayers>>), With<Rig>>,
    mut bits: Query<(&mut RigBit, &ChildOf, &mut Transform)>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs();
    for (mut bit, child_of, mut transform) in &mut bits {
        let Ok((rig, rig_transform, layers)) = rigs.get(child_of.parent()) else {
            continue;
        };
        let MachineKind::Rig(kind) = rig.kind else {
            continue;
        };
        let bit_seat = RigLayout::of(kind).bit_seat;
        if !rig.is_working() {
            transform.translation.y = bit_seat;
            continue;
        }
        let phase = (now / RIG_PLUNGE_SECS * TAU).sin() * 0.5 + 0.5;
        let plunge = RIG_PLUNGE.0 + (RIG_PLUNGE.1 - RIG_PLUNGE.0) * phase;
        transform.translation.y = bit_seat - plunge;
        transform.rotation = Quat::from_rotation_y(now * BIT_SPIN);
        if now >= bit.next_dust_secs
            && let Some(Propagate(layers)) = layers
        {
            bit.next_dust_secs = now + DUST_SECS;
            let down = rig_transform.rotation() * Vec3::NEG_Y;
            let bite = rig_transform.translation() + down * -bit_seat;
            spawn_drill_dust(
                &mut commands,
                &hit_assets,
                bite.truncate(),
                -down.truncate(),
                (now * 1000.0) as u32 ^ child_of.parent().to_bits() as u32,
                layers.clone(),
            );
        }
    }
}

/// How a ship's drill is drawn now: its arms and bit, on their way to where the sim's
/// [`Clamp`] has them ([`clamp_pose`]), so letting go mid-way pulls back from where they
/// are.
#[derive(Component, Default)]
struct ShipDrillLook {
    /// How far along the clamp arms are: 0 folded under the hull, [`ARMS_OPEN`] held wide
    /// open, 1 gripping the rock.
    arms: f32,
    /// How far the bit is out: 0 in the nose, 1 bitten into the rock.
    bit: f32,
    next_dust_secs: f32,
}

/// A ship's bit, a child of the ship.
#[derive(Component)]
struct ShipDrillBit;

/// The boom a ship's bit runs out on, a child of the ship.
#[derive(Component)]
struct ShipDrillBoom;

/// A part of one of a ship's two clamp arms, a child of the ship.
#[derive(Component, Clone, Copy)]
struct ClampArmPart {
    /// `1` for the arm on the right (`+X`), `-1` for the left.
    side: f32,
    segment: ArmSegment,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArmSegment {
    UpperArm,
    Forearm,
}

fn add_ship_drill_visuals(
    add: On<Add<Clamp>>,
    models: Res<Models>,
    boom: Res<BoomAssets>,
    mut commands: Commands,
) {
    let mut ship = commands.entity(add.entity);
    ship.insert(ShipDrillLook::default());
    ship.with_children(|parent| {
        let mut bit = parent.spawn((ShipDrillBit, Transform::default(), Visibility::Hidden));
        models.insert_visuals(Model::RigBit, &mut bit, None);
        parent.spawn((
            ShipDrillBoom,
            Mesh3d(boom.mesh.clone()),
            MeshMaterial3d(boom.material.clone()),
            Transform::default(),
            Visibility::Hidden,
        ));
        for side in [-1.0, 1.0] {
            for (segment, model) in [
                (ArmSegment::UpperArm, Model::ClampUpperArm),
                (ArmSegment::Forearm, Model::ClampForearm),
            ] {
                let mut part = parent.spawn((
                    ClampArmPart { side, segment },
                    Transform::default(),
                    Visibility::Hidden,
                ));
                models.insert_visuals(model, &mut part, None);
            }
        }
    });
}

/// Where along their way ([`ShipDrillLook::arms`]) the clamp arms are held wide open.
const ARMS_OPEN: f32 = 0.5;
/// How fast (1/s) the arms move along their way: slowly while they unfold or fold back, so
/// the eye can follow, and quickly between open and gripping, to keep up with the sim's
/// `grip_ticks` and `release_ticks`.
const ARMS_FOLD_RATE: f32 = 0.7;
const ARMS_GRIP_RATE: f32 = 2.5;

/// Where the arms are along their way ([`ShipDrillLook::arms`]) and how far the bit is out
/// (`0..=1`) for the sim's `clamp` at `tick`: the arms open wide while the ship flies in and
/// close on the rock, then the bit runs in, if there is something to drill. The bit pulls out
/// before the arms let go. They fold once the ship is free.
fn clamp_pose(
    clamp: &Clamp,
    tick: u64,
    config: &ClampConfig,
    drill_config: &DrillConfig,
) -> (f32, f32) {
    let share = |ticks: u64, of: u32| (ticks as f32 / of.max(1) as f32).clamp(0.0, 1.0);
    let left = |until_tick: u64, of: u32| share(until_tick.saturating_sub(tick), of);
    let gripping = |share: f32| ARMS_OPEN.lerp(1.0, share);
    match *clamp {
        Clamp::Open => (0.0, 0.0),
        Clamp::Approaching { .. } => (ARMS_OPEN, 0.0),
        Clamp::Gripping { until_tick, .. } => {
            (gripping(1.0 - left(until_tick, config.grip_ticks)), 0.0)
        }
        Clamp::Clamped { drill, .. } => {
            let bit = match drill {
                Drill::Idle => 0.0,
                Drill::Drilling { since_tick } => {
                    share(tick.saturating_sub(since_tick), drill_config.spin_up_ticks)
                }
                Drill::Retracting { until_tick, .. } => {
                    left(until_tick, drill_config.retract_ticks)
                }
            };
            (1.0, bit)
        }
        Clamp::Releasing { until_tick, .. } => {
            (gripping(left(until_tick, config.release_ticks)), 0.0)
        }
    }
}

/// How high (m) a ship's clamp arms swing: under the hull, which stands on the plane, so
/// folded arms are hidden from above, and nothing on the ship is in their way.
const CLAMP_ARM_Z: f32 = -0.12;
/// Where a clamp arm's shoulder is: this far (m) out from the ship's middle and back from
/// its nose.
const CLAMP_SHOULDER: Vec2 = Vec2::new(0.3, 0.5);
/// How far (m) out from the ship's middle a clamp arm grips, the widest first: further in
/// where the rock is too narrow or falls away too steeply.
const CLAMP_GRIP_SPREADS: [f32; 3] = [0.85, 0.6, 0.35];
/// How far (m) a claw's grip is into the rock's face, and how far past where the face is
/// ahead of the nose an arm still reaches for it.
const CLAMP_GRIP_DEPTH: f32 = 0.04;
const CLAMP_GRIP_REACH: f32 = 0.6;

/// Where a ship's clamp arm on `side` has its shoulder, in the ship's frame.
fn shoulder(stats: &ShipStats, side: f32) -> Vec2 {
    let nose = stats.bounds().max.y;
    Vec2::new(side * CLAMP_SHOULDER.x, nose - CLAMP_SHOULDER.y)
}

/// Where a clamp arm on `side` grips, in the ship's frame: on the face of the rock with this
/// cross-section that `weld` holds the ship to. `surface` is how far ahead the rock's face is at
/// the ship's middle: without a rock to feel for, the arm grips there.
fn clamp_grip(rock: Option<(&CrossSection, &Weld)>, side: f32, surface: f32) -> Vec2 {
    let face = rock.and_then(|(section, weld)| {
        let turn = Rot2::radians(weld.angle);
        CLAMP_GRIP_SPREADS.into_iter().find_map(|spread| {
            let abreast = Vec2::X * side * spread;
            let ahead = section
                .parts()
                .iter()
                .filter_map(|part| {
                    distance_to_outline(part, weld.anchor + turn * abreast, turn * Vec2::Y)
                })
                .min_by(f32::total_cmp)?;
            (ahead < surface + CLAMP_GRIP_REACH).then_some(abreast + Vec2::Y * ahead)
        })
    });
    let face = face.unwrap_or(Vec2::new(side * CLAMP_GRIP_SPREADS[0], surface));
    face + Vec2::Y * CLAMP_GRIP_DEPTH
}

/// How far from `origin`, outside it, along the unit vector `direction` the convex
/// counter-clockwise `outline` begins, if it lies that way.
fn distance_to_outline(outline: &[Vec2], origin: Vec2, direction: Vec2) -> Option<f32> {
    let (mut enters, mut leaves) = (0.0_f32, f32::INFINITY);
    for (index, &corner) in outline.iter().enumerate() {
        let edge = outline[(index + 1) % outline.len()] - corner;
        // How far outside this edge the origin is, and how fast the ray gets inside.
        let outside = edge.perp_dot(corner - origin);
        let inwards = edge.perp_dot(direction);
        if inwards.abs() < 1e-6 {
            if outside > 0.0 {
                return None;
            }
        } else if inwards > 0.0 {
            enters = enters.max(outside / inwards);
        } else {
            leaves = leaves.min(outside / inwards);
        }
    }
    (enters <= leaves && leaves.is_finite()).then_some(enters)
}

/// The joint angles (rad, counter-clockwise) of a clamp arm: its upper arm's from the
/// ship's `+Y`, and its forearm's from the upper arm.
#[derive(Clone, Copy)]
struct ArmAngles {
    upper: f32,
    forearm: f32,
}

impl ArmAngles {
    /// Under the hull: the upper arm back along it, the forearm forward again.
    fn folded(side: f32) -> Self {
        Self {
            upper: -side * (PI - 0.1),
            forearm: side * 2.95,
        }
    }

    /// Wide open: the upper arm straight out to the side, the forearm ahead, its claw short
    /// of the rock's face.
    fn open(side: f32) -> Self {
        Self {
            upper: -side * 1.85,
            forearm: side * 1.7,
        }
    }

    /// `arms` along the way from folded through open to `grip` ([`ShipDrillLook::arms`]),
    /// starting and stopping gently.
    fn along(arms: f32, side: f32, grip: Self) -> Self {
        let (from, to, share) = if arms < ARMS_OPEN {
            (Self::folded(side), Self::open(side), arms / ARMS_OPEN)
        } else {
            let share = (arms - ARMS_OPEN) / (1.0 - ARMS_OPEN);
            (Self::open(side), grip, share)
        };
        let share = share.smoothstep(0.0, 1.0);
        Self {
            upper: from.upper.lerp(to.upper, share),
            forearm: from.forearm.lerp(to.forearm, share),
        }
    }
}

/// The angle (rad) between the upper arm of a two-part arm and the straight line to what it
/// reaches for, `distance` (m) away: none with the arm stretched out.
pub(crate) fn angle_at_shoulder(distance: f32, upper: f32, forearm: f32) -> f32 {
    let distance = distance.clamp((upper - forearm).abs() + 0.01, upper + forearm - 0.01);
    ((upper * upper + distance * distance - forearm * forearm) / (2.0 * upper * distance)).acos()
}

/// The joint angles of a clamp arm with its claw at `grip`: the elbow bends outwards, away
/// from the bit.
fn reach_for(shoulder: Vec2, grip: Vec2, side: f32) -> ArmAngles {
    let (upper, fore) = (CLAMP_UPPER_ARM_LENGTH, CLAMP_FOREARM_LENGTH);
    let upper_angle = Vec2::Y.angle_to(grip - shoulder)
        - side * angle_at_shoulder(shoulder.distance(grip), upper, fore);
    let elbow = shoulder + Vec2::from_angle(upper_angle).rotate(Vec2::Y) * upper;
    let fore_angle = Vec2::Y.angle_to(grip - elbow);
    ArmAngles {
        upper: upper_angle,
        forearm: Rot2::radians(fore_angle - upper_angle).as_radians(),
    }
}

/// Opens each ship's clamp arms and closes them on the rock, runs its bit out of the nose into the
/// rock, spins it while it drills and throws dust; pulls both back as it releases.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn run_ship_drills(
    time: Res<Time>,
    tick: Res<SimTick>,
    config: Res<ClampConfig>,
    drill_config: Res<DrillConfig>,
    hit_assets: Res<HitAssets>,
    mut ships: Query<(
        Entity,
        &Clamp,
        &ShipStats,
        &mut ShipDrillLook,
        &GlobalTransform,
        Option<&Propagate<RenderLayers>>,
    )>,
    rocks: Query<&CrossSection, With<Asteroid>>,
    mut parts: ParamSet<(
        Query<(&ChildOf, &mut Transform, &mut Visibility), With<ShipDrillBit>>,
        Query<(&ChildOf, &mut Transform, &mut Visibility), With<ShipDrillBoom>>,
        Query<(&ChildOf, &ClampArmPart, &mut Transform, &mut Visibility)>,
    )>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs();
    let ease = 1.0 - (-12.0 * time.delta_secs()).exp();
    for (ship, clamp, stats, mut look, ship_transform, layers) in &mut ships {
        let (arms, bit) = clamp_pose(clamp, tick.0, &config, &drill_config);
        let arms_rate = if look.arms > ARMS_OPEN {
            ARMS_GRIP_RATE
        } else {
            ARMS_FOLD_RATE
        };
        look.arms = look.arms.move_towards(arms, arms_rate * time.delta_secs());
        look.bit += (bit - look.bit) * ease;
        let shown = |amount: f32| {
            if amount > 0.01 {
                Visibility::Inherited
            } else {
                Visibility::Hidden
            }
        };
        let nose = stats.bounds().max.y;
        // The rock's face, square ahead of the nose once clamped.
        let surface = nose + config.gap;

        // The bit and its boom, straight out of the nose.
        let bit_length = RIG_BIT_LENGTH * SHIP_BIT_SCALE;
        let tip = nose + (config.gap + BITE_DEPTH) * look.bit;
        let base = tip - bit_length;
        let spinning = clamp.drill().bites(tick.0, &drill_config);
        let spin = if spinning { now * BIT_SPIN } else { 0.0 };
        for (child_of, mut transform, mut visibility) in &mut parts.p0() {
            if child_of.parent() != ship {
                continue;
            }
            visibility.set_if_neq(shown(look.bit));
            *transform = Transform::from_xyz(0.0, base, 0.0)
                // The bit lies along -Y: turned round, out of the nose.
                .with_rotation(Quat::from_rotation_z(PI) * Quat::from_rotation_y(spin))
                .with_scale(Vec3::splat(SHIP_BIT_SCALE));
        }
        for (child_of, mut transform, mut visibility) in &mut parts.p1() {
            if child_of.parent() != ship {
                continue;
            }
            visibility.set_if_neq(shown(look.bit));
            let from = nose * 0.5;
            *transform = Transform::from_xyz(0.0, from, 0.0).with_scale(Vec3::new(
                1.0,
                (base - from).max(0.01),
                1.0,
            ));
        }

        // The arms: out from under the hull, wide open, then closing on the rock's face.
        let rock = clamp
            .weld()
            .and_then(|weld| Some((rocks.get(weld.base).ok()?, weld)));
        for (child_of, part, mut transform, mut visibility) in &mut parts.p2() {
            if child_of.parent() != ship {
                continue;
            }
            visibility.set_if_neq(shown(look.arms));
            let side = part.side;
            let shoulder = shoulder(stats, side);
            let grip = reach_for(shoulder, clamp_grip(rock, side, surface), side);
            let ArmAngles { upper, forearm } = ArmAngles::along(look.arms, side, grip);
            *transform = match part.segment {
                ArmSegment::UpperArm => Transform::from_translation(shoulder.extend(CLAMP_ARM_Z))
                    .with_rotation(Quat::from_rotation_z(upper)),
                ArmSegment::Forearm => {
                    let elbow =
                        shoulder + Vec2::from_angle(upper).rotate(Vec2::Y) * CLAMP_UPPER_ARM_LENGTH;
                    Transform::from_translation(elbow.extend(CLAMP_ARM_Z))
                        .with_rotation(Quat::from_rotation_z(upper + forearm))
                }
            };
        }

        if spinning
            && now >= look.next_dust_secs
            && let Some(Propagate(layers)) = layers
        {
            look.next_dust_secs = now + DUST_SECS;
            let forward = (ship_transform.rotation() * Vec3::Y).truncate();
            let bite = ship_transform.translation().truncate() + forward * surface;
            spawn_drill_dust(
                &mut commands,
                &hit_assets,
                bite,
                -forward,
                (now * 1000.0) as u32 ^ ship.to_bits() as u32,
                layers.clone(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clamp_arm_grips_the_face_of_a_slanted_rock() {
        // Its face falls back 0.3 m per metre to the right, 2 m ahead of the ship's middle.
        let outline = [
            Vec2::new(-4.0, 0.8),
            Vec2::new(4.0, 3.2),
            Vec2::new(4.0, 8.0),
            Vec2::new(-4.0, 8.0),
        ];
        let weld = Weld {
            base: Entity::PLACEHOLDER,
            anchor: Vec2::ZERO,
            angle: 0.0,
        };
        for side in [-1.0, 1.0] {
            let grip = clamp_grip(Some((&CrossSection::convex(&outline), &weld)), side, 2.0);
            let face = 2.0 + 0.3 * grip.x;
            assert!((grip.y - face - CLAMP_GRIP_DEPTH).abs() < 1e-4, "{grip}");

            let shoulder = Vec2::new(side * CLAMP_SHOULDER.x, 1.0);
            let ArmAngles { upper, forearm } = reach_for(shoulder, grip, side);
            let along = |angle: f32| Vec2::from_angle(angle).rotate(Vec2::Y);
            let claw = shoulder
                + along(upper) * CLAMP_UPPER_ARM_LENGTH
                + along(upper + forearm) * CLAMP_FOREARM_LENGTH;
            assert!(claw.distance(grip) < 1e-3, "{claw} misses {grip}");
        }
    }

    #[test]
    fn a_rock_beside_the_ray_is_not_ahead() {
        let outline = [
            Vec2::new(1.0, 1.0),
            Vec2::new(2.0, 1.0),
            Vec2::new(1.5, 2.0),
        ];
        assert_eq!(distance_to_outline(&outline, Vec2::ZERO, Vec2::Y), None);
        assert_eq!(
            distance_to_outline(&outline, Vec2::X * 1.5, Vec2::Y),
            Some(1.0)
        );
        assert_eq!(distance_to_outline(&outline, Vec2::X * 1.5, -Vec2::Y), None);
    }
}
