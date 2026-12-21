//! Mining on the client (`docs/PLAN.md` §6.2, §6.4): the drill a ship pushes into a vein,
//! mining rigs, and why a press of the drill button or a rig did nothing.
//!
//! A ship flying in to drill reaches its clamp arms (`Model::ClampUpperArm`,
//! `Model::ClampForearm`) out a little; clamped on, they unfold from its flanks and grip the
//! rock, then the rig's bit (`Model::RigBit`), smaller, runs out of its nose on a boom into
//! the rock and spins while it drills. Released, the bit pulls back, then the arms fold. A
//! rig's bit plunges in and out of its guide while it drills.
//! Both throw rock dust where they bite. Presentation only: the sim's `Drill` and
//! `MiningRig` say what happens.

use std::f32::consts::{PI, TAU};

use avian2d::prelude::{Position, SpatialQuery};
use bevy::{app::Propagate, camera::visibility::RenderLayers, prelude::*};
use kyper_sim::crystal::VeinRocks;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::hit::{HitAssets, ROCK_HIT_Z, spawn_chip_burst};
use crate::hud::HudNotice;
use crate::input::{DrillPressed, ItemUsed};
use crate::lighting::{SceneBuffers, SceneMaterial, SightFog, scene_material};
use crate::models::{
    CLAMP_FOREARM_LENGTH, CLAMP_UPPER_ARM_LENGTH, Model, Models, RIG_BIT_LENGTH, RIG_BIT_SEAT,
};

pub fn plugin(app: &mut App) {
    app.add_systems(Startup, create_boom_assets)
        .add_observer(add_rig_visuals)
        .add_observer(add_ship_drill_visuals)
        .add_systems(
            Update,
            (
                (explain_refused_drills, explain_refused_rigs).run_if(in_state(GameState::Match)),
                (run_ship_drills, run_rig_bits),
            ),
        );
}

/// Orange, like other refusals in the notice area.
const REFUSAL_COLOR: Color = Color::srgb(1.0, 0.6, 0.25);
/// How fast bits spin (rad/s).
const BIT_SPIN: f32 = 18.0;
/// A ship's bit, as a share of the rig's.
const SHIP_BIT_SCALE: f32 = 0.7;
/// How far (m) a biting bit's tip is in the rock past its surface.
const BITE_DEPTH: f32 = 0.35;
/// How far (m) a rig's bit plunges past its seat, at least and at most, and how long (s) a
/// plunge takes.
const RIG_PLUNGE: (f32, f32) = (0.15, 0.4);
const RIG_PLUNGE_SECS: f32 = 2.4;
/// A drill throws a puff of dust this often (s).
const DUST_SECS: f32 = 0.3;

/// A press of the drill button that starts nothing says why in the HUD, by the sim's own
/// rule ([`drill_spot`]). A press that aborts a drill says nothing.
fn explain_refused_drills(
    mut presses: MessageReader<DrillPressed>,
    mut notices: MessageWriter<HudNotice>,
    config: Res<DrillConfig>,
    hold_config: Res<HoldConfig>,
    rocks: DrillRocks,
    ships: Query<(&TractorBeam, &Hold, &Drill), Without<ShipInactive>>,
) {
    for press in presses.read() {
        let Ok((beam, hold, drill)) = ships.get(press.ship) else {
            continue;
        };
        if *drill != Drill::Idle {
            continue;
        }
        let text = match drill_spot(&config, &hold_config, &rocks, beam, hold) {
            Ok(_) => continue,
            Err(DrillRefusal::NoRockHeld) => "BEAM A VEIN, THEN DRILL".to_string(),
            Err(DrillRefusal::NoVeinHeld) => {
                "NO VEIN WHERE THE BEAM HOLDS: BEAM A GLOWING SEAM".to_string()
            }
            Err(DrillRefusal::HoldFull) => "HOLD FULL".to_string(),
        };
        notices.write(HudNotice {
            ship: press.ship,
            text,
            color: REFUSAL_COLOR,
        });
    }
}

