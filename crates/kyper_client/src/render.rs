//! Minimal visuals: extruded polygons for ships and asteroids, a starfield far below,
//! a few faint dust sheets that show the star's light and the asteroids' shadows, ship
//! lights, and a faint grid so motion is readable.
//!
//! Lighting mirrors the simulation (`kyper_sim::light`): the star uses the sim's
//! direction and elevation, and asteroid heights match, so the shadows drawn are the
//! shadows that hide ships. Ships and canisters the local ship can't see aren't drawn.

use bevy::{
    asset::RenderAssetUsages,
    light::NotShadowCaster,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::{arena::ArenaConfig, prelude::*};

const CRYSTAL_COLOR: Color = Color::srgb(0.4, 1.0, 0.8);

const BEAM_Z: f32 = 0.4;
/// Height of the reference grid, just below the ships.
const GRID_Z: f32 = -0.3;
/// Heights of the dust sheets below the plane. Lower sheets catch longer shadows, which
/// blurs shadow edges into a soft, volume-like gradient.
const DUST_LAYERS: [f32; 4] = [-0.35, -1.0, -1.8, -2.8];
/// Height of ship lights above the plane.
const SHIP_LIGHT_Z: f32 = 0.6;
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

use crate::LocalShip;

pub fn plugin(app: &mut App) {
    app.insert_resource(ClearColor(Color::srgb(0.0, 0.0, 0.0)))
        // Low ambient: shadows must read as dark, that's where ships hide.
        .insert_resource(GlobalAmbientLight {
            brightness: 15.0,
            ..default()
        })
        .init_resource::<RevealAll>()
        .add_observer(add_asteroid_visuals)
        .add_observer(add_projectile_visuals)
        .add_observer(add_pickup_visuals)
        .add_observer(add_canister_visuals)
        .add_observer(add_black_hole_visuals)
        .add_systems(
            Startup,
            (
                spawn_star,
                spawn_dust,
                spawn_starfield,
                spawn_nebula,
                spawn_grid,
                create_projectile_assets,
                create_crystal_assets,
            ),
        )
        .add_systems(
            Update,
            (
                draw_reference,
                follow_grid,
                add_ship_visuals,
                orient_turrets,
                orient_star,
                switch_ship_lights,
                toggle_reveal_all,
                apply_sight,
                draw_beams,
                draw_crystals,
                draw_canister_fill,
                draw_black_holes,
                draw_evac_pointer,
            ),
        );
}

#[derive(Component)]
struct Star;

fn spawn_star(mut commands: Commands) {
    commands.spawn((
        Name::new("Star"),
        Star,
        DirectionalLight {
            illuminance: 12_000.0,
            shadow_maps_enabled: true,
            ..default()
        },
        Transform::default(),
    ));
}

/// Point the 3D light along the sim's star direction (which may move).
fn orient_star(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    mut star: Single<&mut Transform, With<Star>>,
) {
    let planar = config.star_direction(*tick);
    let towards_star = (planar * config.star_elevation.cos()).extend(config.star_elevation.sin());
    **star = Transform::from_translation(towards_star).looking_at(Vec3::ZERO, Vec3::Z);
}

/// Faint, additive dust sheets just below the plane. Lit space glows softly, the
/// asteroids' shadows (and the darkness outside ship lights) stay black, and the stars
/// shine through.
fn spawn_dust(
    mut commands: Commands,
    arena: Res<ArenaConfig>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let mesh = meshes.add(Circle::new(arena.radius + 60.0).mesh().resolution(128));
    let material = materials.add(StandardMaterial {
        base_color: Color::srgb(0.016, 0.018, 0.025),
        alpha_mode: AlphaMode::Add,
        perceptual_roughness: 1.0,
        reflectance: 0.0,
        ..default()
    });
    for z in DUST_LAYERS {
        commands.spawn((
            Name::new("Dust"),
            Mesh3d(mesh.clone()),
            MeshMaterial3d(material.clone()),
            Transform::from_xyz(0.0, 0.0, z),
            NotShadowCaster,
        ));
    }
}

const GRID_SPACING: f32 = 10.0;
const GRID_CELLS: i32 = 18;

#[derive(Component)]
struct ReferenceGrid;

/// Very faint grid around the player so motion is readable. An unlit, additive mesh:
/// it ignores lighting and never occludes the dust or stars.
fn spawn_grid(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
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
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.02, 0.026, 0.04),
            unlit: true,
            alpha_mode: AlphaMode::Add,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.0, GRID_Z),
        NotShadowCaster,
    ));
}

/// Keep the grid around the player, snapped to whole cells so the lines don't swim.
fn follow_grid(
    local: Option<Single<&Transform, (With<LocalShip>, Without<ReferenceGrid>)>>,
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
        NotShadowCaster,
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
            NotShadowCaster,
        ));
    }
}

