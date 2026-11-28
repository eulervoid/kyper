//! Minimal visuals: extruded polygons for ships and asteroids, a ground plane that shows
//! the star's shadows, ship lights, and a reference grid so motion is readable.
//!
//! Lighting mirrors the simulation (`kyper_sim::light`): the star uses the sim's
//! direction and elevation, and asteroid heights match, so the shadows drawn are the
//! shadows that hide ships. Ships and canisters the local ship can't see aren't drawn.

use bevy::{
    asset::RenderAssetUsages,
    mesh::{Indices, PrimitiveTopology},
    prelude::*,
};
use kyper_sim::{arena::ArenaConfig, prelude::*, ship::SHIP_HULL};

const CRYSTAL_COLOR: Color = Color::srgb(0.4, 1.0, 0.8);

const BEAM_Z: f32 = 0.4;
/// Below the ships (which extend 0.25 m below the plane), so it receives their shadows too.
const GROUND_Z: f32 = -0.3;
/// Height of ship lights above the plane.
const SHIP_LIGHT_Z: f32 = 0.6;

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
                spawn_ground,
                create_projectile_assets,
                create_crystal_assets,
            ),
        )
        .add_systems(
            Update,
            (
                draw_reference,
                add_ship_visuals,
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

fn spawn_ground(
    mut commands: Commands,
    arena: Res<ArenaConfig>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut materials: ResMut<Assets<StandardMaterial>>,
) {
    commands.spawn((
        Name::new("Ground"),
        Mesh3d(meshes.add(Circle::new(arena.radius + 30.0).mesh().resolution(128))),
        MeshMaterial3d(materials.add(StandardMaterial {
            base_color: Color::srgb(0.11, 0.115, 0.13),
            perceptual_roughness: 1.0,
            reflectance: 0.0,
            ..default()
        })),
        Transform::from_xyz(0.0, 0.0, GROUND_Z),
    ));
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
    ships: Query<(&ShipInput, &Children), With<Ship>>,
    mut lamps: Query<&mut Visibility, With<ShipLamp>>,
) {
    for (input, children) in &ships {
        for child in children.iter() {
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
        commands.entity(ship).insert((
            Mesh3d(meshes.add(extruded_polygon(&SHIP_HULL, 0.5))),
            MeshMaterial3d(materials.add(StandardMaterial {
                base_color: color,
                emissive: color.to_linear() * 0.3,
                ..default()
            })),
            children![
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
                    Transform::from_xyz(0.0, 0.8, SHIP_LIGHT_Z)
                        .looking_to(Vec3::new(0.0, 1.0, -0.06), Vec3::Z),
                ),
            ],
        ));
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

fn draw_reference(
    mut gizmos: Gizmos,
    arena: Res<ArenaConfig>,
    local: Option<Single<&Transform, With<LocalShip>>>,
) {
    // Faint grid around the player (snapped so it doesn't swim with the ship).
    let spacing = 10.0;
    let center = local
        .map(|tf| (tf.translation.truncate() / spacing).round() * spacing)
        .unwrap_or(Vec2::ZERO);
    gizmos.grid(
        Isometry3d::from_translation(center.extend(GROUND_Z + 0.01)),
        UVec2::splat(16),
        Vec2::splat(spacing),
        Color::srgba(0.3, 0.4, 0.6, 0.06),
    );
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
