//! Crystals as small faceted gems: irregular polygons, extruded and bevelled. Loose crystal
//! pickups are single gems, which streak as they speed up (when a ship draws them in);
//! surface crystals are clusters on the asteroid's outline that grow with the slot's amount.
//! Both light their surroundings in the crystals' green, a full cluster more than a gem.

use avian2d::prelude::LinearVelocity;
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::prelude::*;

use crate::lighting::{LightPool, SceneBuffers, SceneMaterial, SightFog, scene_material};
use crate::render::CRYSTAL_COLOR;

/// Different gem shapes; each crystal picks one. Two of each corner count.
const GEM_VARIANTS: usize = 8;
/// Gem outlines have 3 to 6 corners.
const GEM_CORNERS: std::ops::RangeInclusive<usize> = 3..=6;
/// Visual radius of a loose crystal pickup (its collider is larger, `PickupConfig::radius`).
const PICKUP_GEM_RADIUS: f32 = 0.2;
/// A loose gem trails a streak once it moves faster than this (m/s): a ship drawing it in
/// speeds it up well past the speed crystals are knocked off at.
const STREAK_MIN_SPEED: f32 = 5.0;
/// The streak is as long as the gem travels in this long (s) beyond `STREAK_MIN_SPEED`...
const STREAK_SECS: f32 = 0.08;
/// ...and as wide as the gem.
const STREAK_WIDTH: f32 = 2.0 * PICKUP_GEM_RADIUS;
/// Size of a surface cluster when its slot is empty and when it is full.
const CLUSTER_SIZE_EMPTY: f32 = 0.12;
const CLUSTER_SIZE_FULL: f32 = 0.42;
/// Slots with less than this don't show.
const MIN_VISIBLE_AMOUNT: f32 = 0.05;
/// Slots this close (m) to the first of a group share its light: every light costs per
/// pixel and per media texel near it, so a rock's crystals light it as a few groups (the
/// sim places slots in up to three runs along the outline), not slot by slot.
const SLOT_GROUP_REACH: f32 = 4.0;
/// The light of a group of slots, held this far (m) out of the rock so the rock's own
/// outline doesn't block it, as bright as `brightness` per full slot (a growing one is
/// dimmer), up to [`MAX_SLOT_GROUP_BRIGHTNESS`]; and the light of a loose gem.
const SLOT_GROUP_LIGHT: LightPool = LightPool {
    radius: 4.0,
    brightness: 0.1,
    color: LinearRgba::rgb(0.3, 1.6, 1.1),
};
const MAX_SLOT_GROUP_BRIGHTNESS: f32 = 0.4;
const SLOT_GROUP_LIGHT_OUT: f32 = 0.6;
const PICKUP_LIGHT: LightPool = LightPool {
    radius: 1.5,
    brightness: 0.15,
    ..SLOT_GROUP_LIGHT
};
/// The gems of a cluster, in the slot's frame (x points out of the rock, size 1): offset,
/// angle off the outward direction, scale.
const CLUSTER_GEMS: [(Vec2, f32, f32); 3] = [
    (Vec2::new(0.25, 0.0), 0.0, 1.0),
    (Vec2::new(0.1, 0.45), 0.7, 0.6),
    (Vec2::new(0.05, -0.4), -0.6, 0.5),
];

pub fn plugin(app: &mut App) {
    app.add_systems(Startup, create_crystal_assets)
        .add_observer(add_pickup_gem)
        .add_systems(Update, (sync_surface_crystals, stretch_streaks));
}

#[derive(Resource)]
struct CrystalAssets {
    /// Radius about 1, for the clusters, which scale themselves.
    gems: Vec<Handle<Mesh>>,
    /// The same shapes at pickup size. Pickups can't be scaled: their transform scales
    /// their collider.
    pickup_gems: Vec<Handle<Mesh>>,
    /// A whole unit or more.
    grown: Handle<SceneMaterial>,
    /// Less than a unit: dimmer, still growing.
    growing: Handle<SceneMaterial>,
    /// Unit length behind its base, which sits at the origin across y; tapering to a point.
    streak: Handle<Mesh>,
    /// Added like light.
    streak_glow: Handle<SceneMaterial>,
}

