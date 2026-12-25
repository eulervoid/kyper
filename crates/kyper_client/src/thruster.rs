//! Thruster flames. Presentation only.
//!
//! The sim pushes ships through their centre; [`Propulsion`] records what it applied each
//! tick. A body with [`Thrusters`] lists its nozzles, and each nozzle fires as much as it
//! would contribute to that push and turn ([`firing`]). So the main engine burns when
//! thrusting forward, the retros when thrusting back or braking, and the side thrusters
//! when strafing and turning. Any body can use this: give it a layout and a `Propulsion`.
//!
//! Each flame also casts a blue pool of light (`LightPool`) as strong as it burns, so
//! thrusting lights up the rocks and smoke around a ship. Flames show even if their ship is
//! hidden (PLAN §7.3).

use avian2d::prelude::Rotation;
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::prelude::*;
use kyper_sim::ship_stats::{FLAME_FLICKER, FLAME_LENGTH, FLAME_WIDTH, output_share};

use crate::glimpse::shines_by_itself;
use crate::lighting::{
    LightPool, SceneBuffers, SceneMaterial, SightFog, additive_glow, scene_material,
};

/// Firing rises this fast (1/s), so a burst shows at once...
const IGNITE_RATE: f32 = 30.0;
/// ...and falls this fast (1/s), so it trails off.
const FADE_RATE: f32 = 10.0;
/// A swivelling nozzle turns towards where it is wanted this fast (1/s).
const GIMBAL_RATE: f32 = 12.0;
/// Below this level a flame is hidden; the turning controller always settles a little.
const MIN_LEVEL: f32 = 0.04;
/// Just above the hull's mid-plane, below the turret.
const FLAME_Z: f32 = 0.05;
const CORE_COLOR: LinearRgba = LinearRgba::rgb(2.0, 2.0, 2.0);
/// The light engines cast: the blue of hot exhaust, whatever the livery.
const ENGINE_LIGHT_COLOR: LinearRgba = LinearRgba::rgb(0.35, 0.6, 1.6);
/// Reach (m) and brightness of a main engine's light at full fire; smaller thrusters scale
/// both by their size.
const ENGINE_LIGHT_RADIUS: f32 = 4.5;
const ENGINE_LIGHT_BRIGHTNESS: f32 = 1.4;

pub fn plugin(app: &mut App) {
    app.init_resource::<FlameMesh>()
        .add_systems(Update, (add_flames, fire_thrusters).chain());
}

/// One nozzle, in the body's local space.
#[derive(Debug, Clone, Copy)]
pub struct Thruster {
    pub position: Vec2,
    /// Unit direction the exhaust leaves in; the nozzle pushes the other way.
    pub exhaust: Vec2,
    /// Scales the flame; 1 is a main engine.
    pub size: f32,
    /// How far (rad) the nozzle swivels to either side: 0 for a fixed one.
    pub gimbal: f32,
    /// The part of the ship it burns with (an index into [`ShipStats::breakable_parts`]):
    /// the flame shrinks and sputters as that is damaged.
    pub part: Option<usize>,
}

/// How hard a damaged engine's flame coughs, at worst: the share of it that goes missing.
const SPUTTER: f32 = 0.85;

/// How much of its flame (0..1) a nozzle on a part in this `condition` shows `now` (s): less
/// the more it is damaged, coughing out more and more often, and none once broken. Nozzles
/// cough on their own `phase`.
fn flame_left(condition: &Health, modules: &ModuleConfig, now: f32, phase: f32) -> f32 {
    let wave = (now * 9.0 + phase).sin() + (now * 23.0 + phase * 2.3).sin();
    // From never, on a whole part, to most of the time.
    let coughing = wave > 2.0 - 2.6 * (1.0 - condition.fraction());
    let cough = if coughing && condition.damage() > 0.0 {
        1.0 - SPUTTER
    } else {
        1.0
    };
    output_share(condition, modules) * cough
}

/// A ship-local `linear` push ([`Propulsion`], a share of the undamaged ship's thrust) as a
/// share of what the ship's nozzles can still give that way: the ones that work burn fully
/// when all they have is asked for.
fn of_thrust_left(linear: Vec2, output: &ShipOutput, whole: &ShipOutput) -> Vec2 {
    let scaled = |push: f32, now: f32, undamaged: f32| {
        if now > 0.0 {
            (push * undamaged / now).clamp(-1.0, 1.0)
        } else {
            0.0
        }
    };
    let (now, undamaged) = if linear.y < 0.0 {
        (output.reverse.force, whole.reverse.force)
    } else {
        (output.forward.force, whole.forward.force)
    };
    Vec2::new(
        scaled(linear.x, output.strafe.force, whole.strafe.force),
        scaled(linear.y, now, undamaged),
    )
}

