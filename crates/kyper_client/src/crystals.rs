//! Crystals as small faceted gems: irregular polygons, extruded and bevelled. Loose crystal
//! pickups are single gems, which streak as they speed up (when a ship draws them in); a
//! rock's vein is a seam of small gems set into its outline. Both glow and light their
//! surroundings in their kind's colour (`render::crystal_color`); a vein drilled dry goes
//! dark.

use avian2d::prelude::LinearVelocity;
use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::prelude::*;

use crate::lighting::{LightPool, SceneBuffers, SceneMaterial, SightFog, scene_material};
use crate::render::crystal_color;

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
/// Size of a vein's gems, every other one smaller, and how far (m) they sit inside the
/// outline.
const VEIN_GEM_SIZE: f32 = 0.24;
const VEIN_GEM_SMALL: f32 = 0.6;
const VEIN_GEM_INSET: f32 = 0.06;
/// A vein's light, held this far (m) out of the rock from the vein's middle so the rock's
/// own outline doesn't block it. One per vein: every light costs per pixel.
const VEIN_LIGHT: LightPool = LightPool {
    radius: 4.5,
    brightness: 0.3,
    color: LinearRgba::rgb(0.3, 1.6, 1.1),
};
const VEIN_LIGHT_OUT: f32 = 0.7;
const PICKUP_LIGHT: LightPool = LightPool {
    radius: 1.5,
    brightness: 0.15,
    ..VEIN_LIGHT
};

pub fn plugin(app: &mut App) {
    app.add_systems(Startup, create_crystal_assets)
        .add_observer(add_pickup_gem)
        .add_systems(Update, (sync_veins, stretch_streaks));
}

/// A kind's glowing material and the colour of its light.
struct KindLook {
    glowing: Handle<SceneMaterial>,
    light: LinearRgba,
}

#[derive(Resource)]
struct CrystalAssets {
    /// Radius about 1, for the veins, which scale themselves.
    gems: Vec<Handle<Mesh>>,
    /// The same shapes at pickup size. Pickups can't be scaled: their transform scales
    /// their collider.
    pickup_gems: Vec<Handle<Mesh>>,
    /// By kind ([`kind_index`]).
    kinds: [KindLook; 3],
    /// A vein drilled dry: dark glass.
    spent: Handle<SceneMaterial>,
    /// Unit length behind its base, which sits at the origin across y; tapering to a point.
    streak: Handle<Mesh>,
    /// Added like light.
    streak_glow: Handle<SceneMaterial>,
}

fn kind_index(kind: CrystalKind) -> usize {
    match kind {
        CrystalKind::Common => 0,
        CrystalKind::Rare => 1,
        CrystalKind::Exotic => 2,
    }
}

