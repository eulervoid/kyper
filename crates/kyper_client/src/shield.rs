//! Shield effects: where a shot strikes the shield, the part of the ring it hit lights up
//! briefly; other hits (rock bumps, blasts) shimmer faintly all around; a burst when it
//! breaks. Presentation only.
//!
//! Triggered by the replicated `Shield` state and the `ProjectileHit`s the authoritative
//! sim leaves, not by the sim's `ShieldBroken` message, which can be emitted again during a
//! rollback. The charge last shown is kept per ship, so a rollback that replays to the same
//! charge shows nothing new.

use std::f32::consts::FRAC_PI_2;

use avian2d::prelude::Position;
use bevy::{asset::RenderAssetUsages, mesh::PrimitiveTopology, prelude::*};
use kyper_sim::prelude::*;

use crate::lighting::{GlowMaterial, LightFieldTextures};

/// Above the hull and turret.
const SHIELD_Z: f32 = 0.5;
/// Ring radius around the ship (m); the hull reaches out to 1.44 m at the nose.
pub(crate) const SHIELD_RADIUS: f32 = 1.8;
const SHIMMER_SECS: f32 = 0.25;
const SHIMMER_COLOR: LinearRgba = LinearRgba::rgb(0.25, 0.65, 1.0);
const STRIKE_SECS: f32 = 0.3;
const STRIKE_COLOR: LinearRgba = LinearRgba::rgb(1.2, 3.2, 5.0);
/// Half the angle (rad) of the part of the ring a strike lights up.
const STRIKE_HALF_ANGLE: f32 = 0.55;
const BURST_SECS: f32 = 0.5;
/// How far the burst ring expands, relative to the shield radius.
const BURST_GROWTH: f32 = 2.5;
const BURST_COLOR: LinearRgba = LinearRgba::rgb(2.0, 5.0, 8.0);

pub fn plugin(app: &mut App) {
    app.init_resource::<ShieldAssets>()
        .add_message::<ShieldImpact>()
        .add_systems(
            Update,
            (detect_shield_impacts, show_shield_impacts, show_shield_strikes, fade_shield_effects).chain(),
        );
}

/// A visible change of a ship's shield, derived from its replicated state.
#[derive(Message, Clone, Copy, Debug)]
pub enum ShieldImpact {
    Hit { ship: Entity },
    Break { ship: Entity },
}

/// The shield charge the client last showed for a ship.
#[derive(Component)]
struct ShownCharge(f32);

#[derive(Resource)]
struct ShieldAssets {
    ring: Handle<Mesh>,
    /// The part of the ring a strike lights up, centred on +X.
    arc: Handle<Mesh>,
}

impl FromWorld for ShieldAssets {
    fn from_world(world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        Self {
            ring: meshes.add(Annulus::new(0.88, 1.0).mesh().resolution(48)),
            arc: meshes.add(strike_arc_mesh(STRIKE_HALF_ANGLE, 0.16, 24)),
        }
    }
}

/// A piece of a unit ring centred on +X, `half_angle` (rad) either way, `width` thick in
/// the middle and tapering to nothing at both ends.
fn strike_arc_mesh(half_angle: f32, width: f32, segments: usize) -> Mesh {
    let mut positions = Vec::with_capacity((segments + 1) * 2);
    for step in 0..=segments {
        let along = step as f32 / segments as f32 * 2.0 - 1.0;
        let direction = Vec2::from_angle(along * half_angle);
        let thickness = width * (along * FRAC_PI_2).cos();
        positions.push((direction * (1.0 - thickness)).extend(0.0).to_array());
        positions.push(direction.extend(0.0).to_array());
    }
    let indices = (0..segments as u32)
        .flat_map(|segment| {
            let (inner, outer, next_inner, next_outer) = (segment * 2, segment * 2 + 1, segment * 2 + 2, segment * 2 + 3);
            [inner, outer, next_outer, inner, next_outer, next_inner]
        })
        .collect();
    let count = positions.len();
    Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 0.0, 1.0]; count])
        .with_inserted_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0]; count])
        .with_inserted_indices(bevy::mesh::Indices::U32(indices))
}

/// Where a shot that hit the hull at `point`, flying along `direction`, crossed the shield
/// ring around `center` on its way in: where the shield took it.
pub(crate) fn onto_shield(point: Vec2, direction: Dir2, center: Vec2) -> Vec2 {
    let offset = point - center;
    let along = offset.dot(*direction);
    let discriminant = along * along - offset.length_squared() + SHIELD_RADIUS * SHIELD_RADIUS;
    if discriminant < 0.0 {
        return point;
    }
    point - *direction * (along + discriminant.sqrt())
}

/// A ring around a ship that fades out (and, for a burst, grows) over `duration`.
/// A child of the ship, so it follows it and is hidden with it.
#[derive(Component)]
struct ShieldEffect {
    material: Handle<GlowMaterial>,
    color: LinearRgba,
    age: f32,
    duration: f32,
    growth: f32,
}

