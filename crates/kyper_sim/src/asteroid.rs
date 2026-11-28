use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};
use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha8Rng;

use crate::match_loop::MatchState;
use crate::SimSet;
use crate::arena::ArenaConfig;
use crate::asteroid_model::{AsteroidModel, AsteroidModelId, AsteroidModels};
use crate::geometry::{clip_half_plane, convex_hull, polygon_area, polygon_centroid, polygon_width};
use crate::crystal::{CrystalConfig, CrystalDeposit, initial_reserve};
use crate::health::{Destroyed, Health};
use crate::light::Occluder;
use crate::rng::SimRng;

#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(CrystalDeposit, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Asteroid;

/// What an asteroid is made of. Fragments keep the source of the asteroid they were cut
/// from, so the 3D mesh of any fragment can be rebuilt from its source and its cuts.
///
/// "Source space" is the local frame of the uncut asteroid (centred on its centroid).
#[derive(Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum AsteroidSource {
    /// Outline from [`procedural_outline`]; the client generates a 3D surface over it.
    Procedural { seed: u64, radius: f32 },
    /// A custom mesh from [`AsteroidModels`], uniformly scaled.
    Model { model: AsteroidModelId, scale: f32 },
}

impl AsteroidSource {
    /// Height of the uncut asteroid (m), or `None` if the model is unknown.
    pub fn height(&self, models: &AsteroidModels) -> Option<f32> {
        match *self {
            AsteroidSource::Procedural { radius, .. } => Some(AsteroidShape::procedural_height(radius)),
            AsteroidSource::Model { model, scale } => Some(AsteroidShape::model_height(models.get(model)?, scale)),
        }
    }
}

/// A half-plane in source space. The fragment is on the side where
/// `(p - point) · normal >= 0`. In 3D this is a vertical plane through the rock.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Cut {
    pub point: Vec2,
    /// Unit length.
    pub normal: Vec2,
}

/// Gameplay shape of an asteroid plus how it was made.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct AsteroidShape {
    pub source: AsteroidSource,
    /// Cuts that carved this fragment out of its source, oldest first.
    pub cuts: Vec<Cut>,
    /// Where this fragment's local origin lies in source space. Fragments keep the
    /// orientation of their source, so this offset is the only difference between frames.
    pub source_offset: Vec2,
    /// Convex outline in local space, counter-clockwise, centred on the centroid: the
    /// source outline clipped by `cuts`. The collider and mass are built from it.
    pub vertices: Vec<Vec2>,
    /// Vertical extent (m), centred on the plane. Not simulated physically (everything is
    /// 2D), but it sets how long the asteroid's shadow is. Uncut asteroids have the height
    /// of their source; fragments the height a rock of their thickness would have (see
    /// [`AsteroidShape::cut`]), so thin pieces come out low. The client squashes the carved
    /// source mesh to it.
    pub height: f32,
}

impl AsteroidShape {
    /// Minimum width of a procedural outline per unit of radius, rounded down: outlines
    /// are about 1.3 to 1.7 radii across at their narrowest. Turns a fragment's thickness
    /// into the radius of a procedural rock that thick, so an uncut rock maps to at least
    /// its own height and chipping a corner off does not lower the rest.
    const WIDTH_PER_RADIUS: f32 = 1.3;

    /// Height of a procedural rock of the given radius. Bigger rocks are taller, so they
    /// read as more massive.
    pub fn procedural_height(radius: f32) -> f32 {
        (radius * 0.8).clamp(0.4, Occluder::MAX_HEIGHT)
    }

    pub fn procedural(seed: u64, radius: f32) -> Self {
        let height = Self::procedural_height(radius);
        Self::uncut(AsteroidSource::Procedural { seed, radius }, procedural_outline(seed, radius), height)
    }

    pub fn model(id: AsteroidModelId, model: &AsteroidModel, scale: f32) -> Self {
        let outline = model.outline.iter().map(|&v| v * scale).collect();
        Self::uncut(AsteroidSource::Model { model: id, scale }, outline, Self::model_height(model, scale))
    }

    /// Capped like the occluder, so the mesh matches its shadow; very tall models cast
    /// slightly short shadows.
    fn model_height(model: &AsteroidModel, scale: f32) -> f32 {
        (model.height * scale).min(Occluder::MAX_HEIGHT)
    }

    fn uncut(source: AsteroidSource, outline: Vec<Vec2>, height: f32) -> Self {
        Self { source, cuts: Vec::new(), source_offset: Vec2::ZERO, vertices: outline, height }
    }

