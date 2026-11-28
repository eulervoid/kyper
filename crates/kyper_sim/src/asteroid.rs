use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use rand::RngExt;

use crate::SimSet;
use crate::arena::ArenaConfig;
use crate::geometry::{clip_half_plane, convex_hull, polygon_area, polygon_centroid};
use crate::crystal::{CrystalConfig, CrystalDeposit, initial_reserve};
use crate::health::{Destroyed, Health};
use crate::rng::SimRng;

#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(AsteroidShape, CrystalDeposit)]
pub struct Asteroid;

/// Convex outline in local space, counter-clockwise, centred on the centroid.
/// The collider and the render mesh are both built from this.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct AsteroidShape {
    pub vertices: Vec<Vec2>,
}

impl AsteroidShape {
    pub const MAX_HEIGHT: f32 = 6.0;

    /// Vertical extent (m), centred on the plane. Not simulated physically (everything is
    /// 2D), but it sets how long the asteroid's shadow is and how tall it's drawn.
    /// Bigger rocks are taller, so they read as more massive.
    pub fn height(&self) -> f32 {
        let radius = self.vertices.iter().map(|v| v.length()).fold(0.0, f32::max);
        (radius * 0.8).clamp(0.4, Self::MAX_HEIGHT)
    }
}

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct AsteroidFieldConfig {
    pub count: usize,
    pub min_radius: f32,
    pub max_radius: f32,
    /// Density (kg/m²). Ships use ~2, so even small rocks are heavier than a ship.
    pub density: f32,
    pub max_initial_speed: f32,
    pub max_initial_spin: f32,
    /// Keep this area around the origin free for spawning.
    pub spawn_clearance: f32,
    /// Asteroid health per m² of area.
    pub health_per_area: f32,
    /// Fragments smaller than this (m²) turn to dust.
    pub min_fragment_area: f32,
    /// Speed at which the two halves of a split push apart (m/s).
    pub split_separation_speed: f32,
}