impl CrystalAssets {
    fn look(&self, kind: CrystalKind) -> &KindLook {
        &self.kinds[kind_index(kind)]
    }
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
    let mut kind_look = |kind: CrystalKind| {
        let color = crystal_color(kind);
        let linear = color.to_linear();
        KindLook {
            glowing: add(StandardMaterial {
                base_color: color,
                emissive: linear * 4.0,
                ..default()
            }),
            light: linear * 1.4,
        }
    };
    let kinds = [
        kind_look(CrystalKind::Common),
        kind_look(CrystalKind::Rare),
        kind_look(CrystalKind::Exotic),
    ];
    commands.insert_resource(CrystalAssets {
        gems,
        pickup_gems,
        kinds,
        spent: add(StandardMaterial {
            base_color: Color::srgb(0.12, 0.13, 0.14),
            perceptual_roughness: 0.3,
            ..default()
        }),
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
        Pickup::Crystals { kind, .. } => {
            let look = assets.look(*kind);
            commands
                .entity(add.entity)
                .insert((
                    Mesh3d(pick(&assets.pickup_gems, add.entity.to_bits())),
                    MeshMaterial3d(look.glowing.clone()),
                ))
                .with_child((
                    Name::new("Crystal light"),
                    LightPool {
                        color: look.light,
                        ..PICKUP_LIGHT
                    },
                ));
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

/// A gem of a rock's vein, a child of its asteroid.
#[derive(Component)]
struct VeinGem;

/// The light of a rock's vein, a child of its asteroid.
#[derive(Component)]
struct VeinLight;

/// Sets a gem into the outline at each point of a deposit's vein when it appears, or its
/// vein changes (a chip or a split), and darkens them and puts out the light once it is
/// drilled dry.
#[allow(clippy::type_complexity)]
fn sync_veins(
    assets: Option<Res<CrystalAssets>>,
    deposits: Query<(Entity, &CrystalDeposit, Option<&Children>), Changed<CrystalDeposit>>,
    vein_gems: Query<(), With<VeinGem>>,
    mut vein_lights: Query<&mut LightPool, With<VeinLight>>,
    mut materials: Query<&mut MeshMaterial3d<SceneMaterial>, With<VeinGem>>,
    mut commands: Commands,
) {
    let Some(assets) = assets else { return };
    for (asteroid, deposit, children) in &deposits {
        let children: Vec<Entity> = children.into_iter().flatten().copied().collect();
        let gems: Vec<Entity> = children
            .iter()
            .copied()
            .filter(|child| vein_gems.contains(*child))
            .collect();
        let look = assets.look(deposit.kind);
        let material = if deposit.reserve > 0 {
            &look.glowing
        } else {
            &assets.spent
        };
        let light = vein_light(deposit, look);
        if gems.len() == deposit.vein.len() {
            for gem in gems {
                if let Ok(mut gem_material) = materials.get_mut(gem)
                    && gem_material.0 != *material
                {
                    gem_material.0 = material.clone();
                }
            }
            for child in &children {
                if let Ok(mut pool) = vein_lights.get_mut(*child) {
                    *pool = light.0;
                }
            }
            continue;
        }
        for child in children {
            if vein_gems.contains(child) || vein_lights.contains(child) {
                commands.entity(child).despawn();
            }
        }
        for (index, point) in deposit.vein.iter().enumerate() {
            let seed = asteroid.to_bits() ^ (index as u64).wrapping_mul(0x2545_f491_4f6c_dd1d);
            commands.spawn((
                Name::new("Vein gem"),
                VeinGem,
                Mesh3d(pick(&assets.gems, seed)),
                MeshMaterial3d(material.clone()),
                vein_gem_transform(&deposit.vein, index, *point),
                ChildOf(asteroid),
            ));
        }
        commands.spawn((
            Name::new("Vein light"),
            VeinLight,
            light.0,
            light.1,
            ChildOf(asteroid),
        ));
    }
}

/// A gem at `point`, the `index`th of `vein`: just inside the outline, long along it, every
/// other one smaller.
fn vein_gem_transform(vein: &[Vec2], index: usize, point: Vec2) -> Transform {
    let previous = vein[index.saturating_sub(1)];
    let next = vein[(index + 1).min(vein.len() - 1)];
    let along = (next - previous).normalize_or(Vec2::X);
    let outward = point.normalize_or(Vec2::Y);
    let size = if index.is_multiple_of(2) {
        VEIN_GEM_SIZE
    } else {
        VEIN_GEM_SIZE * VEIN_GEM_SMALL
    };
    Transform::from_translation((point - outward * VEIN_GEM_INSET).extend(0.0))
        .with_rotation(Quat::from_rotation_z(along.to_angle()))
        .with_scale(Vec3::new(1.5, 0.8, 1.0) * size)
}

/// The light of a vein, out of the rock from its middle point; out once drilled dry.
fn vein_light(deposit: &CrystalDeposit, look: &KindLook) -> (LightPool, Transform) {
    let middle = deposit
        .vein
        .get(deposit.vein.len() / 2)
        .copied()
        .unwrap_or(Vec2::ZERO);
    let outward = middle.normalize_or(Vec2::Y);
    let light = LightPool {
        color: look.light,
        brightness: if deposit.reserve > 0 {
            VEIN_LIGHT.brightness
        } else {
            0.0
        },
        ..VEIN_LIGHT
    };
    let transform = Transform::from_translation((middle + outward * VEIN_LIGHT_OUT).extend(0.0));
    (light, transform)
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

    #[test]
    fn vein_gems_lie_inside_the_outline_along_the_vein() {
        let vein = [
            Vec2::new(5.0, 0.0),
            Vec2::new(5.0, 0.5),
            Vec2::new(5.0, 1.0),
        ];
        let transform = vein_gem_transform(&vein, 1, vein[1]);
        assert!(transform.translation.x < 5.0, "set into the rock");
        let along = transform.rotation * Vec3::X;
        assert!(along.y.abs() > 0.99, "long along the vein: {along}");
        let small = transform.scale.x;
        let large = vein_gem_transform(&vein, 0, vein[0]).scale.x;
        assert!(small < large);
    }
}
