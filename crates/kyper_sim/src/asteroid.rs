use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;

use crate::arena::ArenaConfig;
use crate::geometry::{convex_hull, polygon_centroid};
use crate::rng::SimRng;

#[derive(Component, Reflect, Debug, Default)]
#[reflect(Component)]
#[require(AsteroidShape)]
pub struct Asteroid;

/// Convex outline in local space, counter-clockwise, centred on the centroid.
/// The collider and the render mesh are both built from this.
#[derive(Component, Reflect, Debug, Default, Clone)]
#[reflect(Component)]
pub struct AsteroidShape {
    pub vertices: Vec<Vec2>,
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
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Asteroid>()
        .register_type::<AsteroidShape>()
        .register_type::<AsteroidFieldConfig>()
        .init_resource::<AsteroidFieldConfig>()
        .add_systems(Startup, spawn_asteroid_field);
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

/// Physics + shape for an asteroid with the given local outline.
pub fn asteroid_bundle(outline: Vec<Vec2>, density: f32, position: Vec2) -> impl Bundle {
    let collider = Collider::convex_hull(&outline)
        .unwrap_or_else(|| Collider::circle(0.5));
    (
        Name::new("Asteroid"),
        Asteroid,
        AsteroidShape { vertices: outline },
        RigidBody::Dynamic,
        collider,
        ColliderDensity(density),
        Transform::from_translation(position.extend(0.0)),
    )
}

fn spawn_asteroid_field(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    field: Res<AsteroidFieldConfig>,
    arena: Res<ArenaConfig>,
) {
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
        let velocity = Vec2::from_angle(rng.random_range(0.0..TAU))
            * rng.random_range(0.0..field.max_initial_speed);
        let spin = rng.random_range(-field.max_initial_spin..field.max_initial_spin);

        commands.spawn((
            asteroid_bundle(outline, field.density, pos),
            LinearVelocity(velocity),
            AngularVelocity(spin),
        ));
    }
}
