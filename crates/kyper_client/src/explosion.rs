//! Explosions where ships are destroyed: a bright flash and a spray of glowing shards
//! that fade out. Presentation only.
//!
//! Triggered by `ShipInactive::Destroyed` being added, not by the `health::Destroyed`
//! message: the component is replicated and predicted, while messages can be emitted
//! again during a rollback.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::lighting::{GlowMaterial, LightFieldTextures};

/// Above the ships and beams, so the flash covers the wreck.
const EXPLOSION_Z: f32 = 0.6;
const FLASH_SECS: f32 = 0.35;
const FLASH_RADIUS: f32 = 3.0;
const FLASH_COLOR: LinearRgba = LinearRgba::rgb(6.0, 4.0, 2.0);
const SHARD_SECS: f32 = 1.0;
const SHARD_COUNT: usize = 12;
const SHARD_COLOR: LinearRgba = LinearRgba::rgb(5.0, 1.8, 0.5);

pub fn plugin(app: &mut App) {
    app.init_resource::<ExplosionAssets>()
        .add_observer(spawn_explosion)
        .add_systems(Update, (fade_explosions, move_shards));
}

#[derive(Resource)]
struct ExplosionAssets {
    flash: Handle<Mesh>,
    shard: Handle<Mesh>,
}

impl FromWorld for ExplosionAssets {
    fn from_world(world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        Self {
            flash: meshes.add(Circle::new(1.0).mesh().resolution(32)),
            shard: meshes.add(Triangle2d::new(Vec2::new(0.0, 0.4), Vec2::new(-0.1, -0.3), Vec2::new(0.1, -0.3))),
        }
    }
}

/// Fades its material from `color` to black over `duration`, then despawns. A flash also
/// grows to `FLASH_RADIUS` meanwhile. Gone with the match at the latest.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
struct Fading {
    material: Handle<GlowMaterial>,
    color: LinearRgba,
    age: f32,
    duration: f32,
    kind: FadingKind,
}

enum FadingKind {
    Flash,
    Shards,
}

/// A debris shard flying off, slowing down.
#[derive(Component)]
struct Shard {
    velocity: Vec2,
    spin: f32,
}

/// Only for ships the local player could see right before they died: the hidden ones
/// already have `Visibility::Hidden` from `render::apply_sight`, and a glow never reveals
/// a ship (PLAN §7.4).
fn spawn_explosion(
    add: On<Add<ShipInactive>>,
    ships: Query<(&ShipInactive, &Visibility)>,
    assets: Res<ExplosionAssets>,
    textures: Res<LightFieldTextures>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    let Ok((&inactive, visibility)) = ships.get(add.entity) else {
        return;
    };
    let at = match inactive {
        ShipInactive::Destroyed { at, .. } => at,
        ShipInactive::Aboard | ShipInactive::Extracted { .. } => return,
    };
    if *visibility == Visibility::Hidden {
        return;
    }
    let glow = |color: LinearRgba| GlowMaterial::new(&textures, color.into(), Color::BLACK, Color::BLACK);

    let flash_material = materials.add(glow(FLASH_COLOR));
    commands.spawn((
        Name::new("Explosion flash"),
        Fading { material: flash_material.clone(), color: FLASH_COLOR, age: 0.0, duration: FLASH_SECS, kind: FadingKind::Flash },
        Mesh3d(assets.flash.clone()),
        MeshMaterial3d(flash_material),
        Transform::from_translation(at.extend(EXPLOSION_Z)).with_scale(Vec3::splat(FLASH_RADIUS * 0.3)),
    ));

    // The shards share one material, so they fade together.
    let shard_material = materials.add(glow(SHARD_COLOR));
    let mut random = xorshift(add.entity.to_bits() as u32 ^ at.x.to_bits() ^ at.y.to_bits().rotate_left(16));
    commands
        .spawn((
            Name::new("Explosion shards"),
            Fading { material: shard_material.clone(), color: SHARD_COLOR, age: 0.0, duration: SHARD_SECS, kind: FadingKind::Shards },
            Transform::from_translation(at.extend(EXPLOSION_Z)),
            Visibility::default(),
        ))
        .with_children(|parent| {
            for i in 0..SHARD_COUNT {
                let angle = (i as f32 + random()) / SHARD_COUNT as f32 * std::f32::consts::TAU;
                let direction = Vec2::from_angle(angle);
                parent.spawn((
                    Shard {
                        velocity: direction * (8.0 + 12.0 * random()),
                        spin: (random() - 0.5) * 20.0,
                    },
                    Mesh3d(assets.shard.clone()),
                    MeshMaterial3d(shard_material.clone()),
                    Transform::from_rotation(Quat::from_rotation_z(angle - std::f32::consts::FRAC_PI_2))
                        .with_scale(Vec3::splat(0.7 + random())),
                ));
            }
        });
}

fn fade_explosions(
    time: Res<Time>,
    mut explosions: Query<(Entity, &mut Fading, &mut Transform)>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    for (entity, mut fading, mut transform) in &mut explosions {
        fading.age += time.delta_secs();
        let progress = fading.age / fading.duration;
        if progress >= 1.0 {
            commands.entity(entity).despawn();
            continue;
        }
        let brightness = match fading.kind {
            FadingKind::Flash => {
                // Expands quickly, then hangs while it fades.
                let growth = 1.0 - (1.0 - progress).powi(3);
                transform.scale = Vec3::splat(FLASH_RADIUS * (0.3 + 0.7 * growth));
                (1.0 - progress).powi(2)
            }
            FadingKind::Shards => 1.0 - progress,
        };
        if let Some(mut material) = materials.get_mut(&fading.material) {
            material.set_unlit_color(fading.color * brightness);
        }
    }
}

fn move_shards(time: Res<Time>, mut shards: Query<(&mut Shard, &mut Transform)>) {
    let delta = time.delta_secs();
    for (mut shard, mut transform) in &mut shards {
        transform.translation += (shard.velocity * delta).extend(0.0);
        transform.rotate_z(shard.spin * delta);
        shard.velocity *= (-2.0 * delta).exp();
    }
}

/// Small deterministic hash for scattering the shards; decoration needs no sim RNG.
fn xorshift(seed: u32) -> impl FnMut() -> f32 {
    let mut state = seed.max(1);
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    }
}