fn detect_shield_impacts(
    mut ships: Query<(Entity, &Shield, Option<&mut ShownCharge>), Changed<Shield>>,
    mut impacts: MessageWriter<ShieldImpact>,
    mut commands: Commands,
) {
    for (ship, shield, shown) in &mut ships {
        let Some(mut shown) = shown else {
            commands.entity(ship).insert(ShownCharge(shield.charge));
            continue;
        };
        if shield.charge < shown.0 {
            impacts.write(if shield.is_broken() {
                ShieldImpact::Break { ship }
            } else {
                ShieldImpact::Hit { ship }
            });
        }
        shown.0 = shield.charge;
    }
}

/// A child of the ship, so it is drawn only in the views whose player sees the ship
/// (`render::apply_sight`): a shimmer never reveals a ship (PLAN §7.4).
/// A hit by a shot is shown where it struck (`show_shield_strikes`), so only other hits
/// shimmer all around.
fn show_shield_impacts(
    mut impacts: MessageReader<ShieldImpact>,
    strikes: Query<&ProjectileHit>,
    assets: Res<ShieldAssets>,
    textures: Res<LightFieldTextures>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    for impact in impacts.read() {
        let (ship, color, duration, growth) = match *impact {
            ShieldImpact::Hit { ship } => {
                let struck = strikes.iter().any(|hit| hit.target == ship && hit.surface == HitSurface::Shield);
                if struck {
                    continue;
                }
                (ship, SHIMMER_COLOR, SHIMMER_SECS, 1.0)
            }
            ShieldImpact::Break { ship } => (ship, BURST_COLOR, BURST_SECS, BURST_GROWTH),
        };
        let effect = spawn_shield_effect(&mut commands, &mut materials, &textures, assets.ring.clone(), color, duration, growth, Quat::IDENTITY);
        commands.entity(ship).add_child(effect);
    }
}

/// The part of the ring a shot struck lights up, turned with the ship.
fn show_shield_strikes(
    strikes: Query<(&ProjectileHit, &Position), Added<ProjectileHit>>,
    ships: Query<(&Position, &Transform), With<Shield>>,
    assets: Res<ShieldAssets>,
    textures: Res<LightFieldTextures>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    for (hit, position) in &strikes {
        if hit.surface != HitSurface::Shield {
            continue;
        }
        let Ok((center, ship_transform)) = ships.get(hit.target) else { continue };
        let struck = onto_shield(position.0, hit.direction, center.0) - center.0;
        let local = ship_transform.rotation.inverse() * struck.extend(0.0);
        let turn = Quat::from_rotation_z(local.y.atan2(local.x));
        let effect = spawn_shield_effect(&mut commands, &mut materials, &textures, assets.arc.clone(), STRIKE_COLOR, STRIKE_SECS, 1.0, turn);
        commands.entity(hit.target).add_child(effect);
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_shield_effect(
    commands: &mut Commands,
    materials: &mut Assets<GlowMaterial>,
    textures: &LightFieldTextures,
    mesh: Handle<Mesh>,
    color: LinearRgba,
    duration: f32,
    growth: f32,
    rotation: Quat,
) -> Entity {
    let material = materials.add(GlowMaterial::new(textures, color.into(), Color::BLACK, Color::BLACK));
    commands
        .spawn((
            Name::new("Shield effect"),
            ShieldEffect { material: material.clone(), color, age: 0.0, duration, growth },
            Mesh3d(mesh),
            MeshMaterial3d(material),
            Transform::from_xyz(0.0, 0.0, SHIELD_Z).with_rotation(rotation).with_scale(Vec3::splat(SHIELD_RADIUS)),
        ))
        .id()
}

fn fade_shield_effects(
    time: Res<Time>,
    mut effects: Query<(Entity, &mut ShieldEffect, &mut Transform)>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    for (entity, mut effect, mut transform) in &mut effects {
        effect.age += time.delta_secs();
        let progress = effect.age / effect.duration;
        if progress >= 1.0 {
            commands.entity(entity).despawn();
            continue;
        }
        let expansion = 1.0 - (1.0 - progress).powi(3);
        let scale = SHIELD_RADIUS * (1.0 + (effect.growth - 1.0) * expansion);
        transform.scale = Vec3::new(scale, scale, 1.0);
        if let Some(mut material) = materials.get_mut(&effect.material) {
            material.set_unlit_color(effect.color * (1.0 - progress).powi(2));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shield_hit_shows_where_the_shot_crossed_the_ring() {
        // Shot flying +Y, hitting the hull 1 m below the centre.
        let at = onto_shield(Vec2::new(0.0, -1.0), Dir2::Y, Vec2::ZERO);
        assert!((at - Vec2::new(0.0, -SHIELD_RADIUS)).length() < 1e-4, "{at}");
        // Off-centre: still on the ring, on the near side.
        let at = onto_shield(Vec2::new(1.0, -1.0), Dir2::Y, Vec2::ZERO);
        assert!((at.length() - SHIELD_RADIUS).abs() < 1e-4 && at.y < -1.0, "{at}");
    }
}
