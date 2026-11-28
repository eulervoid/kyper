//! Minimal visuals: extruded polygons for ships and asteroids, a starfield far below,
//! a faint dust sheet that shows the star's light and the asteroids' shadows, and a faint
//! grid so motion is readable.
//!
//! Lighting traces the simulation's light model (`crate::lighting`), so the shadows drawn
//! are the shadows that hide ships. Ships, canisters, mines, seekers and sentries the local
//! ship can't see aren't drawn.

use std::f32::consts::FRAC_PI_2;

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::{arena::ArenaConfig, prelude::*};

const CRYSTAL_COLOR: Color = Color::srgb(0.4, 1.0, 0.8);
pub const SHIELD_CHARGE_COLOR: Color = Color::srgb(0.45, 0.8, 1.0);
pub const REPAIR_KIT_COLOR: Color = Color::srgb(1.0, 0.6, 0.25);

const BEAM_Z: f32 = 0.4;
/// Height of the reference grid, just below the ships.
const GRID_Z: f32 = -0.3;
/// Height of the dust sheet, just below the grid.
const DUST_Z: f32 = -0.35;
/// Ship model: hull thickness, and the turret sitting on top of it.
const HULL_HEIGHT: f32 = 0.4;
const TURRET_Z: f32 = 0.3;
/// Arrowhead outline inside the hull collider (`SHIP_HULL`), notched at the back where
/// the engine glows.
const HULL_OUTLINE: [Vec2; 4] = [
    Vec2::new(0.0, 1.0),
    Vec2::new(-0.7, -0.7),
    Vec2::new(0.0, -0.35),
    Vec2::new(0.7, -0.7),
];

use crate::{
    LocalShip, ViewedShip,
    lighting::{GlowMaterial, LightFieldTextures, LitMaterial},
};
use crate::asteroid_mesh::{self, fragment_mesh};

pub fn plugin(app: &mut App) {
    app.insert_resource(ClearColor(Color::srgb(0.0, 0.0, 0.0)))
        .init_resource::<RevealAll>()
        .init_resource::<SolidMaterials>()
        .add_observer(add_asteroid_visuals)
        .add_observer(add_projectile_visuals)
        .add_observer(add_pickup_visuals)
        .add_observer(add_canister_visuals)
        .add_observer(add_mine_visuals)
        .add_observer(add_seeker_visuals)
        .add_observer(add_sentry_visuals)
        .add_observer(add_transport_visuals)
        .add_systems(
            Startup,
            (
                spawn_dust,
                spawn_starfield,
                spawn_nebula,
                spawn_grid,
                create_projectile_assets,
                create_pickup_assets,
            ),
        )
        .add_systems(
            Update,
            (
                draw_reference,
                follow_grid,
                add_ship_visuals,
                orient_turrets,
                toggle_reveal_all,
                apply_sight,
                draw_beams,
                draw_crystals,
                draw_canister_fill,
                blink_armed_mines,
                point_seeker_flames,
                aim_sentries,
                draw_transports,
                draw_evac_pointer,
            ),
        );
}

/// Shared materials of the solid meshes.
#[derive(Resource)]
struct SolidMaterials {
    asteroid: Handle<LitMaterial>,
    canister: Handle<LitMaterial>,
    mine: Handle<LitMaterial>,
    mine_light: Handle<StandardMaterial>,
    seeker: Handle<LitMaterial>,
    seeker_flame: Handle<StandardMaterial>,
    sentry: Handle<LitMaterial>,
    sentry_head: Handle<LitMaterial>,
    sentry_lens: Handle<StandardMaterial>,
    transport: Handle<LitMaterial>,
    local_ship: ShipMaterials,
    other_ship: ShipMaterials,
}

struct ShipMaterials {
    hull: Handle<LitMaterial>,
    turret: Handle<LitMaterial>,
    engine: Handle<StandardMaterial>,
}