fn create_crystal_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<SceneMaterial>>,
    scene_buffers: Res<SceneBuffers>,
) {
    // Crystals are always visible, like the rocks they grow on (PLAN §7.3).
    let mut add = |base: StandardMaterial| {
        materials.add(scene_material(&scene_buffers, base, SightFog::Unfogged))
    };
    let mut random = xorshift(0x9e37_79b9);
    let corner_counts = GEM_CORNERS.cycle().take(GEM_VARIANTS);
    let shapes: Vec<Mesh> = corner_counts
        .map(|corners| gem_mesh(corners, &mut random))
        .collect();
    let pickup_gems = shapes
        .iter()
        .map(|shape| meshes.add(shape.clone().scaled_by(Vec3::splat(PICKUP_GEM_RADIUS))))
        .collect();
    let gems = shapes.into_iter().map(|shape| meshes.add(shape)).collect();
    let mut glowing = |emissive: LinearRgba| {
        add(StandardMaterial {
            base_color: CRYSTAL_COLOR,
            emissive,
            ..default()
        })
    };
    commands.insert_resource(CrystalAssets {
        gems,
        pickup_gems,
        grown: glowing(LinearRgba::rgb(1.5, 5.0, 3.5)),
        growing: glowing(LinearRgba::rgb(0.3, 1.0, 0.7)),
        streak: meshes.add(Triangle2d::new(
            Vec2::new(0.0, 0.5),
            Vec2::new(0.0, -0.5),
            Vec2::new(-1.0, 0.0),
        )),
        streak_glow: add(StandardMaterial {
            base_color: LinearRgba::rgb(0.25, 0.9, 0.6).into(),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            cull_mode: None,
            ..default()
        }),
    });
}

fn pick(gems: &[Handle<Mesh>], seed: u64) -> Handle<Mesh> {
    let index = (seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 33) as usize % gems.len();
    gems[index].clone()
}

fn add_pickup_gem(
    add: On<Add<Pickup>>,
    assets: Option<Res<CrystalAssets>>,
    pickups: Query<&Pickup>,
    mut commands: Commands,
) {
    let (Some(assets), Ok(pickup)) = (assets, pickups.get(add.entity)) else {
        return;
    };
    match pickup {
        Pickup::Crystals { .. } => {
            commands
                .entity(add.entity)
                .insert((
                    Mesh3d(pick(&assets.pickup_gems, add.entity.to_bits())),
                    MeshMaterial3d(assets.grown.clone()),
                ))
                .with_child((Name::new("Crystal light"), PICKUP_LIGHT));
            commands.spawn((
                Name::new("Crystal streak"),
                CrystalStreak,
                Mesh3d(assets.streak.clone()),
                MeshMaterial3d(assets.streak_glow.clone()),
                Transform::default(),
                Visibility::Hidden,
                ChildOf(add.entity),
            ));
        }
        // Items, weapons and modules get their look in `render`.
        Pickup::Item(_) | Pickup::Weapon(_) | Pickup::Module(_) => {}
    }
}

/// The streak behind a loose gem, a child of its pickup.
#[derive(Component)]
struct CrystalStreak;

/// Points each streak back along its gem's velocity, longer the faster it goes; hidden
/// while the gem drifts.
fn stretch_streaks(
    pickups: Query<(&LinearVelocity, &Transform), With<Pickup>>,
    mut streaks: Query<
        (&ChildOf, &mut Transform, &mut Visibility),
        (With<CrystalStreak>, Without<Pickup>),
    >,
) {
    for (child_of, mut transform, mut visibility) in &mut streaks {
        let Ok((velocity, pickup_transform)) = pickups.get(child_of.parent()) else {
            continue;
        };
        let speed = velocity.length();
        if speed < STREAK_MIN_SPEED {
            visibility.set_if_neq(Visibility::Hidden);
            continue;
        }
        visibility.set_if_neq(Visibility::Inherited);
        // The gem spins; the streak keeps to the world's direction of travel.
        transform.rotation =
            pickup_transform.rotation.inverse() * Quat::from_rotation_z(velocity.to_angle());
        let length = (speed - STREAK_MIN_SPEED) * STREAK_SECS;
        transform.scale = Vec3::new(length, STREAK_WIDTH, 1.0);
    }
}

/// One crystal slot's cluster, a child of its asteroid.
#[derive(Component)]
struct SurfaceCrystal {
    slot: usize,
}

/// The light of a group of slots near each other ([`SLOT_GROUP_REACH`]), a child of their
/// asteroid (not of a cluster: clusters scale with their amount, which would scale the
/// light's height too).
#[derive(Component)]
struct SlotGroupLight {
    slots: Vec<usize>,
}

/// The deposit's slots in groups: each slot joins the first group whose first slot lies
/// within [`SLOT_GROUP_REACH`], or starts one.
fn slot_groups(deposit: &CrystalDeposit) -> Vec<Vec<usize>> {
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (slot, crystal) in deposit.slots.iter().enumerate() {
        let near = groups.iter_mut().find(|group| {
            deposit.slots[group[0]]
                .local_position
                .distance(crystal.local_position)
                <= SLOT_GROUP_REACH
        });
        match near {
            Some(group) => group.push(slot),
            None => groups.push(vec![slot]),
        }
    }
    groups
}

