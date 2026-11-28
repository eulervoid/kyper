//! Explosions where ships are destroyed and where the sim's `Explosion`s (mines, seekers) go off:
//! a bright flash and a spray of glowing shards that fade out. Also the dust puff and debris
//! where a chip comes off an asteroid, and the flash where a transport warps out at the
//! arena edge. Presentation only.
//!
//! Triggered by replicated state (`ShipInactive::Destroyed` being added, `Explosion` and
//! `WarpOut` entities, an `AsteroidShape` gaining a cut), not by sim messages, which can be
//! emitted again during a rollback.

use avian2d::prelude::{Position, Rotation, SpatialQuery};
use bevy::prelude::*;
use kyper_sim::geometry::{clip_half_plane, polygon_area, polygon_centroid};
use kyper_sim::light::blocked_by_occluder;
use kyper_sim::prelude::*;

use crate::{GameState, ViewedShip};
use crate::lighting::{GlowMaterial, LightFieldTextures};
use crate::render::{RevealAll, seen_locally};

/// Above the ships and beams, so the flash covers the wreck.
const EXPLOSION_Z: f32 = 0.6;
const FLASH_SECS: f32 = 0.35;
/// Flash radius of a ship explosion. Sim explosions flash out to their blast radius.
const SHIP_FLASH_RADIUS: f32 = 3.0;
const FLASH_COLOR: LinearRgba = LinearRgba::rgb(6.0, 4.0, 2.0);
const SHARD_SECS: f32 = 1.0;
const SHARD_COUNT: usize = 12;
const SHARD_COLOR: LinearRgba = LinearRgba::rgb(5.0, 1.8, 0.5);
/// Dust glows faintly in the dark and brightly where the star or a light reaches it.
const DUST_COLOR: LinearRgba = LinearRgba::rgb(0.03, 0.028, 0.025);
const DUST_LIT_COLOR: LinearRgba = LinearRgba::rgb(0.35, 0.32, 0.28);
const DUST_SECS: f32 = 1.4;
const DEBRIS_COLOR: LinearRgba = LinearRgba::rgb(0.06, 0.055, 0.05);
const DEBRIS_LIT_COLOR: LinearRgba = LinearRgba::rgb(0.7, 0.64, 0.58);
const DEBRIS_SECS: f32 = 0.9;
const WARP_SECS: f32 = 0.5;
const WARP_FLASH_RADIUS: f32 = 7.0;
const WARP_COLOR: LinearRgba = LinearRgba::rgb(3.0, 4.5, 8.0);
/// The streak shoots this far (m) on from the edge, the way the transport flew.
const WARP_STREAK_LENGTH: f32 = 45.0;
const WARP_STREAK_WIDTH: f32 = 4.0;

pub fn plugin(app: &mut App) {
    app.init_resource::<ExplosionAssets>()
        .add_observer(explode_destroyed_ship)
        .add_systems(Update, (show_sim_explosions, show_chip_dust, show_warp_outs, fade_explosions, move_shards));
}

#[derive(Resource)]
struct ExplosionAssets {
    flash: Handle<Mesh>,
    shard: Handle<Mesh>,
    streak: Handle<Mesh>,
}

impl FromWorld for ExplosionAssets {
    fn from_world(world: &mut World) -> Self {
        let mut meshes = world.resource_mut::<Assets<Mesh>>();
        Self {
            flash: meshes.add(Circle::new(1.0).mesh().resolution(32)),
            shard: meshes.add(Triangle2d::new(Vec2::new(0.0, 0.4), Vec2::new(-0.1, -0.3), Vec2::new(0.1, -0.3))),
            // Unit length from its base, which sits at the origin; tapering to a point.
            streak: meshes.add(Triangle2d::new(Vec2::new(-0.5, 0.0), Vec2::new(0.5, 0.0), Vec2::new(0.0, 1.0))),
        }
    }
}