/// Debug: draw everything regardless of what the local ship can see (F4).
#[derive(Resource, Default)]
struct RevealAll(bool);

fn toggle_reveal_all(keys: Res<ButtonInput<KeyCode>>, mut reveal: ResMut<RevealAll>) {
    if keys.just_pressed(KeyCode::F4) {
        reveal.0 = !reveal.0;
        info!("reveal all: {}", reveal.0);
    }
}

/// Hide inactive ships, and ships/canisters the local ship can't see.
fn apply_sight(
    reveal: Res<RevealAll>,
    local: Option<Single<(Entity, &Sight), With<LocalShip>>>,
    mut observables: Query<(Entity, &mut Visibility, Has<ShipInactive>), With<Observable>>,
) {
    let local = local.map(|single| single.into_inner());
    for (entity, mut visibility, inactive) in &mut observables {
        let seen = match local {
            _ if reveal.0 => true,
            Some((local_ship, _)) if local_ship == entity => true,
            Some((_, sight)) => sight.visible.contains(&entity),
            None => true,
        };
        let shown = seen && !inactive;
        visibility.set_if_neq(if shown {
            Visibility::Inherited
        } else {
            Visibility::Hidden
        });
    }
}

/// Ship lights, mirroring the sim's light pool and headlight cone.
#[derive(Component)]
struct ShipLamp;

fn switch_ship_lights(
    ships: Query<(Entity, &ShipInput), With<Ship>>,
    children: Query<&Children>,
    mut lamps: Query<&mut Visibility, With<ShipLamp>>,
) {
    for (ship, input) in &ships {
        // The headlight sits on the turret, a grandchild of the ship.
        for child in children.iter_descendants(ship) {
            if let Ok(mut visibility) = lamps.get_mut(child) {
                visibility.set_if_neq(if input.lights {
                    Visibility::Inherited
                } else {
                    Visibility::Hidden
                });
            }
        }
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
        NotShadowCaster,
    ));
}

#[derive(Resource)]
struct CrystalAssets {
    mesh: Handle<Mesh>,
    material: Handle<StandardMaterial>,
}

fn create_crystal_assets(
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
    config: Res<CrystalConfig>,
) {
    commands.insert_resource(CrystalAssets {
        mesh: meshes.add(Sphere::new(config.pickup_radius).mesh().ico(1).unwrap()),
        material: materials.add(StandardMaterial {
            base_color: CRYSTAL_COLOR,
            emissive: LinearRgba::rgb(1.5, 5.0, 3.5),
            ..default()
        }),
    });
}

fn add_pickup_visuals(
    add: On<Add<CrystalPickup>>,
    assets: Option<Res<CrystalAssets>>,
    mut commands: Commands,
) {
    let Some(assets) = assets else { return };
    commands.entity(add.entity).insert((
        Mesh3d(assets.mesh.clone()),
        MeshMaterial3d(assets.material.clone()),
        NotShadowCaster,
    ));
}

fn add_canister_visuals(
    add: On<Add<Canister>>,
    config: Res<CanisterConfig>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let size = config.half_size * 2.0;
    commands.entity(add.entity).insert((
        Mesh3d(meshes.add(Cuboid::new(size.x, size.y, 0.8))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.75, 0.7, 0.3),
            perceptual_roughness: 0.6,
            ..default()
        })),
    ));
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

fn add_black_hole_visuals(
    add: On<Add<BlackHole>>,
    config: Res<BlackHoleConfig>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.entity(add.entity).insert((
        Mesh3d(meshes.add(Sphere::new(config.horizon_radius))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::BLACK,
            unlit: true,
            ..default()
        })),
    ));
}

const EVAC_OPEN: Color = Color::srgb(1.0, 0.55, 0.15);

/// Open: bright horizon and rings drifting inwards through the gravity well.
/// Closed: a dim outline.
fn draw_black_holes(
    mut gizmos: Gizmos,
    time: Res<Time>,
    config: Res<BlackHoleConfig>,
    holes: Query<&BlackHole>,
) {
    for hole in &holes {
        let center = Isometry3d::from_translation(hole.center.extend(BEAM_Z));
        match hole.state {
            BlackHoleState::Open { .. } => {
                gizmos
                    .circle(center, config.horizon_radius + 0.2, EVAC_OPEN)
                    .resolution(64);
                for i in 0..4 {
                    let phase = (time.elapsed_secs() * 0.25 + i as f32 / 4.0).fract();
                    let radius = config.gravity_radius
                        - phase * (config.gravity_radius - config.horizon_radius);
                    gizmos
                        .circle(center, radius, EVAC_OPEN.with_alpha(0.25 * phase))
                        .resolution(96);
                }
            }
            BlackHoleState::Closed { .. } => {
                gizmos.circle(
                    center,
                    config.horizon_radius + 0.2,
                    Color::srgba(0.5, 0.5, 0.6, 0.4),
                );
            }
        }
    }
}