/// Spawns a cluster per slot when a deposit appears (or its slots change), and sizes and
/// colours them by the slot's amount whenever it changes.
fn sync_surface_crystals(
    assets: Option<Res<CrystalAssets>>,
    config: Res<CrystalConfig>,
    deposits: Query<(Entity, &CrystalDeposit, Option<&Children>), Changed<CrystalDeposit>>,
    mut clusters: Query<(&SurfaceCrystal, &mut Transform, &mut Visibility, &Children)>,
    mut lights: Query<(&SlotGroupLight, &mut LightPool, &mut Transform), Without<SurfaceCrystal>>,
    mut gems: Query<&mut MeshMaterial3d<SceneMaterial>>,
    mut commands: Commands,
) {
    let Some(assets) = assets else { return };
    for (asteroid, deposit, children) in &deposits {
        let existing: Vec<Entity> = children
            .into_iter()
            .flatten()
            .copied()
            .filter(|child| clusters.contains(*child))
            .collect();
        let existing_lights: Vec<Entity> = children
            .into_iter()
            .flatten()
            .copied()
            .filter(|child| lights.contains(*child))
            .collect();
        if existing.len() != deposit.slots.len() {
            for cluster in existing.into_iter().chain(existing_lights) {
                commands.entity(cluster).despawn();
            }
            for (slot, crystal) in deposit.slots.iter().enumerate() {
                let seed = asteroid.to_bits() ^ (slot as u64).wrapping_mul(0x2545_f491_4f6c_dd1d);
                let outward = crystal.local_position.normalize_or(Vec2::Y);
                let cluster = commands
                    .spawn((
                        Name::new("Surface crystal"),
                        SurfaceCrystal { slot },
                        cluster_transform(&config, crystal.local_position, outward, crystal.amount),
                        cluster_visibility(crystal.amount),
                        ChildOf(asteroid),
                    ))
                    .id();
                for (index, (offset, angle, scale)) in CLUSTER_GEMS.into_iter().enumerate() {
                    commands.spawn((
                        Mesh3d(pick(&assets.gems, seed.wrapping_add(index as u64))),
                        MeshMaterial3d(cluster_material(&assets, crystal.amount)),
                        // Gems are long along x: point them out of the rock.
                        Transform::from_translation(offset.extend(0.0))
                            .with_rotation(Quat::from_rotation_z(angle))
                            .with_scale(Vec3::new(1.4, 0.8, 1.0) * scale),
                        ChildOf(cluster),
                    ));
                }
            }
            for slots in slot_groups(deposit) {
                let (light, transform) = slot_group_light(&config, deposit, &slots);
                commands.spawn((
                    Name::new("Crystal slot group light"),
                    SlotGroupLight { slots },
                    light,
                    transform,
                    ChildOf(asteroid),
                ));
            }
            continue;
        }
        for light in existing_lights {
            let Ok((group, mut pool, mut transform)) = lights.get_mut(light) else {
                continue;
            };
            (*pool, *transform) = slot_group_light(&config, deposit, &group.slots);
        }
        for cluster in existing {
            let Ok((surface, mut transform, mut visibility, gem_children)) =
                clusters.get_mut(cluster)
            else {
                continue;
            };
            let crystal = deposit.slots[surface.slot];
            let outward = crystal.local_position.normalize_or(Vec2::Y);
            *transform =
                cluster_transform(&config, crystal.local_position, outward, crystal.amount);
            *visibility = cluster_visibility(crystal.amount);
            let material = cluster_material(&assets, crystal.amount);
            for gem in gem_children {
                if let Ok(mut gem_material) = gems.get_mut(*gem)
                    && gem_material.0 != material
                {
                    gem_material.0 = material.clone();
                }
            }
        }
    }
}

fn cluster_transform(
    config: &CrystalConfig,
    position: Vec2,
    outward: Vec2,
    amount: f32,
) -> Transform {
    let fill = (amount / config.slot_capacity).clamp(0.0, 1.0);
    let size = CLUSTER_SIZE_EMPTY + (CLUSTER_SIZE_FULL - CLUSTER_SIZE_EMPTY) * fill;
    Transform::from_translation(position.extend(0.0))
        .with_rotation(Quat::from_rotation_z(outward.to_angle()))
        .with_scale(Vec3::splat(size))
}

/// The light of the group of `slots`: as bright as their crystals, out of the rock from
/// their middle.
fn slot_group_light(
    config: &CrystalConfig,
    deposit: &CrystalDeposit,
    slots: &[usize],
) -> (LightPool, Transform) {
    let crystals = slots.iter().map(|&slot| deposit.slots[slot]);
    let full_slots: f32 = crystals
        .clone()
        .filter(|crystal| crystal.amount >= MIN_VISIBLE_AMOUNT)
        .map(|crystal| 0.2 + 0.8 * (crystal.amount / config.slot_capacity).clamp(0.0, 1.0))
        .sum();
    let middle =
        crystals.map(|crystal| crystal.local_position).sum::<Vec2>() / slots.len().max(1) as f32;
    let outward = middle.normalize_or(Vec2::Y);
    let light = LightPool {
        brightness: (SLOT_GROUP_LIGHT.brightness * full_slots).min(MAX_SLOT_GROUP_BRIGHTNESS),
        ..SLOT_GROUP_LIGHT
    };
    let transform =
        Transform::from_translation((middle + outward * SLOT_GROUP_LIGHT_OUT).extend(0.0));
    (light, transform)
}