/// Fades its material from `color` to black over `duration`, then despawns. A flash also
/// grows to its radius meanwhile. Gone with the match at the latest.
#[derive(Component)]
#[require(DespawnOnExit<GameState> = DespawnOnExit(GameState::Match))]
struct Fading {
    material: Handle<GlowMaterial>,
    color: LinearRgba,
    /// Added where light reaches; black for the self-lit explosions.
    lit_color: LinearRgba,
    age: f32,
    duration: f32,
    kind: FadingKind,
}

enum FadingKind {
    Flash { radius: f32 },
    Shards,
    Dust { radius: f32 },
    /// Shoots out to `length` while it narrows.
    Streak { length: f32 },
}

/// Marks a sim `Explosion` or `WarpOut` whose effect has been shown.
#[derive(Component)]
struct Shown;

/// A debris shard flying off, slowing down.
#[derive(Component)]
struct Shard {
    velocity: Vec2,
    spin: f32,
}

/// Only for ships the local player could see right before they died: the hidden ones
/// already have `Visibility::Hidden` from `render::apply_sight`, and a glow never reveals
/// a ship (PLAN §7.4).
fn explode_destroyed_ship(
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
    let seed = add.entity.to_bits() as u32;
    spawn_effect(&mut commands, &assets, &textures, &mut materials, at, SHIP_FLASH_RADIUS, seed);
}

/// Sim explosions (mines, seekers) once the viewed ship sees them: they light themselves up, so
/// that is anyone with line of sight (PLAN §7.3). A blast behind a rock stays unseen.
fn show_sim_explosions(
    explosions: Query<(Entity, &Explosion, &Position), Without<Shown>>,
    reveal: Res<RevealAll>,
    local: Option<Single<(Entity, &Sight), With<ViewedShip>>>,
    assets: Res<ExplosionAssets>,
    textures: Res<LightFieldTextures>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    let local = local.map(|single| single.into_inner());
    for (entity, explosion, position) in &explosions {
        if !seen_locally(&reveal, local, entity) {
            continue;
        }
        commands.entity(entity).insert(Shown);
        let seed = entity.to_bits() as u32;
        spawn_effect(&mut commands, &assets, &textures, &mut materials, position.0, explosion.blast.radius, seed);
    }
}