/// Arrow next to the local ship towards the nearest open black hole.
fn draw_evac_pointer(
    mut gizmos: Gizmos,
    config: Res<BlackHoleConfig>,
    ship: Option<Single<&Transform, (With<LocalShip>, Without<ShipInactive>)>>,
    holes: Query<&BlackHole>,
) {
    let Some(ship) = ship else { return };
    let from = ship.translation.truncate();
    let nearest = holes
        .iter()
        .filter(|hole| matches!(hole.state, BlackHoleState::Open { .. }))
        .map(|hole| hole.center - from)
        .min_by(|a, b| a.length().total_cmp(&b.length()));
    let Some(offset) = nearest else { return };
    if offset.length() < config.gravity_radius {
        return; // the well itself is visible
    }
    let direction = offset.normalize();
    let start = from + direction * 4.0;
    gizmos.arrow(
        start.extend(BEAM_Z),
        (start + direction * 2.0).extend(BEAM_Z),
        EVAC_OPEN,
    );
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
    light_config: Res<LightConfig>,
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    for (ship, is_local) in &ships {
        let color = if is_local {
            Color::srgb(0.3, 0.8, 1.0)
        } else {
            Color::srgb(1.0, 0.4, 0.3)
        };
        let turret_color = color.mix(&Color::WHITE, 0.45);
        let turret_material = materials.add(StandardMaterial {
            base_color: turret_color,
            emissive: turret_color.to_linear() * 0.3,
            ..default()
        });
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
        // Ships don't block light in the sim, so no part of them casts a shadow here either.
        commands.entity(ship).insert((
            NotShadowCaster,
            Mesh3d(meshes.add(extruded_polygon(&HULL_OUTLINE, HULL_HEIGHT))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: color,
                emissive: color.to_linear() * 0.3,
                ..default()
            })),
            children![
                (
                    Name::new("Engine glow"),
                    NotShadowCaster,
                    Mesh3d(meshes.add(extruded_polygon(&engine_outline, HULL_HEIGHT * 0.6))),
                    MeshMaterial3d(materials.add(StandardMaterial {
                        base_color: Color::WHITE,
                        emissive: color.mix(&Color::WHITE, 0.3).to_linear() * 12.0,
                        ..default()
                    })),
                    Transform::default(),
                ),
                (
                    Name::new("Light pool"),
                    ShipLamp,
                    PointLight {
                        intensity: 400_000.0,
                        range: light_config.ship_light_radius * 1.5,
                        radius: 0.2,
                        shadow_maps_enabled: true,
                        ..default()
                    },
                    Transform::from_xyz(0.0, 0.0, SHIP_LIGHT_Z),
                ),
                (
                    Name::new("Turret"),
                    TurretModel,
                    NotShadowCaster,
                    Mesh3d(meshes.add(extruded_polygon(&turret_outline, 0.2))),
                    MeshMaterial3d(turret_material.clone()),
                    Transform::from_xyz(0.0, 0.0, TURRET_Z),
                    children![
                        (
                            Name::new("Barrel"),
                            NotShadowCaster,
                            Mesh3d(meshes.add(extruded_polygon(&barrel_outline, 0.12))),
                            MeshMaterial3d(turret_material),
                            Transform::default(),
                        ),
                        (
                            Name::new("Headlight"),
                            ShipLamp,
                            SpotLight {
                                intensity: 8_000_000.0,
                                range: light_config.headlight_range * 1.2,
                                outer_angle: light_config.headlight_half_angle,
                                inner_angle: light_config.headlight_half_angle * 0.7,
                                shadow_maps_enabled: true,
                                ..default()
                            },
                            // Forward (+Y), tilted slightly down so it lights the ground.
                            Transform::from_xyz(0.0, 0.8, SHIP_LIGHT_Z - TURRET_Z)
                                .looking_to(Vec3::new(0.0, 1.0, -0.06), Vec3::Z),
                        ),
                    ],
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
    mut commands: Commands,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    let Ok(shape) = shapes.get(add.entity) else {
        return;
    };
    let height = shape.height();
    commands.entity(add.entity).insert((
        Mesh3d(meshes.add(extruded_polygon(&shape.vertices, height))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.45, 0.42, 0.4),
            perceptual_roughness: 0.95,
            ..default()
        })),
    ));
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
fn extruded_polygon(outline: &[Vec2], height: f32) -> Mesh {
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