/// Using a rig that sets none says why in the HUD, by the sim's own rule ([`rig_spot`]).
fn explain_refused_rigs(
    mut uses: MessageReader<ItemUsed>,
    mut notices: MessageWriter<HudNotice>,
    config: Res<RigConfig>,
    spatial: SpatialQuery,
    rocks: VeinRocks,
    ships: Query<(&Position, &Turret, &Hold), Without<ShipInactive>>,
) {
    for used in uses.read() {
        if used.kind != ItemKind::MiningRig {
            continue;
        }
        let Ok((position, turret, hold)) = ships.get(used.ship) else {
            continue;
        };
        let refusal = rig_spot(
            &config, &spatial, &rocks, used.ship, position.0, turret, hold,
        )
        .err();
        let text = match refusal {
            None => continue,
            Some(RigRefusal::NoRig) => "NO RIG IN THE HOLD".to_string(),
            Some(RigRefusal::NoRockInReach) => {
                format!("AIM AT A VEIN WITHIN {:.0} M TO SET THE RIG", config.reach)
            }
            Some(RigRefusal::NoVeinInReach) => {
                "NO VEIN THERE: SET THE RIG ON A GLOWING SEAM".to_string()
            }
        };
        notices.write(HudNotice {
            ship: used.ship,
            text,
            color: REFUSAL_COLOR,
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

fn add_rig_visuals(add: On<Add<MiningRig>>, models: Res<Models>, mut commands: Commands) {
    let mut rig = commands.entity(add.entity);
    models.insert_visuals(Model::RigBase, &mut rig, None);
    rig.with_children(|parent| {
        let mut bit = parent.spawn((
            RigBit::default(),
            Transform::from_xyz(0.0, RIG_BIT_SEAT, 0.0),
            Visibility::default(),
        ));
        models.insert_visuals(Model::RigBit, &mut bit, None);
    });
}

/// While its rig drills, a bit spins and plunges in and out past its seat, throwing dust
/// at the rock; a loose rig's bit stands still, pulled in.
fn run_rig_bits(
    time: Res<Time>,
    hit_assets: Res<HitAssets>,
    rigs: Query<(
        &MiningRig,
        &GlobalTransform,
        Option<&Propagate<RenderLayers>>,
    )>,
    mut bits: Query<(&mut RigBit, &ChildOf, &mut Transform)>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs();
    for (mut bit, child_of, mut transform) in &mut bits {
        let Ok((rig, rig_transform, layers)) = rigs.get(child_of.parent()) else {
            continue;
        };
        let drilling = match rig.state {
            RigState::Drilling { .. } => true,
            RigState::Loose => false,
        };
        if !drilling {
            transform.translation.y = RIG_BIT_SEAT;
            continue;
        }
        let phase = (now / RIG_PLUNGE_SECS * TAU).sin() * 0.5 + 0.5;
        let plunge = RIG_PLUNGE.0 + (RIG_PLUNGE.1 - RIG_PLUNGE.0) * phase;
        transform.translation.y = RIG_BIT_SEAT - plunge;
        transform.rotation = Quat::from_rotation_y(now * BIT_SPIN);
        if now >= bit.next_dust_secs
            && let Some(Propagate(layers)) = layers
        {
            bit.next_dust_secs = now + DUST_SECS;
            let down = rig_transform.rotation() * Vec3::NEG_Y;
            let bite = rig_transform.translation() + down * -RIG_BIT_SEAT;
            spawn_chip_burst(
                &mut commands,
                &hit_assets,
                bite.truncate().extend(ROCK_HIT_Z),
                -down.truncate(),
                1.0,
                (now * 1000.0) as u32 ^ child_of.parent().to_bits() as u32,
                layers.clone(),
            );
        }
    }
}

/// How a ship's drill is drawn now: its arms and bit, eased towards where the sim's
/// [`Drill`] has them ([`drill_pose`]), so an abort mid-way pulls back from where they
/// are.
#[derive(Component, Default)]
struct ShipDrillLook {
    /// How far the clamp arms are unfolded: 0 folded along the hull, 1 gripping the rock.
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
    add: On<Add<Drill>>,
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

/// How far the arms are unfolded and the bit is out (each `0..=1`) for the sim's `drill`
/// at `tick`: the arms reach out a little while the ship flies in, unfold and grip, then
/// the bit runs in; releasing, the bit pulls out first, then the arms fold.
fn drill_pose(drill: &Drill, tick: u64, config: &DrillConfig) -> (f32, f32) {
    let share = |ticks: u64, of: u32| (ticks as f32 / of.max(1) as f32).clamp(0.0, 1.0);
    match *drill {
        Drill::Idle => (0.0, 0.0),
        Drill::Approaching { .. } => (0.2, 0.0),
        Drill::Drilling { since_tick, .. } => {
            let clamped = tick.saturating_sub(since_tick);
            let arms = share(clamped, config.clamp_ticks);
            let bit = share(
                clamped.saturating_sub(config.clamp_ticks as u64),
                config.spin_up_ticks,
            );
            (arms, bit)
        }
        Drill::Releasing { until_tick, .. } => {
            let left = share(until_tick.saturating_sub(tick), config.release_ticks);
            ((2.0 * left).min(1.0), (2.0 * left - 1.0).max(0.0))
        }
    }
}

/// How high (m) a ship's clamp arms swing: on top of the bow (0.2 m tall), so they show.
const CLAMP_ARM_Z: f32 = 0.17;
/// How far (m) out from its shoulder, and past the rock's face, a clamp arm grips.
const CLAMP_GRIP: Vec2 = Vec2::new(0.2, 0.04);

/// Where a ship's clamp arm on `side` has its shoulder, in the ship's frame: on the bow's
/// tapering flank, a little behind the nose.
fn shoulder(stats: &ShipStats, side: f32) -> Vec2 {
    let nose = stats.bounds().max.y;
    let half_width = stats.bow().map_or(0.3, |(_, bow)| bow.size.x * 0.3);
    Vec2::new(side * half_width, nose - 0.3)
}

/// The angles (rad, counter-clockwise from `+Y`, in the ship's frame) of a clamp arm's
/// upper arm, and of its forearm relative to the upper arm, with the claw at `grip`: the
/// elbow bends outwards, away from the bit.
fn reach_for(shoulder: Vec2, grip: Vec2, side: f32) -> (f32, f32) {
    let (upper, fore) = (CLAMP_UPPER_ARM_LENGTH, CLAMP_FOREARM_LENGTH);
    let to_grip = grip - shoulder;
    let distance = to_grip
        .length()
        .clamp((upper - fore).abs() + 0.01, upper + fore - 0.01);
    let at_shoulder =
        ((upper * upper + distance * distance - fore * fore) / (2.0 * upper * distance)).acos();
    let upper_angle = Vec2::Y.angle_to(to_grip) - side * at_shoulder;
    let elbow = shoulder + Vec2::from_angle(upper_angle).rotate(Vec2::Y) * upper;
    let fore_angle = Vec2::Y.angle_to(grip - elbow);
    let relative = Rot2::radians(fore_angle - upper_angle).as_radians();
    (upper_angle, relative)
}

/// Unfolds each ship's clamp arms to grip the rock, runs its bit out of the nose into the
/// rock, spins it while it drills and throws dust; pulls both back as it releases.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn run_ship_drills(
    time: Res<Time>,
    tick: Res<SimTick>,
    config: Res<DrillConfig>,
    hit_assets: Res<HitAssets>,
    mut ships: Query<(
        Entity,
        &Drill,
        &ShipStats,
        &mut ShipDrillLook,
        &GlobalTransform,
        Option<&Propagate<RenderLayers>>,
    )>,
    mut parts: ParamSet<(
        Query<(&ChildOf, &mut Transform, &mut Visibility), With<ShipDrillBit>>,
        Query<(&ChildOf, &mut Transform, &mut Visibility), With<ShipDrillBoom>>,
        Query<(&ChildOf, &ClampArmPart, &mut Transform, &mut Visibility)>,
    )>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs();
    let ease = 1.0 - (-12.0 * time.delta_secs()).exp();
    for (ship, drill, stats, mut look, ship_transform, layers) in &mut ships {
        let (arms, bit) = drill_pose(drill, tick.0, &config);
        look.arms += (arms - look.arms) * ease;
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
        let surface = nose + config.clamp_gap;

        // The bit and its boom, straight out of the nose.
        let bit_length = RIG_BIT_LENGTH * SHIP_BIT_SCALE;
        let tip = nose + (config.clamp_gap + BITE_DEPTH) * look.bit;
        let base = tip - bit_length;
        let spinning = drill.bites(tick.0, &config);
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

        // The arms: from folded back along the flanks, out round to the rock's face.
        for (child_of, part, mut transform, mut visibility) in &mut parts.p2() {
            if child_of.parent() != ship {
                continue;
            }
            visibility.set_if_neq(shown(look.arms));
            let side = part.side;
            let shoulder = shoulder(stats, side);
            let grip = Vec2::new(shoulder.x + side * CLAMP_GRIP.x, surface + CLAMP_GRIP.y);
            let (grip_upper, grip_relative) = reach_for(shoulder, grip, side);
            // Folded: the upper arm back along the flank, the forearm forward along it.
            let (folded_upper, folded_relative) = (-side * (PI - 0.12), side * 2.8);
            let upper = folded_upper.lerp(grip_upper, look.arms);
            let relative = folded_relative.lerp(grip_relative, look.arms);
            *transform = match part.segment {
                ArmSegment::UpperArm => Transform::from_translation(shoulder.extend(CLAMP_ARM_Z))
                    .with_rotation(Quat::from_rotation_z(upper)),
                ArmSegment::Forearm => {
                    let elbow =
                        shoulder + Vec2::from_angle(upper).rotate(Vec2::Y) * CLAMP_UPPER_ARM_LENGTH;
                    Transform::from_translation(elbow.extend(CLAMP_ARM_Z))
                        .with_rotation(Quat::from_rotation_z(upper + relative))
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
            spawn_chip_burst(
                &mut commands,
                &hit_assets,
                bite.extend(ROCK_HIT_Z),
                -forward,
                1.0,
                (now * 1000.0) as u32 ^ ship.to_bits() as u32,
                layers.clone(),
            );
        }
    }
}