/// The nozzles of a body and the colour of their flames.
#[derive(Component, Debug, Clone)]
pub struct Thrusters {
    pub layout: Vec<Thruster>,
    pub color: Color,
}

/// How hard `thruster` fires (`0..=1`) for a body-local `linear` push and `angular` turn
/// (fractions of the maximum, as in [`Propulsion`]).
///
/// The linear share is how well the nozzle's push lines up with the commanded push. The
/// turning share goes to nozzles whose push turns the body the commanded way, weighted
/// by their lever relative to `max_lever`, the longest in the layout.
pub fn firing(thruster: &Thruster, linear: Vec2, angular: f32, max_lever: f32) -> f32 {
    let push = -thruster.exhaust;
    let linear_share = push.dot(linear).max(0.0);
    // Torque per unit push, counter-clockwise positive like `angular`.
    let lever = thruster.position.perp_dot(push);
    let turning_share = if max_lever > 0.0 {
        (lever * angular / max_lever).max(0.0)
    } else {
        0.0
    };
    (linear_share + turning_share).min(1.0)
}

/// How far (rad, counter-clockwise) a swivelling `thruster` turns its push from straight,
/// for a body-local `linear` push and `angular` turn: towards the side the push asks for,
/// and the side whose push turns the body the commanded way.
pub fn deflection(thruster: &Thruster, linear: Vec2, angular: f32) -> f32 {
    let push = -thruster.exhaust;
    // Swivelling clockwise pushes towards `right`.
    let right = -push.perp();
    let turning = angular * thruster.position.perp_dot(right).signum();
    -(linear.dot(right) + turning).clamp(-1.0, 1.0) * thruster.gimbal
}

fn max_lever(layout: &[Thruster]) -> f32 {
    layout
        .iter()
        .map(|thruster| thruster.position.perp_dot(-thruster.exhaust).abs())
        .fold(0.0, f32::max)
}

/// A flame, child of the body; follows thruster `index` of the body's layout.
#[derive(Component)]
struct Flame {
    index: usize,
    /// Smoothed firing level.
    level: f32,
    /// Smoothed swivel of the nozzle (rad, counter-clockwise), see [`deflection`].
    deflection: f32,
}

#[derive(Resource)]
struct FlameMesh(Handle<Mesh>);

impl FromWorld for FlameMesh {
    fn from_world(world: &mut World) -> Self {
        Self(world.resource_mut::<Assets<Mesh>>().add(flame_mesh()))
    }
}

/// A unit flame along `+Y`: base of width 1 at the origin, rounded shoulders, tip at 1.
fn flame_mesh() -> Mesh {
    let outline = [
        Vec2::new(0.0, 1.0),
        Vec2::new(-0.35, 0.35),
        Vec2::new(-0.5, 0.0),
        Vec2::new(0.5, 0.0),
        Vec2::new(0.35, 0.35),
    ];
    let positions: Vec<[f32; 3]> = outline.iter().map(|v| [v.x, v.y, 0.0]).collect();
    let normals = vec![[0.0, 0.0, 1.0]; positions.len()];
    let indices = (1..outline.len() as u32 - 1)
        .flat_map(|i| [0, i, i + 1])
        .collect();
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_indices(Indices::U32(indices))
}