/// A transport warping out: a blue-white flash at the edge and a streak shooting on the way
/// it flew. Transports are always visible, so everyone sees it.
fn show_warp_outs(
    warps: Query<(Entity, &WarpOut, &Position), Without<Shown>>,
    assets: Res<ExplosionAssets>,
    textures: Res<LightFieldTextures>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    for (entity, warp, position) in &warps {
        commands.entity(entity).insert(Shown);
        let material = materials.add(GlowMaterial::new(&textures, WARP_COLOR.into(), Color::BLACK, Color::BLACK));
        let at = position.0.extend(EXPLOSION_Z);
        commands.spawn((
            Name::new("Warp flash"),
            Fading { material: material.clone(), color: WARP_COLOR, lit_color: LinearRgba::BLACK, age: 0.0, duration: WARP_SECS, kind: FadingKind::Flash { radius: WARP_FLASH_RADIUS } },
            Mesh3d(assets.flash.clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_translation(at).with_scale(Vec3::splat(WARP_FLASH_RADIUS * 0.3)),
        ));
        let rotation = Quat::from_rotation_z(Vec2::Y.angle_to(*warp.direction));
        commands.spawn((
            Name::new("Warp streak"),
            Fading { material: material.clone(), color: WARP_COLOR, lit_color: LinearRgba::BLACK, age: 0.0, duration: WARP_SECS, kind: FadingKind::Streak { length: WARP_STREAK_LENGTH } },
            Mesh3d(assets.streak.clone()),
            MeshMaterial3d(material),
            Transform::from_translation(at).with_rotation(rotation).with_scale(Vec3::new(WARP_STREAK_WIDTH, 0.0, 1.0)),
        ));
    }
}

fn spawn_effect(
    commands: &mut Commands,
    assets: &ExplosionAssets,
    textures: &LightFieldTextures,
    materials: &mut Assets<GlowMaterial>,
    at: Vec2,
    flash_radius: f32,
    seed: u32,
) {
    let glow = |color: LinearRgba| GlowMaterial::new(textures, color.into(), Color::BLACK, Color::BLACK);

    let flash_material = materials.add(glow(FLASH_COLOR));
    commands.spawn((
        Name::new("Explosion flash"),
        Fading { material: flash_material.clone(), color: FLASH_COLOR, lit_color: LinearRgba::BLACK, age: 0.0, duration: FLASH_SECS, kind: FadingKind::Flash { radius: flash_radius } },
        Mesh3d(assets.flash.clone()),
        MeshMaterial3d(flash_material),
        Transform::from_translation(at.extend(EXPLOSION_Z)).with_scale(Vec3::splat(flash_radius * 0.3)),
    ));

    // The shards share one material, so they fade together.
    let shard_material = materials.add(glow(SHARD_COLOR));
    let mut random = xorshift(seed ^ at.x.to_bits() ^ at.y.to_bits().rotate_left(16));
    commands
        .spawn((
            Name::new("Explosion shards"),
            Fading { material: shard_material.clone(), color: SHARD_COLOR, lit_color: LinearRgba::BLACK, age: 0.0, duration: SHARD_SECS, kind: FadingKind::Shards },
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
            FadingKind::Flash { radius } => {
                // Expands quickly, then hangs while it fades.
                let growth = 1.0 - (1.0 - progress).powi(3);
                transform.scale = Vec3::splat(radius * (0.3 + 0.7 * growth));
                (1.0 - progress).powi(2)
            }
            FadingKind::Shards => 1.0 - progress,
            FadingKind::Dust { radius } => {
                // Billows out and thins.
                let growth = 1.0 - (1.0 - progress).powi(2);
                transform.scale = Vec3::splat(radius * (0.4 + 0.6 * growth));
                1.0 - progress
            }
            FadingKind::Streak { length } => {
                // Shoots out at once and narrows to a line.
                let growth = 1.0 - (1.0 - progress).powi(4);
                transform.scale = Vec3::new(WARP_STREAK_WIDTH * (1.0 - progress), length * growth, 1.0);
                1.0 - progress
            }
        };
        if let Some(mut material) = materials.get_mut(&fading.material) {
            material.set_unlit_color(fading.color * brightness);
            material.set_star_color(fading.lit_color * brightness);
            material.set_light_source_color(fading.lit_color * brightness);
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

/// The outline (in source space) and cuts of an asteroid when last seen, to tell which
/// cuts are new: each new cut is a chip that came off.
#[derive(Component)]
struct ChipWatch {
    outline: Vec<Vec2>,
    cuts: Vec<Cut>,
}

impl ChipWatch {
    fn of(shape: &AsteroidShape) -> Self {
        Self {
            outline: shape.vertices.iter().map(|&v| v + shape.source_offset).collect(),
            cuts: shape.cuts.clone(),
        }
    }
}

/// A puff of dust and a few bits of rock where a chip came off an asteroid, if the viewed
/// ship has line of sight to the spot. The chip is what the new cut took off the outline
/// as last seen; a chip big enough to fly off as an asteroid gets the puff too.
fn show_chip_dust(
    mut asteroids: Query<(Entity, &AsteroidShape, &Position, &Rotation, Option<&mut ChipWatch>), Changed<AsteroidShape>>,
    reveal: Res<RevealAll>,
    local: Option<Single<(Entity, &Position), With<ViewedShip>>>,
    spatial: SpatialQuery,
    occluders: Query<&Occluder>,
    assets: Res<ExplosionAssets>,
    textures: Res<LightFieldTextures>,
    mut materials: ResMut<Assets<GlowMaterial>>,
    mut commands: Commands,
) {
    let viewer = local.map(|single| single.into_inner().1.0);
    for (asteroid, shape, position, rotation, watch) in &mut asteroids {
        let Some(mut watch) = watch else {
            commands.entity(asteroid).insert(ChipWatch::of(shape));
            continue;
        };
        for cut in shape.cuts.iter().filter(|cut| !watch.cuts.contains(cut)) {
            let chip = clip_half_plane(&watch.outline, cut.point, -cut.normal);
            if chip.len() < 3 {
                continue;
            }
            let outward = *rotation * -cut.normal;
            let to_world = |source: Vec2| position.0 + *rotation * (source - shape.source_offset);
            let tip = chip.iter().copied().max_by(|a, b| a.dot(-cut.normal).total_cmp(&b.dot(-cut.normal)));
            let at = to_world(tip.unwrap_or(cut.point)).lerp(to_world(polygon_centroid(&chip)), 0.5);
            let seen = reveal.0
                || viewer.is_none_or(|viewer| {
                    !blocked_by_occluder(&spatial, &occluders, viewer, at + outward * 0.3, asteroid)
                });
            if seen {
                let z = shape.height * 0.5;
                let seed = asteroid.to_bits() as u32 ^ cut.point.x.to_bits();
                spawn_chip_dust(&mut commands, &assets, &textures, &mut materials, at.extend(z), outward, polygon_area(&chip), seed);
            }
        }
        *watch = ChipWatch::of(shape);
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_chip_dust(
    commands: &mut Commands,
    assets: &ExplosionAssets,
    textures: &LightFieldTextures,
    materials: &mut Assets<GlowMaterial>,
    at: Vec3,
    outward: Vec2,
    area: f32,
    seed: u32,
) {
    let glow = |color: LinearRgba, lit: LinearRgba| GlowMaterial::new(textures, color.into(), lit.into(), lit.into());
    let radius = (area.sqrt() * 1.6).clamp(0.6, 4.0);
    let mut random = xorshift(seed ^ at.x.to_bits() ^ at.y.to_bits().rotate_left(16));

    let dust_material = materials.add(glow(DUST_COLOR, DUST_LIT_COLOR));
    commands.spawn((
        Name::new("Chip dust"),
        Fading { material: dust_material.clone(), color: DUST_COLOR, lit_color: DUST_LIT_COLOR, age: 0.0, duration: DUST_SECS, kind: FadingKind::Dust { radius } },
        Shard { velocity: outward * 1.5, spin: 0.0 },
        Mesh3d(assets.flash.clone()),
        MeshMaterial3d(dust_material),
        Transform::from_translation(at).with_scale(Vec3::splat(radius * 0.4)),
    ));

    let debris_material = materials.add(glow(DEBRIS_COLOR, DEBRIS_LIT_COLOR));
    let count = (area * 8.0).round().clamp(3.0, 10.0) as usize;
    commands
        .spawn((
            Name::new("Chip debris"),
            Fading { material: debris_material.clone(), color: DEBRIS_COLOR, lit_color: DEBRIS_LIT_COLOR, age: 0.0, duration: DEBRIS_SECS, kind: FadingKind::Shards },
            Transform::from_translation(at),
            Visibility::default(),
        ))
        .with_children(|parent| {
            for _ in 0..count {
                let direction = Vec2::from_angle((random() - 0.5) * 2.2).rotate(outward);
                parent.spawn((
                    Shard { velocity: direction * (2.0 + 4.0 * random()), spin: (random() - 0.5) * 16.0 },
                    Mesh3d(assets.shard.clone()),
                    MeshMaterial3d(debris_material.clone()),
                    Transform::from_rotation(Quat::from_rotation_z(random() * std::f32::consts::TAU))
                        .with_scale(Vec3::splat(0.25 + 0.3 * random())),
                ));
            }
        });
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
