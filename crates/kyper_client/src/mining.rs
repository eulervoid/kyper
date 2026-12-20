//! Mining on the client (`docs/PLAN.md` §6.2, §6.4): the drill a ship pushes into a vein,
//! mining rigs, and why a press of the drill button or a rig did nothing.
//!
//! A drilling ship shows the rig's bit (`Model::RigBit`), smaller, on a boom out along its
//! turret into the rock: it runs out while the drill bites in, spins while it drills and
//! pulls back as it retracts. A rig's bit plunges in and out of its guide while it drills.
//! Both throw rock dust where they bite. Presentation only: the sim's `Drill` and
//! `MiningRig` say what happens.

use std::f32::consts::TAU;

use avian2d::prelude::{LinearVelocity, Position, SpatialQuery};
use bevy::{app::Propagate, camera::visibility::RenderLayers, prelude::*};
use kyper_sim::crystal::VeinRocks;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::hit::{HitAssets, ROCK_HIT_Z, spawn_chip_burst};
use crate::hud::HudNotice;
use crate::input::{DrillPressed, ItemUsed};
use crate::lighting::{SceneBuffers, SceneMaterial, SightFog, scene_material};
use crate::models::{Model, Models, RIG_BIT_LENGTH, RIG_BIT_SEAT};

pub fn plugin(app: &mut App) {
    app.add_systems(Startup, create_boom_assets)
        .add_observer(add_rig_visuals)
        .add_observer(add_ship_drill_visuals)
        .add_systems(
            Update,
            (
                (explain_refused_drills, explain_refused_rigs).run_if(in_state(GameState::Match)),
                (run_ship_drill_bits, run_rig_bits),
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

/// A press of the drill button that anchors nothing says why in the HUD, by the sim's own
/// rule ([`drill_spot`]).
#[allow(clippy::type_complexity)]
fn explain_refused_drills(
    mut presses: MessageReader<DrillPressed>,
    mut notices: MessageWriter<HudNotice>,
    config: Res<DrillConfig>,
    hold_config: Res<HoldConfig>,
    spatial: SpatialQuery,
    rocks: VeinRocks,
    velocities: Query<&LinearVelocity>,
    ships: Query<
        (
            &Position,
            &LinearVelocity,
            &Turret,
            &ShipStats,
            &Hold,
            &Drill,
        ),
        Without<ShipInactive>,
    >,
) {
    for press in presses.read() {
        let Ok((position, velocity, turret, stats, hold, drill)) = ships.get(press.ship) else {
            continue;
        };
        if drill.is_anchored() {
            continue;
        }
        let refusal = drill_spot(
            &config,
            &hold_config,
            &spatial,
            &rocks,
            |rock| {
                velocities
                    .get(rock)
                    .map_or(Vec2::ZERO, |velocity| velocity.0)
            },
            press.ship,
            position.0,
            velocity.0,
            turret,
            stats,
            hold,
        )
        .err();
        let text = match refusal {
            None => continue,
            Some(DrillRefusal::NoRockInReach) => format!(
                "AIM AT A VEIN WITHIN {:.0} M OF THE HULL TO DRILL",
                config.reach
            ),
            Some(DrillRefusal::NoVeinInReach) => "NO VEIN THERE: AIM AT A GLOWING SEAM".to_string(),
            Some(DrillRefusal::TooFast) => "TOO FAST TO ANCHOR: SLOW DOWN".to_string(),
            Some(DrillRefusal::HoldFull) => "HOLD FULL".to_string(),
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

/// A ship's drill: its boom and bit, a child of the ship, hidden while the drill is idle.
#[derive(Component, Default)]
struct ShipDrillBit {
    /// How far out (m) the tip is past the hull now, eased towards where it should be.
    extension: f32,
    /// Which way it points, in the ship's frame: at the bite while anchored, and on
    /// that way while it pulls back in.
    direction: Vec2,
    next_dust_secs: f32,
}

#[derive(Component)]
struct ShipDrillBoom;

fn add_ship_drill_visuals(
    add: On<Add<Drill>>,
    models: Res<Models>,
    boom: Res<BoomAssets>,
    mut commands: Commands,
) {
    commands.entity(add.entity).with_children(|parent| {
        let mut bit = parent.spawn((
            ShipDrillBit::default(),
            Transform::default(),
            Visibility::Hidden,
        ));
        models.insert_visuals(Model::RigBit, &mut bit, None);
        parent.spawn((
            ShipDrillBoom,
            Mesh3d(boom.mesh.clone()),
            MeshMaterial3d(boom.material.clone()),
            Transform::default(),
            Visibility::Hidden,
        ));
    });
}

/// Runs each ship's bit out to where its drill bites the rock while it bites in, spins it
/// while it drills and throws dust, and pulls it back as it retracts.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn run_ship_drill_bits(
    time: Res<Time>,
    tick: Res<SimTick>,
    config: Res<DrillConfig>,
    hit_assets: Res<HitAssets>,
    ships: Query<(
        Entity,
        &Drill,
        &ShipStats,
        &GlobalTransform,
        Option<&Propagate<RenderLayers>>,
    )>,
    rocks: Query<&GlobalTransform, With<Asteroid>>,
    mut bits: Query<
        (&mut ShipDrillBit, &ChildOf, &mut Transform, &mut Visibility),
        Without<ShipDrillBoom>,
    >,
    mut booms: Query<(&ChildOf, &mut Transform, &mut Visibility), With<ShipDrillBoom>>,
    mut commands: Commands,
) {
    let now = time.elapsed_secs();
    let delta = time.delta_secs();
    for (mut bit, child_of, mut transform, mut visibility) in &mut bits {
        let Ok((ship, drill, stats, ship_transform, layers)) = ships.get(child_of.parent()) else {
            continue;
        };
        let hull = stats.hull_reach();
        let here = ship_transform.translation().truncate();
        // Where the drill bites, past the hull.
        let bite = drill.bite().and_then(|(rock, bite)| {
            let rock = rocks.get(rock).ok()?;
            Some(rock.transform_point(bite.extend(0.0)).truncate())
        });
        if let Some(bite) = bite {
            let world = (bite - here).normalize_or(Vec2::Y);
            bit.direction = (ship_transform.rotation().inverse() * world.extend(0.0)).truncate();
        }
        let surface = bite.map_or(0.0, |bite| (bite.distance(here) - hull).max(0.0));
        let wanted = match drill {
            Drill::Idle => 0.0,
            Drill::Drilling { since_tick, .. } => {
                let biting = (tick.0.saturating_sub(*since_tick) as f32
                    / config.spin_up_ticks.max(1) as f32)
                    .min(1.0);
                (surface + BITE_DEPTH) * biting
            }
            Drill::Retracting { .. } => 0.0,
        };
        bit.extension += (wanted - bit.extension) * (1.0 - (-6.0 * delta).exp());
        let shown = drill.is_anchored() || bit.extension > 0.05;
        visibility.set_if_neq(if shown {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
        // In the ship's frame, the bit's -Y along its direction.
        let local = bit.direction;
        let bit_length = RIG_BIT_LENGTH * SHIP_BIT_SCALE;
        let tip = hull + bit.extension;
        let base = (tip - bit_length).max(hull * 0.5);
        let spinning = drill.bites(tick.0, &config);
        let spin = if spinning { now * BIT_SPIN } else { 0.0 };
        *transform = Transform::from_translation((local * base).extend(0.0))
            .with_rotation(
                Quat::from_rotation_z(Vec2::NEG_Y.angle_to(local)) * Quat::from_rotation_y(spin),
            )
            .with_scale(Vec3::splat(SHIP_BIT_SCALE));
        for (boom_child_of, mut boom_transform, mut boom_visibility) in &mut booms {
            if boom_child_of.parent() != child_of.parent() {
                continue;
            }
            boom_visibility.set_if_neq(*visibility);
            let from = hull * 0.5;
            *boom_transform = Transform::from_translation((local * from).extend(0.0))
                .with_rotation(Quat::from_rotation_z(Vec2::Y.angle_to(local)))
                .with_scale(Vec3::new(1.0, (base - from).max(0.01), 1.0));
        }
        if spinning
            && now >= bit.next_dust_secs
            && let Some(Propagate(layers)) = layers
        {
            bit.next_dust_secs = now + DUST_SECS;
            let world = (ship_transform.rotation() * local.extend(0.0)).truncate();
            let bite = here + world * (hull + surface);
            spawn_chip_burst(
                &mut commands,
                &hit_assets,
                bite.extend(ROCK_HIT_Z),
                -world,
                1.0,
                (now * 1000.0) as u32 ^ ship.to_bits() as u32,
                layers.clone(),
            );
        }
    }
}