    /// The piece on the `normal` side of the line through `point` (both in local space),
    /// re-centred on its own centroid. Returns the piece and its centroid in the old local
    /// frame, or `None` if nothing (or only a sliver) is left on that side.
    ///
    /// The piece is as tall as a procedural rock of its thickness, but never taller than
    /// this one: cuts are vertical, so a thin slice would otherwise stand as a tall wall.
    pub fn cut(&self, point: Vec2, normal: Vec2) -> Option<(Self, Vec2)> {
        let piece = clip_half_plane(&self.vertices, point, normal);
        if piece.len() < 3 {
            return None;
        }
        let centroid = polygon_centroid(&piece);
        let mut cuts = self.cuts.clone();
        cuts.push(Cut { point: point + self.source_offset, normal });
        let fragment = Self {
            source: self.source.clone(),
            cuts,
            source_offset: self.source_offset + centroid,
            height: Self::procedural_height(polygon_width(&piece) / Self::WIDTH_PER_RADIUS).min(self.height),
            vertices: piece.iter().map(|&v| v - centroid).collect(),
        };
        Some((fragment, centroid))
    }

    pub fn area(&self) -> f32 {
        polygon_area(&self.vertices)
    }

    /// Narrowest width of the outline (m).
    pub fn thickness(&self) -> f32 {
        polygon_width(&self.vertices)
    }