impl FromWorld for SolidMaterials {
    fn from_world(world: &mut World) -> Self {
        let textures = world.resource::<LightFieldTextures>().clone();
        let lit = |world: &mut World, color: Color, emissive: LinearRgba| {
            world
                .resource_mut::<Assets<LitMaterial>>()
                .add(LitMaterial::new(&textures, color, emissive))
        };
        let ship = |world: &mut World, color: Color| {
            let turret_color = color.mix(&Color::WHITE, 0.45);
            ShipMaterials {
                hull: lit(world, color, color.to_linear() * 0.3),
                turret: lit(world, turret_color, turret_color.to_linear() * 0.3),
                engine: world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                    base_color: Color::WHITE,
                    emissive: color.mix(&Color::WHITE, 0.3).to_linear() * 12.0,
                    ..default()
                }),
            }
        };
        Self {
            asteroid: lit(world, asteroid_mesh::SURFACE_COLOR, LinearRgba::BLACK),
            canister: lit(world, Color::srgb(0.75, 0.7, 0.3), LinearRgba::BLACK),
            mine: lit(world, Color::srgb(0.35, 0.33, 0.32), LinearRgba::BLACK),
            mine_light: world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                base_color: Color::WHITE,
                emissive: LinearRgba::rgb(14.0, 1.5, 0.6),
                unlit: true,
                ..default()
            }),
            seeker: lit(world, Color::srgb(0.45, 0.2, 0.18), LinearRgba::rgb(0.08, 0.0, 0.0)),
            seeker_flame: world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                base_color: Color::WHITE,
                emissive: LinearRgba::rgb(10.0, 3.0, 0.4),
                unlit: true,
                ..default()
            }),
            sentry: lit(world, Color::srgb(0.32, 0.3, 0.34), LinearRgba::BLACK),
            sentry_head: lit(world, Color::srgb(0.6, 0.3, 0.26), LinearRgba::rgb(0.06, 0.01, 0.0)),
            sentry_lens: world.resource_mut::<Assets<StandardMaterial>>().add(StandardMaterial {
                base_color: Color::WHITE,
                emissive: LinearRgba::rgb(12.0, 11.0, 8.0),
                unlit: true,
                ..default()
            }),
            transport: lit(world, Color::srgb(0.55, 0.58, 0.62), LinearRgba::BLACK),
            local_ship: ship(world, Color::srgb(0.3, 0.8, 1.0)),
            other_ship: ship(world, Color::srgb(1.0, 0.4, 0.3)),
        }
    }
}

/// Faint, additive dust sheet just below the plane. Lit space glows softly, the
/// asteroids' shadows (and the darkness outside light sources) stay black, and the stars
/// shine through.
fn spawn_dust(
    mut commands: Commands,
    arena: Res<ArenaConfig>,
    textures: Res<LightFieldTextures>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    commands.spawn((
        Name::new("Dust"),
        Mesh3d(meshes.add(Circle::new(arena.radius + 60.0).mesh().resolution(128))),
        MeshMaterial3d(materials.add(GlowMaterial::new(
            &textures,
            Color::BLACK,
            Color::srgb(0.06, 0.068, 0.095),
            Color::srgb(0.05, 0.055, 0.065),
        ))),
        Transform::from_xyz(0.0, 0.0, DUST_Z),
    ));
}

const GRID_SPACING: f32 = 10.0;
const GRID_CELLS: i32 = 18;

#[derive(Component)]
struct ReferenceGrid;