impl Default for AsteroidFieldConfig {
    fn default() -> Self {
        Self {
            count: 60,
            min_radius: 0.6,
            max_radius: 12.0,
            density: 3.0,
            max_initial_speed: 1.5,
            max_initial_spin: 0.3,
            spawn_clearance: 15.0,
            health_per_area: 1.5,
            min_fragment_area: 0.5,
            split_separation_speed: 1.5,
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Asteroid>()
        .register_type::<AsteroidShape>()
        .register_type::<AsteroidFieldConfig>()
        .init_resource::<AsteroidFieldConfig>()
        .add_systems(Startup, spawn_asteroid_field)
        .add_systems(FixedUpdate, split_asteroids.in_set(SimSet::Destruction));
}

/// Random convex outline: points around a circle with jittered radius, then hulled.
pub fn random_convex_outline(rng: &mut SimRng, radius: f32) -> Vec<Vec2> {
    let n = rng.random_range(7..14);
    let points: Vec<Vec2> = (0..n)
        .map(|i| {
            let angle = (i as f32 + rng.random_range(-0.35..0.35)) / n as f32 * TAU;
            let r = radius * rng.random_range(0.65..1.0);
            Vec2::from_angle(angle) * r
        })
        .collect();
    let hull = convex_hull(&points);
    let centroid = polygon_centroid(&hull);
    hull.into_iter().map(|p| p - centroid).collect()
}

/// Physics + shape for an asteroid with the given local outline (centred on its centroid).
pub fn asteroid_bundle(
    outline: Vec<Vec2>,
    config: &AsteroidFieldConfig,
    position: Vec2,
    rotation: f32,
) -> impl Bundle {
    let health = Health::new((polygon_area(&outline) * config.health_per_area).max(1.0));
    (
        Name::new("Asteroid"),
        Asteroid,
        asteroid_physics(&outline, config),
        AsteroidShape { vertices: outline },
        health,
        Position(position),
        Rotation::radians(rotation),
        Transform::from_translation(position.extend(0.0)).with_rotation(Quat::from_rotation_z(rotation)),
    )
}

/// Constant physics components of an asteroid, derived from its outline. Network clients
/// add these to replicated asteroids ("blueprint" pattern).
pub fn asteroid_physics(outline: &[Vec2], config: &AsteroidFieldConfig) -> impl Bundle + use<> {
    let collider = Collider::convex_hull(outline).unwrap_or_else(|| Collider::circle(0.5));
    (RigidBody::Dynamic, collider, ColliderDensity(config.density))
}

fn spawn_asteroid_field(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    field: Res<AsteroidFieldConfig>,
    arena: Res<ArenaConfig>,
    crystal_config: Res<CrystalConfig>,
    role: Res<crate::SimRole>,
) {
    if !role.is_authoritative() {
        return;
    }
    let mut placed: Vec<(Vec2, f32)> = Vec::new();
    let mut attempts = 0;

    while placed.len() < field.count && attempts < field.count * 50 {
        attempts += 1;
        // Bias towards smaller asteroids: lots of small, few big.
        let t: f32 = rng.random_range(0.0..1.0);
        let radius = field.min_radius + (field.max_radius - field.min_radius) * t * t;
        let pos = Vec2::from_angle(rng.random_range(0.0..TAU))
            * rng.random_range(0.0..1.0f32).sqrt()
            * (arena.radius - radius - 5.0);

        if pos.length() < field.spawn_clearance + radius {
            continue;
        }
        if placed.iter().any(|&(p, r)| p.distance(pos) < r + radius + 1.0) {
            continue;
        }
        placed.push((pos, radius));

        let outline = random_convex_outline(&mut rng, radius);
        let reserve = initial_reserve(&outline, &crystal_config);
        let deposit = CrystalDeposit::generate(&mut rng, &outline, reserve, &crystal_config, true);
        let velocity = Vec2::from_angle(rng.random_range(0.0..TAU))
            * rng.random_range(0.0..field.max_initial_speed);
        let spin = rng.random_range(-field.max_initial_spin..field.max_initial_spin);

        commands.spawn((
            asteroid_bundle(outline, &field, pos, 0.0),
            deposit,
            LinearVelocity(velocity),
            AngularVelocity(spin),
        ));
    }
}

/// Split destroyed asteroids along the line of the killing shot. Both halves keep the
/// parent's motion (including the velocity from its spin) and get pushed apart a little.
/// The crystal reserve that didn't spill out is shared between the fragments by area.
pub(crate) fn split_asteroids(
    mut commands: Commands,
    mut destroyed: MessageReader<Destroyed>,
    mut rng: ResMut<SimRng>,
    config: Res<AsteroidFieldConfig>,
    crystal_config: Res<CrystalConfig>,
    asteroids: Query<
        (&AsteroidShape, &CrystalDeposit, &Position, &Rotation, &LinearVelocity, &AngularVelocity),
        With<Asteroid>,
    >,
) {
    for event in destroyed.read() {
        let Ok((shape, deposit, position, rotation, lin_vel, ang_vel)) = asteroids.get(event.entity)
        else {
            continue;
        };
        let parent_area = polygon_area(&shape.vertices).max(1e-6);
        let kept_reserve = deposit.reserve * (1.0 - crystal_config.break_release);
        commands.entity(event.entity).despawn();

        // Cut line through the hit point along the shot direction, in local space.
        let inverse = rotation.inverse();
        let local_point = inverse * (event.point - position.0);
        let local_dir = (inverse * event.direction).normalize_or(Vec2::X);
        let local_normal = local_dir.perp();

        for side in [1.0, -1.0] {
            let piece = clip_half_plane(&shape.vertices, local_point, local_normal * side);
            if piece.len() < 3 || polygon_area(&piece) < config.min_fragment_area {
                continue; // dust
            }
            let centroid = polygon_centroid(&piece);
            let outline: Vec<Vec2> = piece.iter().map(|&v| v - centroid).collect();
            let reserve = kept_reserve * polygon_area(&outline) / parent_area;
            let fragment_deposit =
                CrystalDeposit::generate(&mut rng, &outline, reserve, &crystal_config, false);

            let offset = *rotation * centroid;
            let spin_velocity = ang_vel.0 * offset.perp();
            let separation = *rotation * local_normal * side * config.split_separation_speed;

            commands.spawn((
                asteroid_bundle(outline, &config, position.0 + offset, rotation.as_radians()),
                fragment_deposit,
                LinearVelocity(lin_vel.0 + spin_velocity + separation),
                AngularVelocity(ang_vel.0),
            ));
        }
    }
}