    pub fn occluder(&self) -> Occluder {
        Occluder::new(self.vertices.clone(), self.height)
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
    /// Fragments thinner than this (m) turn to dust too, however long they are.
    pub min_fragment_thickness: f32,
    /// How far the split line moves from the hit point towards the centroid, 0..=1. It
    /// keeps the shot's direction; without the pull a glancing hit shaves off a sliver.
    pub split_centroid_pull: f32,
    /// Speed at which the two halves of a split push apart (m/s).
    pub split_separation_speed: f32,
    /// Share of the field built from custom models (when any are loaded), 0..=1.
    pub custom_model_share: f32,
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
            min_fragment_thickness: 0.5,
            split_centroid_pull: 0.5,
            split_separation_speed: 1.5,
            custom_model_share: 0.5,
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Asteroid>()
        .register_type::<AsteroidShape>()
        .register_type::<AsteroidFieldConfig>()
        .init_resource::<AsteroidFieldConfig>()
        .init_resource::<AsteroidModels>()
        .add_observer(occlude_with_shape)
        .add_systems(FixedUpdate, split_asteroids.in_set(SimSet::Destruction));
}

/// Asteroids block light and sight with their shape. An observer rather than part of
/// [`asteroid_bundle`], so replicated asteroids on network clients get it too.
fn occlude_with_shape(trigger: On<Insert<AsteroidShape>>, shapes: Query<&AsteroidShape>, mut commands: Commands) {
    if let Ok(shape) = shapes.get(trigger.entity) {
        commands.entity(trigger.entity).insert(shape.occluder());
    }
}

/// Convex outline of a procedural asteroid: points around a circle with jittered radius,
/// then hulled, centred on the centroid. Depends only on `seed` and `radius`, so clients
/// can rebuild it from a replicated [`AsteroidSource::Procedural`].
pub fn procedural_outline(seed: u64, radius: f32) -> Vec<Vec2> {
    let mut rng = ChaCha8Rng::seed_from_u64(seed);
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

/// Physics, shape and health for an asteroid.
pub fn asteroid_bundle(
    shape: AsteroidShape,
    config: &AsteroidFieldConfig,
    position: Vec2,
    rotation: f32,
) -> impl Bundle {
    let health = Health::new((shape.area() * config.health_per_area).max(1.0));
    (
        Name::new("Asteroid"),
        Asteroid,
        asteroid_physics(&shape.vertices, config),
        shape,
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

pub(crate) fn spawn_asteroid_field(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    field: Res<AsteroidFieldConfig>,
    models: Res<AsteroidModels>,
    arena: Res<ArenaConfig>,
    crystal_config: Res<CrystalConfig>,
) {
    let model_ids: Vec<AsteroidModelId> = models.ids().collect();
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

        let shape = if !model_ids.is_empty() && rng.random_bool(field.custom_model_share.clamp(0.0, 1.0).into()) {
            let id = model_ids[rng.random_range(0..model_ids.len())];
            let model = models.get(id).expect("id comes from the registry");
            AsteroidShape::model(id, model, radius)
        } else {
            AsteroidShape::procedural(rng.random(), radius)
        };
        let reserve = initial_reserve(&shape.vertices, &crystal_config);
        let deposit = CrystalDeposit::generate(&mut rng, &shape.vertices, reserve, &crystal_config, true);
        let velocity = Vec2::from_angle(rng.random_range(0.0..TAU))
            * rng.random_range(0.0..field.max_initial_speed);
        let spin = rng.random_range(-field.max_initial_spin..field.max_initial_spin);

        commands.spawn((
            asteroid_bundle(shape, &field, pos, 0.0),
            deposit,
            LinearVelocity(velocity),
            AngularVelocity(spin),
        ));
    }
}

/// Split destroyed asteroids along the line of the killing shot, moved part of the way
/// towards the centroid ([`AsteroidFieldConfig::split_centroid_pull`]). Both halves keep the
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

        // Cut line along the shot direction, in local space, through a point between the hit
        // and the centroid (the local origin).
        let inverse = rotation.inverse();
        let local_hit = inverse * (event.point - position.0);
        let local_point = local_hit * (1.0 - config.split_centroid_pull.clamp(0.0, 1.0));
        let local_dir = (inverse * event.direction).normalize_or(Vec2::X);
        let local_normal = local_dir.perp();

        for side in [1.0, -1.0] {
            let Some((fragment, centroid)) = shape.cut(local_point, local_normal * side) else {
                continue;
            };
            if fragment.area() < config.min_fragment_area || fragment.thickness() < config.min_fragment_thickness {
                continue; // dust
            }
            let reserve = kept_reserve * fragment.area() / parent_area;
            let fragment_deposit =
                CrystalDeposit::generate(&mut rng, &fragment.vertices, reserve, &crystal_config, false);

            let offset = *rotation * centroid;
            let spin_velocity = ang_vel.0 * offset.perp();
            let separation = *rotation * local_normal * side * config.split_separation_speed;

            commands.spawn((
                asteroid_bundle(fragment, &config, position.0 + offset, rotation.as_radians()),
                fragment_deposit,
                LinearVelocity(lin_vel.0 + spin_velocity + separation),
                AngularVelocity(ang_vel.0),
            ));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The client rebuilds fragment meshes from the source and the cuts, so a fragment's
    /// outline must equal the source outline clipped by its cuts, shifted into local space.
    #[test]
    fn fragment_outline_matches_source_clipped_by_cuts() {
        let source = AsteroidShape::procedural(42, 5.0);
        let (first, _) = source.cut(Vec2::new(0.5, 0.2), Vec2::new(1.0, 0.3).normalize()).unwrap();
        let (second, _) = first.cut(Vec2::new(-0.4, 0.8), Vec2::new(-0.2, 1.0).normalize()).unwrap();
        assert_eq!(second.cuts.len(), 2);

        let mut expected = source.vertices.clone();
        for cut in &second.cuts {
            expected = clip_half_plane(&expected, cut.point, cut.normal);
        }
        let actual: Vec<Vec2> = second.vertices.iter().map(|&v| v + second.source_offset).collect();
        assert!((polygon_area(&expected) - polygon_area(&actual)).abs() < 1e-4);
        assert!(polygon_centroid(&expected).distance(second.source_offset) < 1e-4);
        assert!(polygon_centroid(&second.vertices).length() < 1e-4, "fragments are centred");
    }

    #[test]
    fn thin_fragments_are_lower_and_cast_shorter_shadows() {
        let rock = AsteroidShape::procedural(42, 8.0);
        let edge = rock.vertices.iter().map(|v| v.x).fold(f32::MIN, f32::max);
        let (sliver, _) = rock.cut(Vec2::new(edge - 0.8, 0.0), Vec2::X).unwrap();
        let (chipped, _) = rock.cut(Vec2::new(edge - 0.8, 0.0), -Vec2::X).unwrap();
        assert!(sliver.thickness() < 0.85);
        assert!(sliver.height < rock.height * 0.25, "sliver {} vs rock {}", sliver.height, rock.height);
        assert_eq!(chipped.height, rock.height, "chipping a corner off keeps the rest as tall");

        let light = crate::light::LightConfig::default();
        let shadow = |shape: &AsteroidShape| light.shadow_length(shape.occluder().height());
        assert!(shadow(&sliver) < shadow(&rock) * 0.25);

        let (sliver_of_sliver, _) = sliver.cut(Vec2::ZERO, Vec2::Y).unwrap();
        assert!(sliver_of_sliver.height <= sliver.height, "never taller than the parent");
    }

    #[test]
    fn procedural_outline_is_reproducible() {
        assert_eq!(procedural_outline(9, 3.0), procedural_outline(9, 3.0));
        assert_ne!(procedural_outline(9, 3.0), procedural_outline(10, 3.0));
    }
}