/// A flame per nozzle, made again when the layout changes (a ship's modules arrive).
fn add_flames(
    bodies: Query<(Entity, &Thrusters, Option<&Children>), Changed<Thrusters>>,
    flames: Query<(), With<Flame>>,
    mesh: Res<FlameMesh>,
    scene_buffers: Res<SceneBuffers>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    mut commands: Commands,
) {
    for (body, thrusters, children) in &bodies {
        for &child in children.into_iter().flatten() {
            if flames.contains(child) {
                commands.entity(child).despawn();
            }
        }
        let glow = |color: LinearRgba| {
            scene_material(&scene_buffers, additive_glow(color), SightFog::Covered)
        };
        let flame_color = thrusters.color.mix(&Color::WHITE, 0.1).to_linear() * 2.5;
        let flame_material = materials.add(glow(flame_color));
        let core_material = materials.add(glow(CORE_COLOR));
        commands.entity(body).with_children(|parent| {
            for (index, thruster) in thrusters.layout.iter().enumerate() {
                parent.spawn((
                    Name::new("Thruster flame"),
                    Flame {
                        index,
                        level: 0.0,
                        deflection: 0.0,
                    },
                    Mesh3d(mesh.0.clone()),
                    MeshMaterial3d(flame_material.clone()),
                    Transform::from_translation(thruster.position.extend(FLAME_Z))
                        .with_rotation(Quat::from_rotation_z(Vec2::Y.angle_to(thruster.exhaust)))
                        .with_scale(Vec3::ZERO),
                    Visibility::Hidden,
                    shines_by_itself(),
                    LightPool {
                        radius: ENGINE_LIGHT_RADIUS * thruster.size.sqrt(),
                        brightness: 0.0,
                        color: ENGINE_LIGHT_COLOR,
                    },
                    children![(
                        Name::new("Thruster core"),
                        Mesh3d(mesh.0.clone()),
                        MeshMaterial3d(core_material.clone()),
                        Transform::from_xyz(0.0, 0.0, 0.01).with_scale(Vec3::new(0.35, 0.45, 1.0)),
                    )],
                ));
            }
        });
    }
}