/// Very faint grid around the player so motion is readable. An additive mesh, a little
/// brighter where lit; it never occludes the dust or stars.
fn spawn_grid(
    mut commands: Commands,
    textures: Res<LightFieldTextures>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<GlowMaterial>>,
) {
    let half = GRID_CELLS as f32 * GRID_SPACING * 0.5;
    let width = 0.06;
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();
    let mut quad = |min: Vec2, max: Vec2| {
        let base = positions.len() as u32;
        positions.extend([[min.x, min.y, 0.0], [max.x, min.y, 0.0], [max.x, max.y, 0.0], [min.x, max.y, 0.0]]);
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    };
    for i in 0..=GRID_CELLS {
        let offset = -half + i as f32 * GRID_SPACING;
        quad(Vec2::new(offset - width, -half), Vec2::new(offset + width, half));
        quad(Vec2::new(-half, offset - width), Vec2::new(half, offset + width));
    }
    let normals = vec![[0.0, 0.0, 1.0]; positions.len()];
    let mesh = Mesh::new(PrimitiveTopology::TriangleList, RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
        .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
        .with_inserted_indices(Indices::U32(indices));
    commands.spawn((
        Name::new("Grid"),
        ReferenceGrid,
        Mesh3d(meshes.add(mesh)),
        MeshMaterial3d(materials.add(GlowMaterial::new(
            &textures,
            Color::srgb(0.012, 0.016, 0.024),
            Color::srgb(0.012, 0.016, 0.024),
            Color::srgb(0.012, 0.016, 0.024),
        ))),
        Transform::from_xyz(0.0, 0.0, GRID_Z),
    ));
}

/// Keep the grid around the player, snapped to whole cells so the lines don't swim.
fn follow_grid(
    local: Option<Single<&Transform, (With<ViewedShip>, Without<ReferenceGrid>)>>,
    mut grid: Single<&mut Transform, With<ReferenceGrid>>,
) {
    let Some(ship) = local else { return };
    let snapped = (ship.translation.truncate() / GRID_SPACING).round() * GRID_SPACING;
    grid.translation = snapped.extend(GRID_Z);
}

/// Faint coloured noise far behind everything: a hint of nebula.
fn spawn_nebula(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    mut images: ResMut<Assets<Image>>,
) {
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    const SIZE: u32 = 256;
    // Two independent fBm fields blend between a few dim colours.
    let deep_blue = Vec3::new(0.05, 0.08, 0.22);
    let violet = Vec3::new(0.18, 0.06, 0.22);
    let teal = Vec3::new(0.03, 0.16, 0.17);
    let mut data = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    for y in 0..SIZE {
        for x in 0..SIZE {
            let p = Vec2::new(x as f32, y as f32) / SIZE as f32 * 4.0;
            let a = fbm(p, 11);
            let b = fbm(p + Vec2::new(5.2, 1.3), 23);
            let color = deep_blue.lerp(violet, b).lerp(teal, (a - 0.5).max(0.0) * 1.5);
            // Mostly dark, with soft brighter clouds.
            let brightness = ((a - 0.3) * 1.8).clamp(0.0, 1.0).powi(2) * 1.6;
            let rgb = color * brightness;
            data.extend([rgb.x, rgb.y, rgb.z].map(|c| (c.clamp(0.0, 1.0) * 255.0) as u8));
            data.push(255);
        }
    }
    let image = Image::new(
        Extent3d { width: SIZE, height: SIZE, depth_or_array_layers: 1 },
        TextureDimension::D2,
        data,
        TextureFormat::Rgba8UnormSrgb,
        RenderAssetUsages::RENDER_WORLD,
    );
    commands.spawn((
        Name::new("Nebula"),
        Mesh3d(meshes.add(Rectangle::new(2400.0, 2400.0))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color_texture: Some(images.add(image)),
            unlit: true,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.0, -700.0),
    ));
}

/// Fractal value noise in 0..1.
fn fbm(p: Vec2, seed: u32) -> f32 {
    let mut sum = 0.0;
    let mut amplitude = 0.5;
    let mut frequency = 1.0;
    for octave in 0..5 {
        sum += amplitude * value_noise(p * frequency, seed.wrapping_add(octave * 101));
        amplitude *= 0.5;
        frequency *= 2.0;
    }
    sum / 0.97
}

fn value_noise(p: Vec2, seed: u32) -> f32 {
    let hash = |x: i32, y: i32| {
        let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841) ^ seed.wrapping_mul(0xcb1a_b31f);
        h ^= h >> 13;
        h = h.wrapping_mul(0x5bd1_e995);
        h ^= h >> 15;
        h as f32 / u32::MAX as f32
    };
    let cell = p.floor();
    let t = p - cell;
    let t = t * t * (Vec2::splat(3.0) - 2.0 * t);
    let (x, y) = (cell.x as i32, cell.y as i32);
    let bottom = hash(x, y) + (hash(x + 1, y) - hash(x, y)) * t.x;
    let top = hash(x, y + 1) + (hash(x + 1, y + 1) - hash(x, y + 1)) * t.x;
    bottom + (top - bottom) * t.y
}

/// Distant stars far below the playfield; they parallax gently as the camera moves.
fn spawn_starfield(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mesh = meshes.add(Sphere::new(1.0).mesh().ico(0).unwrap());
    let shades = [
        Color::srgb(0.75, 0.8, 1.0),
        Color::srgb(1.0, 0.92, 0.8),
        Color::srgb(0.9, 0.9, 0.95),
    ]
    .map(|color| {
        materials.add(StandardMaterial {
            base_color: color,
            unlit: true,
            ..default()
        })
    });
    // Small deterministic hash; the starfield is decoration and needs no seeded sim RNG.
    let mut state: u32 = 0x9e37_79b9;
    let mut random = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        state as f32 / u32::MAX as f32
    };
    for _ in 0..2500 {
        let depth = 60.0 + random() * 400.0;
        let spread = 250.0 + depth * 0.6;
        let position = Vec3::new(
            (random() - 0.5) * 2.0 * spread,
            (random() - 0.5) * 2.0 * spread,
            -depth,
        );
        // Mostly faint pinpricks, a few brighter ones.
        let size = depth * 0.0005 * (1.0 + 2.5 * random().powi(6));
        commands.spawn((
            Name::new("Star dot"),
            Mesh3d(mesh.clone()),
            MeshMaterial3d(shades[(random() * 3.0) as usize % 3].clone()),
            Transform::from_translation(position).with_scale(Vec3::splat(size)),
            ));
    }
}

/// Debug: draw everything regardless of what the local ship can see (F4).
#[derive(Resource, Default)]
pub struct RevealAll(bool);

/// Whether the viewed ship (`local`) sees `entity`: itself, anything in its sight, and
/// everything when revealed or without a viewed ship.
pub fn seen_locally(reveal: &RevealAll, local: Option<(Entity, &Sight)>, entity: Entity) -> bool {
    match local {
        _ if reveal.0 => true,
        Some((local_ship, _)) if local_ship == entity => true,
        Some((_, sight)) => sight.visible.contains(&entity),
        None => true,
    }
}