fn cluster_visibility(amount: f32) -> Visibility {
    if amount < MIN_VISIBLE_AMOUNT {
        Visibility::Hidden
    } else {
        Visibility::Inherited
    }
}

fn cluster_material(assets: &CrystalAssets, amount: f32) -> Handle<SceneMaterial> {
    if amount >= 1.0 {
        assets.grown.clone()
    } else {
        assets.growing.clone()
    }
}

/// A faceted gem of radius about 1: an irregular convex polygon with `corners` corners, extruded, with its top and
/// bottom faces bevelled inwards. Flat shaded, so each facet catches light on its own.
fn gem_mesh(corners: usize, random: &mut impl FnMut() -> f32) -> Mesh {
    // Irregular but convex enough: jittered angles, radii between 0.7 and 1.
    let outline: Vec<Vec2> = (0..corners)
        .map(|i| {
            let angle =
                (i as f32 + (random() - 0.5) * 0.6) / corners as f32 * std::f32::consts::TAU;
            Vec2::from_angle(angle) * (0.7 + 0.3 * random())
        })
        .collect();
    let half_height = 0.3 + 0.15 * random();
    let bevel = 0.55 + 0.15 * random();
    let ring = |z: f32, scale: f32| -> Vec<Vec3> {
        outline.iter().map(|p| (*p * scale).extend(z)).collect()
    };
    let middle = ring(0.0, 1.0);
    let top = ring(half_height, bevel);
    let bottom = ring(-half_height, bevel);

    let mut positions = Vec::new();
    let mut normals = Vec::new();
    let mut add_face = |corners: &[Vec3]| {
        let normal = (corners[1] - corners[0])
            .cross(corners[2] - corners[0])
            .normalize_or(Vec3::Z);
        for i in 1..corners.len() - 1 {
            for corner in [corners[0], corners[i], corners[i + 1]] {
                positions.push(corner.to_array());
                normals.push(normal.to_array());
            }
        }
    };
    for i in 0..corners {
        let next = (i + 1) % corners;
        add_face(&[middle[i], middle[next], top[next], top[i]]);
        add_face(&[bottom[i], bottom[next], middle[next], middle[i]]);
    }
    add_face(&top);
    let reversed: Vec<Vec3> = bottom.iter().rev().copied().collect();
    add_face(&reversed);

    let vertex_count = positions.len() as u32;
    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::RENDER_WORLD,
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_indices(Indices::U32((0..vertex_count).collect()))
}

/// Small deterministic random numbers in `0..1` for decoration, which needs no sim RNG.
fn xorshift(seed: u32) -> impl FnMut() -> f32 {
    let mut state = seed.max(1);
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use kyper_sim::crystal::CrystalSlot;

    fn deposit(positions: &[Vec2], amount: f32) -> CrystalDeposit {
        CrystalDeposit {
            slots: positions
                .iter()
                .map(|&local_position| CrystalSlot {
                    local_position,
                    amount,
                })
                .collect(),
            reserve: 0.0,
        }
    }

    #[test]
    fn nearby_slots_share_a_light() {
        let deposit = deposit(
            &[
                Vec2::new(10.0, 0.0),
                Vec2::new(10.0, 0.9),
                Vec2::new(-10.0, 0.0),
                Vec2::new(10.0, 1.8),
            ],
            5.0,
        );
        assert_eq!(slot_groups(&deposit), vec![vec![0, 1, 3], vec![2]]);
    }

    #[test]
    fn a_group_light_grows_with_its_crystals_up_to_a_cap() {
        let config = CrystalConfig::default();
        let one = deposit(&[Vec2::new(10.0, 0.0)], config.slot_capacity);
        let (light, transform) = slot_group_light(&config, &one, &[0]);
        assert_eq!(light.brightness, SLOT_GROUP_LIGHT.brightness);
        assert!(transform.translation.x > 10.0, "held out of the rock");
        let many = deposit(&[Vec2::new(10.0, 0.0); 8], config.slot_capacity);
        let (light, _) = slot_group_light(&config, &many, &[0, 1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(light.brightness, MAX_SLOT_GROUP_BRIGHTNESS);
        let empty = deposit(&[Vec2::new(10.0, 0.0)], 0.0);
        assert_eq!(slot_group_light(&config, &empty, &[0]).0.brightness, 0.0);
    }
}