fn fire_thrusters(
    time: Res<Time>,
    modules: Res<ModuleConfig>,
    bodies: Query<(&Thrusters, &Propulsion, &Rotation, Has<ShipInactive>)>,
    ships: Query<(&PartConditions, &ShipOutput, &ShipStats)>,
    mut flames: Query<(
        &mut Flame,
        &ChildOf,
        &mut Transform,
        &mut Visibility,
        &mut LightPool,
    )>,
) {
    let delta = time.delta_secs();
    let now = time.elapsed_secs();
    for (mut flame, child_of, mut transform, mut visibility, mut light) in &mut flames {
        let Ok((thrusters, propulsion, rotation, inactive)) = bodies.get(child_of.parent()) else {
            continue;
        };
        // A flame of an old layout, despawned with the next commands.
        let Some(thruster) = thrusters.layout.get(flame.index) else {
            continue;
        };
        let ship = ships.get(child_of.parent()).ok();
        let linear = rotation.inverse() * propulsion.linear;
        let linear = ship.map_or(linear, |(_, output, stats)| {
            of_thrust_left(linear, output, &stats.whole)
        });
        // Each flame flickers on its own phase.
        let phase = flame.index as f32 * 1.7;
        let flame_left = ship
            .zip(thruster.part)
            .and_then(|((conditions, ..), part)| conditions.get(part))
            .map_or(1.0, |condition| flame_left(condition, &modules, now, phase));
        let target_deflection = if inactive || thruster.gimbal == 0.0 {
            0.0
        } else {
            deflection(thruster, linear, propulsion.angular)
        };
        flame.deflection +=
            (target_deflection - flame.deflection) * (1.0 - (-GIMBAL_RATE * delta).exp());
        // The nozzle as it points now.
        let swivelled = Thruster {
            exhaust: Vec2::from_angle(flame.deflection).rotate(thruster.exhaust),
            ..*thruster
        };
        let target = if inactive {
            0.0
        } else {
            firing(
                &swivelled,
                linear,
                propulsion.angular,
                max_lever(&thrusters.layout),
            ) * flame_left
        };
        let rate = if target > flame.level {
            IGNITE_RATE
        } else {
            FADE_RATE
        };
        flame.level += (target - flame.level) * (1.0 - (-rate * delta).exp());
        if thruster.gimbal != 0.0 {
            transform.rotation = Quat::from_rotation_z(Vec2::Y.angle_to(swivelled.exhaust));
        }

        if flame.level < MIN_LEVEL {
            visibility.set_if_neq(Visibility::Hidden);
            light.brightness = 0.0;
            continue;
        }
        visibility.set_if_neq(Visibility::Inherited);
        let flicker = 1.0
            + FLAME_FLICKER
                * (0.6 * (now * 47.0 + phase).sin() + 0.4 * (now * 83.0 + phase * 2.3).sin());
        let length = thruster.size * FLAME_LENGTH * flame.level * flicker;
        let width = thruster.size * FLAME_WIDTH * (0.6 + 0.4 * flame.level);
        transform.scale = Vec3::new(width, length, 1.0);
        light.brightness = ENGINE_LIGHT_BRIGHTNESS * thruster.size * flame.level * flicker;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LAYOUT: [Thruster; 4] = [
        // Main engine at the back.
        Thruster {
            position: Vec2::new(0.0, -0.6),
            exhaust: Vec2::NEG_Y,
            size: 1.0,
            gimbal: 0.0,
            part: None,
        },
        // Retro at the nose.
        Thruster {
            position: Vec2::new(0.0, 0.6),
            exhaust: Vec2::Y,
            size: 0.3,
            gimbal: 0.0,
            part: None,
        },
        // Left side at the back, exhaust to the left: pushes right, turns counter-clockwise.
        Thruster {
            position: Vec2::new(-0.6, -0.6),
            exhaust: Vec2::NEG_X,
            size: 0.3,
            gimbal: 0.0,
            part: None,
        },
        // Left side at the front: pushes right, turns clockwise.
        Thruster {
            position: Vec2::new(-0.3, 0.4),
            exhaust: Vec2::NEG_X,
            size: 0.3,
            gimbal: 0.0,
            part: None,
        },
    ];

    fn levels(linear: Vec2, angular: f32) -> Vec<f32> {
        let lever = max_lever(&LAYOUT);
        LAYOUT
            .iter()
            .map(|thruster| firing(thruster, linear, angular, lever))
            .collect()
    }

    #[test]
    fn forward_thrust_fires_only_the_main_engine() {
        assert_eq!(levels(Vec2::Y, 0.0), vec![1.0, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn backward_thrust_fires_the_retro() {
        assert_eq!(levels(Vec2::NEG_Y * 0.5, 0.0), vec![0.0, 0.5, 0.0, 0.0]);
    }

    #[test]
    fn strafing_right_fires_the_left_side() {
        assert_eq!(levels(Vec2::X, 0.0), vec![0.0, 0.0, 1.0, 1.0]);
    }

    #[test]
    fn turning_fires_the_side_that_turns_that_way() {
        let counter_clockwise = levels(Vec2::ZERO, 1.0);
        assert_eq!(counter_clockwise[..2], [0.0, 0.0]);
        assert_eq!(counter_clockwise[2], 1.0);
        assert_eq!(counter_clockwise[3], 0.0);

        let clockwise = levels(Vec2::ZERO, -1.0);
        assert_eq!(clockwise[2], 0.0);
        assert!(
            clockwise[3] > 0.5 && clockwise[3] < 1.0,
            "shorter lever fires less: {}",
            clockwise[3]
        );
    }

    #[test]
    fn a_swivelling_nozzle_turns_its_push_where_it_is_wanted() {
        let vectored = Thruster {
            gimbal: 0.6,
            ..LAYOUT[0]
        };
        assert_eq!(deflection(&vectored, Vec2::Y, 0.0), 0.0);
        // Strafing right: the push swings right (clockwise), the exhaust left.
        let right = deflection(&vectored, Vec2::X, 0.0);
        assert!((right + 0.6).abs() < 1e-5, "{right}");
        let push = -Vec2::from_angle(right).rotate(vectored.exhaust);
        assert!(push.x > 0.5, "{push}");
        // Turning counter-clockwise from the back of the ship: it pushes right too.
        assert!(deflection(&vectored, Vec2::ZERO, 1.0) < -0.5);
        assert_eq!(deflection(&LAYOUT[0], Vec2::X, 1.0), -0.0);
    }

    #[test]
    fn flames_shrink_with_their_part_and_go_out_with_it() {
        let modules = ModuleConfig::default();
        let brightest = |current: f32| {
            let condition = Health { current, max: 10.0 };
            (0..200)
                .map(|step| flame_left(&condition, &modules, step as f32 * 0.02, 0.0))
                .collect::<Vec<_>>()
        };
        assert!(brightest(10.0).iter().all(|&left| left == 1.0));
        assert!(brightest(0.0).iter().all(|&left| left == 0.0));
        let failing = brightest(2.0);
        let (least, most) = failing
            .iter()
            .fold((f32::MAX, 0.0_f32), |(least, most), &left| {
                (least.min(left), most.max(left))
            });
        assert!(most < 0.7 && least < most * 0.5, "{least}..{most}");
    }
}