fn toggle_reveal_all(keys: Res<ButtonInput<KeyCode>>, mut reveal: ResMut<RevealAll>) {
    if keys.just_pressed(KeyCode::F4) {
        reveal.0 = !reveal.0;
        info!("reveal all: {}", reveal.0);
    }
}

/// Hide inactive ships, and ships, canisters, mines, seekers and sentries the local ship
/// can't see.
fn apply_sight(
    reveal: Res<RevealAll>,
    local: Option<Single<(Entity, &Sight), With<ViewedShip>>>,
    mut observables: Query<(Entity, &mut Visibility, Has<ShipInactive>), With<Observable>>,
) {
    let local = local.map(|single| single.into_inner());
    for (entity, mut visibility, inactive) in &mut observables {
        let shown = seen_locally(&reveal, local, entity) && !inactive;
        visibility.set_if_neq(if shown {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

#[derive(Resource)]
struct ProjectileAssets {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

fn create_projectile_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.insert_resource(ProjectileAssets {
        // Capsules are aligned with local Y, which is the projectile's direction of travel.
        mesh: meshes.add(Capsule3d::new(0.08, 0.9)),
        material: materials.add(StandardMaterial {
            base_color: Color::srgb(1.0, 0.8, 0.4),
            emissive: LinearRgba::rgb(12.0, 6.0, 1.5),
            unlit: true,
            ..default()
        }),
    });
}

fn add_projectile_visuals(
    add: On<Add<Projectile>>,
    assets: Option<Res<ProjectileAssets>>,
    mut commands: Commands,
) {
    let Some(assets) = assets else { return };
    commands.entity(add.entity).insert((
        Mesh3d(assets.mesh.clone()),
        MeshMaterial3d(assets.material.clone()),
    ));
}

struct PickupLook {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

/// One look per kind of pickup: crystal chunks are gems, shield charges small glowing
/// blue cells, repair kits small orange boxes.
#[derive(Resource)]
struct PickupAssets {
    crystal: PickupLook,
    shield_charge: PickupLook,
    repair_kit: PickupLook,
}

fn create_pickup_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    config: Res<PickupConfig>,
) {
    let radius = config.radius;
    let mut glowing = |base_color: Color, emissive: LinearRgba| {
        materials.add(StandardMaterial { base_color, emissive, ..default() })
    };
    commands.insert_resource(PickupAssets {
        crystal: PickupLook {
            mesh: meshes.add(Sphere::new(radius).mesh().ico(1).unwrap()),
            material: glowing(CRYSTAL_COLOR, LinearRgba::rgb(1.5, 5.0, 3.5)),
        },
        shield_charge: PickupLook {
            // Axis along Z, so the cell reads as a disc from above.
            mesh: meshes.add(
                Cylinder::new(radius, radius * 0.8)
                    .mesh()
                    .resolution(8)
                    .build()
                    .rotated_by(Quat::from_rotation_x(FRAC_PI_2)),
            ),
            material: glowing(SHIELD_CHARGE_COLOR, LinearRgba::rgb(1.0, 2.6, 4.0)),
        },
        repair_kit: PickupLook {
            mesh: meshes.add(Cuboid::from_length(radius * 1.5)),
            material: glowing(REPAIR_KIT_COLOR, LinearRgba::rgb(4.0, 1.6, 0.4)),
        },
    });
}

fn add_pickup_visuals(
    add: On<Add<Pickup>>,
    assets: Option<Res<PickupAssets>>,
    pickups: Query<&Pickup>,
    mut commands: Commands,
) {
    let (Some(assets), Ok(pickup)) = (assets, pickups.get(add.entity)) else { return };
    let look = match pickup {
        Pickup::Crystals { .. } => &assets.crystal,
        Pickup::Item(ItemKind::ShieldCharge) => &assets.shield_charge,
        Pickup::Item(ItemKind::RepairKit) => &assets.repair_kit,
    };
    commands
        .entity(add.entity)
        .insert((Mesh3d(look.mesh.clone()), MeshMaterial3d(look.material.clone())));
}

fn add_canister_visuals(
    add: On<Add<Canister>>,
    config: Res<CanisterConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let size = config.half_size * 2.0;
    commands.entity(add.entity).insert((
        Mesh3d(meshes.add(Cuboid::new(size.x, size.y, 0.8))),
        MeshMaterial3d(materials.canister.clone()),
    ));
}

/// The warning light on top of a mine, lit while it is armed.
#[derive(Component)]
struct MineLight;

/// A faceted ball with a warning light on top. Both stay hidden with the mine itself, so
/// the light never gives away a mine the local player can't see.
fn add_mine_visuals(
    add: On<Add<Mine>>,
    config: Res<MineConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let body = meshes.add(Sphere::new(config.radius).mesh().ico(1).unwrap());
    let light = meshes.add(Sphere::new(config.radius * 0.45).mesh().ico(1).unwrap());
    commands.entity(add.entity).insert((Mesh3d(body), MeshMaterial3d(materials.mine.clone()))).with_child((
        MineLight,
        Mesh3d(light),
        MeshMaterial3d(materials.mine_light.clone()),
        Transform::from_xyz(0.0, 0.0, config.radius * 0.8),
        Visibility::Hidden,
    ));
}

/// Armed mines blink, faster as they are about to go off.
fn blink_armed_mines(
    tick: Res<SimTick>,
    mines: Query<(&Mine, &Children)>,
    mut lights: Query<&mut Visibility, With<MineLight>>,
) {
    for (mine, children) in &mines {
        let on = match *mine {
            Mine::Idle => false,
            Mine::Armed { detonate_tick } => {
                let period = if detonate_tick.saturating_sub(tick.0) < 16 { 4 } else { 8 };
                tick.0 % period < period / 2
            }
        };
        for &child in children {
            if let Ok(mut visibility) = lights.get_mut(child) {
                visibility.set_if_neq(if on { Visibility::Inherited } else { Visibility::Hidden });
            }
        }
    }
}

/// The thruster flame of a seeker, shown while it hunts.
#[derive(Component)]
struct SeekerFlame;

/// Length of a seeker's flame, relative to its radius.
const SEEKER_FLAME_LENGTH: f32 = 3.0;

/// A faceted reddish ball with a thruster flame. The flame stays hidden with the seeker
/// itself.
fn add_seeker_visuals(
    add: On<Add<Seeker>>,
    config: Res<SeekerConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let body = meshes.add(Sphere::new(config.radius).mesh().ico(1).unwrap());
    let flame = meshes.add(Cone { radius: config.radius * 0.75, height: config.radius * SEEKER_FLAME_LENGTH });
    commands.entity(add.entity).insert((Mesh3d(body), MeshMaterial3d(materials.seeker.clone()))).with_child((
        SeekerFlame,
        Mesh3d(flame),
        MeshMaterial3d(materials.seeker_flame.clone()),
        Transform::default(),
        Visibility::Hidden,
    ));
}

/// While a seeker hunts, its flame points away from the target (where it thrusts) and
/// flickers. The seeker body spins freely, so the flame's local transform undoes the spin.
fn point_seeker_flames(
    time: Res<Time>,
    config: Res<SeekerConfig>,
    seekers: Query<(&Seeker, &Transform, &Children), Without<SeekerFlame>>,
    targets: Query<&Transform, Without<SeekerFlame>>,
    mut flames: Query<(&mut Transform, &mut Visibility), With<SeekerFlame>>,
) {
    for (seeker, transform, children) in &seekers {
        let towards = match *seeker {
            Seeker::Hunting { target, .. } => targets
                .get(target)
                .ok()
                .and_then(|target| (target.translation - transform.translation).truncate().try_normalize()),
            Seeker::Drifting { .. } | Seeker::Spent => None,
        };
        for &child in children {
            let Ok((mut flame, mut visibility)) = flames.get_mut(child) else { continue };
            let Some(towards) = towards else {
                visibility.set_if_neq(Visibility::Hidden);
                continue;
            };
            visibility.set_if_neq(Visibility::Inherited);
            let flicker = 0.85 + 0.15 * (time.elapsed_secs() * 47.0).sin();
            let length = config.radius * SEEKER_FLAME_LENGTH;
            let back = (-towards).extend(0.0);
            let local = Transform {
                // The cone tapers towards +Y, away from the body.
                translation: back * (config.radius + length * 0.5 * flicker),
                rotation: Quat::from_rotation_arc(Vec3::Y, back),
                scale: Vec3::new(1.0, flicker, 1.0),
            };
            *flame = Transform {
                translation: transform.rotation.inverse() * local.translation,
                rotation: transform.rotation.inverse() * local.rotation,
                scale: local.scale,
            };
        }
    }
}

/// The turning head of a sentry: searchlight and gun.
#[derive(Component)]
struct SentryHead;

/// The searchlight's lens, lit while the sentry works.
#[derive(Component)]
struct SentryLens;

/// A squat base on the rock with a head on top that carries the barrel and the
/// searchlight. All of it stays hidden with the sentry itself.
fn add_sentry_visuals(
    add: On<Add<Sentry>>,
    config: Res<SentryConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let size = config.half_size * 2.0;
    let base = meshes.add(Cuboid::new(size.x, size.y, 0.6));
    let head = meshes.add(Cuboid::new(0.6, 0.5, 0.35));
    let barrel = meshes.add(Capsule3d::new(0.08, 1.0));
    let lens = meshes.add(Cylinder::new(0.18, 0.1));
    commands.entity(add.entity).insert((Mesh3d(base), MeshMaterial3d(materials.sentry.clone()))).with_child((
        SentryHead,
        Mesh3d(head),
        MeshMaterial3d(materials.sentry_head.clone()),
        Transform::from_xyz(0.0, 0.0, 0.45),
        children![
            // Capsules and cylinders are aligned with local Y, the aim.
            (Mesh3d(barrel), MeshMaterial3d(materials.sentry_head.clone()), Transform::from_xyz(0.14, 0.6, 0.0)),
            (
                SentryLens,
                Mesh3d(lens),
                MeshMaterial3d(materials.sentry_lens.clone()),
                Transform::from_xyz(-0.14, 0.27, 0.0),
            ),
        ],
    ));
}

/// Turn sentry heads to their aim; a dead sentry's lens goes dark.
fn aim_sentries(
    sentries: Query<(&Sentry, &Children)>,
    mut heads: Query<(&mut Transform, &Children), With<SentryHead>>,
    mut lenses: Query<&mut Visibility, With<SentryLens>>,
) {
    for (sentry, children) in &sentries {
        let aim = match *sentry {
            Sentry::Active { aim, .. } => Some(aim),
            Sentry::Dead => None,
        };
        for &child in children {
            let Ok((mut transform, head_children)) = heads.get_mut(child) else { continue };
            if let Some(aim) = aim {
                transform.rotation = Quat::from_rotation_z(aim);
            }
            for &part in head_children {
                if let Ok(mut visibility) = lenses.get_mut(part) {
                    visibility.set_if_neq(if aim.is_some() { Visibility::Inherited } else { Visibility::Hidden });
                }
            }
        }
    }
}

/// Surface crystals as small diamonds that grow with the amount; whole units are brighter.
fn draw_crystals(
    mut gizmos: Gizmos,
    config: Res<CrystalConfig>,
    asteroids: Query<(&CrystalDeposit, &Transform)>,
) {
    for (deposit, transform) in &asteroids {
        for slot in &deposit.slots {
            if slot.amount < 0.05 {
                continue;
            }
            let fill = (slot.amount / config.slot_capacity).clamp(0.0, 1.0);
            let size = 0.2 + 0.5 * fill;
            let outward = slot.local_position.normalize_or(Vec2::Y);
            let side = outward.perp() * size * 0.5;
            let base = slot.local_position;
            let points = [
                base + side,
                base + outward * size,
                base - side,
                base - outward * size * 0.3,
                base + side,
            ]
            .map(|p| {
                transform
                    .transform_point(p.extend(0.0))
                    .truncate()
                    .extend(BEAM_Z)
            });
            let alpha = if slot.amount >= 1.0 { 1.0 } else { 0.35 };
            gizmos.linestrip(points, CRYSTAL_COLOR.with_alpha(alpha));
        }
    }
}

/// Fill bar along a canister's side.
fn draw_canister_fill(
    mut gizmos: Gizmos,
    config: Res<CanisterConfig>,
    canisters: Query<(&Canister, &Transform)>,
) {
    for (canister, transform) in &canisters {
        let fill = (canister.units / config.capacity).clamp(0.0, 1.0);
        let half = config.half_size;
        let bottom = Vec2::new(half.x + 0.15, -half.y);
        let to = |p: Vec2| {
            transform
                .transform_point(p.extend(0.0))
                .truncate()
                .extend(BEAM_Z)
        };
        let top = bottom + Vec2::Y * (half.y * 2.0);
        gizmos.line(to(bottom), to(top), Color::srgba(0.4, 0.4, 0.4, 0.5));
        gizmos.line(to(bottom), to(bottom.lerp(top, fill)), CRYSTAL_COLOR);
        if matches!(canister.state, CanisterState::Extracting { .. }) {
            gizmos.circle(
                Isometry3d::from_translation(to(Vec2::ZERO)),
                0.2,
                CRYSTAL_COLOR.with_alpha(0.6),
            );
        }
    }
}

fn add_transport_visuals(
    add: On<Add<Transport>>,
    config: Res<TransportConfig>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let size = config.half_size * 2.0;
    commands.entity(add.entity).insert((
        Mesh3d(meshes.add(Cuboid::new(size.x, size.y, 2.0))),
        MeshMaterial3d(materials.transport.clone()),
    ));
}

const EVAC_OWN: Color = Color::srgb(1.0, 0.55, 0.15);
const EVAC_ENEMY: Color = Color::srgb(1.0, 0.25, 0.25);

fn evac_color(transport: &Transport, local: Option<Entity>) -> Color {
    if Some(transport.caller) == local { EVAC_OWN } else { EVAC_ENEMY }
}

/// Beacon pulse at the landing zone while the transport is on its way, the docking ring
/// while it waits, and a hull bar.
fn draw_transports(
    mut gizmos: Gizmos,
    time: Res<Time>,
    config: Res<TransportConfig>,
    local: Option<Single<Entity, With<ViewedShip>>>,
    transports: Query<(&Transport, &Health, &Transform)>,
) {
    let local = local.map(|single| *single);
    for (transport, health, transform) in &transports {
        let color = evac_color(transport, local);
        let center = transform.translation.truncate();
        match transport.state {
            TransportState::Inbound => {
                let beacon = Isometry3d::from_translation(transport.beacon.extend(BEAM_Z));
                gizmos.circle(beacon, 0.6, color);
                for i in 0..3 {
                    let phase = (time.elapsed_secs() * 0.6 + i as f32 / 3.0).fract();
                    gizmos
                        .circle(beacon, 1.0 + phase * (config.half_size.y + config.docking_range), color.with_alpha(0.5 * (1.0 - phase)))
                        .resolution(64);
                }
            }
            TransportState::Waiting { .. } => {
                let pulse = 0.5 + 0.3 * (time.elapsed_secs() * 4.0).sin();
                let range = Vec2::splat(config.docking_range * 2.0);
                gizmos.rect(
                    Isometry3d::new(center.extend(BEAM_Z), transform.rotation),
                    config.half_size * 2.0 + range,
                    color.with_alpha(pulse),
                );
            }
            TransportState::Departing { .. } | TransportState::LeavingEmpty => {}
        }
        // Hull bar, beside the transport.
        let start = center + Vec2::new(-config.half_size.y, config.half_size.y + 1.5);
        let full = Vec2::X * config.half_size.y * 2.0;
        gizmos.line(start.extend(BEAM_Z), (start + full).extend(BEAM_Z), Color::srgba(0.4, 0.4, 0.4, 0.5));
        gizmos.line(start.extend(BEAM_Z), (start + full * health.fraction()).extend(BEAM_Z), color);
    }
}

/// Arrow next to the local ship towards the transport (ours or someone else's).
fn draw_evac_pointer(
    mut gizmos: Gizmos,
    config: Res<TransportConfig>,
    ship: Option<Single<(Entity, &Transform), (With<ViewedShip>, Without<ShipInactive>)>>,
    transports: Query<(&Transport, &Transform)>,
) {
    let Some(ship) = ship else { return };
    let (local, ship_transform) = *ship;
    let from = ship_transform.translation.truncate();
    for (transport, transform) in &transports {
        let target = match transport.state {
            TransportState::Inbound => transport.beacon,
            TransportState::Waiting { .. } | TransportState::Departing { .. } | TransportState::LeavingEmpty => {
                transform.translation.truncate()
            }
        };
        let offset = target - from;
        if offset.length() < config.half_size.y * 3.0 {
            continue; // close enough to see it
        }
        let direction = offset.normalize();
        let start = from + direction * 4.0;
        gizmos.arrow(
            start.extend(BEAM_Z),
            (start + direction * 2.0).extend(BEAM_Z),
            evac_color(transport, Some(local)),
        );
    }
}

/// Beam visuals use the interpolated `Transform`s so the line stays glued to the meshes.
fn draw_beams(
    mut gizmos: Gizmos,
    config: Res<BeamConfig>,
    ships: Query<(&TractorBeam, &Transform), With<Ship>>,
    targets: Query<&Transform>,
) {
    for (beam, ship_tf) in &ships {
        let from = ship_tf.translation.truncate();
        match *beam {
            TractorBeam::Searching { direction } => {
                let to = from + direction.normalize_or_zero() * config.range;
                gizmos.line(
                    from.extend(BEAM_Z),
                    to.extend(BEAM_Z),
                    Color::srgba(0.4, 0.9, 1.0, 0.12),
                );
            }
            TractorBeam::Attached {
                target,
                local_anchor,
                tension,
                ..
            } => {
                let Ok(target_tf) = targets.get(target) else {
                    continue;
                };
                let anchor = target_tf
                    .transform_point(local_anchor.extend(0.0))
                    .truncate();
                // Slack: dim cyan. Taut: bright, shifting to hot white-red near the limit.
                let slack = Color::srgba(0.3, 0.8, 1.0, 0.35);
                let taut = Color::srgb(1.0, 0.5, 0.4);
                let color = slack.mix(&taut, tension.clamp(0.0, 1.0));
                gizmos.line(from.extend(BEAM_Z), anchor.extend(BEAM_Z), color);
                gizmos.circle(
                    Isometry3d::from_translation(anchor.extend(BEAM_Z)),
                    0.25,
                    color,
                );
            }
            TractorBeam::Idle | TractorBeam::Broken => {}
        }
    }
}

/// The turret model; turned from the sim's [`Turret`] angle.
#[derive(Component)]
struct TurretModel;

/// A system rather than an `Add<Ship>` observer: the colour depends on `LocalShip`,
/// which is inserted after the ship is spawned.
fn add_ship_visuals(
    ships: Query<(Entity, Has<LocalShip>), (With<Ship>, Without<Mesh3d>)>,
    materials: Res<SolidMaterials>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    for (ship, is_local) in &ships {
        let materials = if is_local { &materials.local_ship } else { &materials.other_ship };
        let barrel_outline = [
            Vec2::new(-0.07, 0.0),
            Vec2::new(0.07, 0.0),
            Vec2::new(0.07, 0.95),
            Vec2::new(-0.07, 0.95),
        ];
        let turret_outline: Vec<Vec2> = (0..8)
            .map(|i| Vec2::from_angle(i as f32 * std::f32::consts::TAU / 8.0) * 0.3)
            .collect();
        let engine_outline = [
            Vec2::new(-0.4, -0.6),
            Vec2::new(0.0, -0.7),
            Vec2::new(0.4, -0.6),
            Vec2::new(0.0, -0.4),
        ];
        commands.entity(ship).insert((
            Mesh3d(meshes.add(extruded_polygon(&HULL_OUTLINE, HULL_HEIGHT))),
            MeshMaterial3d(materials.hull.clone()),
            children![
                (
                    Name::new("Engine glow"),
                    Mesh3d(meshes.add(extruded_polygon(&engine_outline, HULL_HEIGHT * 0.6))),
                    MeshMaterial3d(materials.engine.clone()),
                    Transform::default(),
                ),
                (
                    Name::new("Turret"),
                    TurretModel,
                    Mesh3d(meshes.add(extruded_polygon(&turret_outline, 0.2))),
                    MeshMaterial3d(materials.turret.clone()),
                    Transform::from_xyz(0.0, 0.0, TURRET_Z),
                    children![(
                        Name::new("Barrel"),
                        Mesh3d(meshes.add(extruded_polygon(&barrel_outline, 0.12))),
                        MeshMaterial3d(materials.turret.clone()),
                        Transform::default(),
                    )],
                ),
            ],
        ));
    }
}

/// Turn turret models to the sim's world-space turret angle, relative to the hull.
fn orient_turrets(
    ships: Query<(&Turret, &Transform), With<Ship>>,
    mut models: Query<(&ChildOf, &mut Transform), (With<TurretModel>, Without<Ship>)>,
) {
    for (child_of, mut transform) in &mut models {
        let Ok((turret, hull)) = ships.get(child_of.parent()) else {
            continue;
        };
        transform.rotation = hull.rotation.inverse() * Quat::from_rotation_z(turret.angle);
    }
}

fn add_asteroid_visuals(
    add: On<Add<Asteroid>>,
    shapes: Query<&AsteroidShape>,
    materials: Res<SolidMaterials>,
    models: Res<AsteroidModels>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
) {
    let Ok(shape) = shapes.get(add.entity) else {
        return;
    };
    let mesh = fragment_mesh(shape, &models).unwrap_or_else(|| {
        warn!("could not build asteroid mesh from {:?}, using a prism", shape.source);
        extruded_polygon(&shape.vertices, shape.height)
    });
    commands
        .entity(add.entity)
        .insert((Mesh3d(meshes.add(mesh)), MeshMaterial3d(materials.asteroid.clone())));
}

fn draw_reference(mut gizmos: Gizmos, arena: Res<ArenaConfig>) {
    gizmos
        .circle(
            Isometry3d::IDENTITY,
            arena.radius,
            Color::srgba(1.0, 0.3, 0.2, 0.6),
        )
        .resolution(256);
}

/// Prism from a convex counter-clockwise polygon, centred on z = 0. Top and sides only
/// (the bottom is never visible from the top-down camera).
pub(crate) fn extruded_polygon(outline: &[Vec2], height: f32) -> Mesh {
    let (top, bottom) = (height * 0.5, -height * 0.5);
    let mut positions: Vec<[f32; 3]> = Vec::new();
    let mut normals: Vec<[f32; 3]> = Vec::new();
    let mut indices: Vec<u32> = Vec::new();

    // Top face: triangle fan.
    for v in outline {
        positions.push([v.x, v.y, top]);
        normals.push([0.0, 0.0, 1.0]);
    }
    for i in 1..outline.len().saturating_sub(1) as u32 {
        indices.extend([0, i, i + 1]);
    }

    // Side walls with flat outward normals.
    for i in 0..outline.len() {
        let a = outline[i];
        let b = outline[(i + 1) % outline.len()];
        let edge = b - a;
        let normal = Vec2::new(edge.y, -edge.x).normalize_or_zero();
        let base = positions.len() as u32;
        for p in [
            [a.x, a.y, bottom],
            [b.x, b.y, bottom],
            [b.x, b.y, top],
            [a.x, a.y, top],
        ] {
            positions.push(p);
            normals.push([normal.x, normal.y, 0.0]);
        }
        indices.extend([base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    Mesh::new(
        PrimitiveTopology::TriangleList,
        RenderAssetUsages::default(),
    )
    .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, positions)
    .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, normals)
    .with_inserted_indices(Indices::U32(indices))
}
