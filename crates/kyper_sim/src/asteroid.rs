use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{ecs::entity::EntityHashMap, prelude::*};
use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::arena::ArenaConfig;
use crate::asteroid_model::{AsteroidModel, AsteroidModelId, AsteroidModels};
use crate::crystal::{
    CrystalConfig, CrystalDeposit, CrystalKind, choose_deposit_rocks, kept_after_break, whole_units,
};
use crate::extraction_zone::{ExtractionZone, clear_of_zones};
use crate::geometry::{
    clip_half_plane, convex_hull, nearest_surface, polygon_area, polygon_centroid, polygon_width,
};
use crate::health::{Damage, Destroyed, Health};
use crate::match_loop::MatchState;
use crate::megastructure::MegastructureFootprint;
use crate::rng::SimRng;
use crate::rock_mesh::RockMesh;
use crate::slice::{CrossSection, ShadowCaster};
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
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
            AsteroidSource::Procedural { radius, .. } => {
                Some(AsteroidShape::procedural_height(radius))
            }
            AsteroidSource::Model { model, scale } => {
                Some(AsteroidShape::model_height(models.get(model)?, scale))
            }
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
///
/// Immutable: a chip replaces the whole shape, so `Insert` observers (the mesh and its
/// slices) see every change, on the server and on replicating clients alike.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[component(immutable)]
#[reflect(Component)]
pub struct AsteroidShape {
    pub source: AsteroidSource,
    /// Cuts that carved this asteroid out of its source, oldest first. Only cuts that
    /// still form an edge of the outline are kept: a deeper chip at the same spot replaces
    /// the shallower one, so the list stays short however often a rock is hit.
    pub cuts: Vec<Cut>,
    /// Where this asteroid's local origin lies in source space. Asteroids keep the
    /// orientation of their source, so this offset is the only difference between frames.
    pub source_offset: Vec2,
    /// Convex outline in local space, counter-clockwise: the source outline clipped by
    /// `cuts`, the mesh's silhouette from above (its hull, for a concave model). Chips,
    /// splits, health and crystal slots follow it; the collider is the mesh's
    /// cross-section ([`crate::rock_mesh::RockMesh::cross_section`]). Centred on the centroid when the
    /// asteroid is spawned or split off; chips keep the frame (so welds, beam anchors and
    /// crystal slots stay put) and leave the centroid off the origin.
    pub vertices: Vec<Vec2>,
    /// Vertical extent (m), centred on the plane. Uncut asteroids have the height of their
    /// source; cut ones the height a rock of their thickness would have (see
    /// [`AsteroidShape::cut`]), so thin pieces come out low. The carved source mesh is
    /// squashed to it, so it sets how long the asteroid's shadow is.
    pub height: f32,
}

/// A chip taken off an asteroid by [`AsteroidShape::chip`].
#[derive(Debug, Clone)]
pub struct Chipped {
    /// The asteroid without the chip, in the same local frame.
    pub rest: AsteroidShape,
    /// The chip, centred on its own centroid.
    pub chip: AsteroidShape,
    /// Centroid of the chip in the asteroid's local frame.
    pub chip_centroid: Vec2,
}

impl AsteroidShape {
    /// Minimum width of a procedural outline per unit of radius, rounded down: outlines
    /// are about 1.3 to 1.7 radii across at their narrowest. Turns a fragment's thickness
    /// into the radius of a procedural rock that thick, so an uncut rock maps to at least
    /// its own height and chipping a corner off does not lower the rest.
    const WIDTH_PER_RADIUS: f32 = 1.3;

    /// Distance (m) within which an outline vertex counts as lying on a cut line.
    const ON_CUT: f32 = 1e-3;

    /// Height of the tallest asteroid (m). Bounds the 2D light field's shadow rays.
    pub const MAX_HEIGHT: f32 = 6.0;

    /// Height of a procedural rock of the given radius. Bigger rocks are taller, so they
    /// read as more massive.
    pub fn procedural_height(radius: f32) -> f32 {
        (radius * 0.8).clamp(0.4, Self::MAX_HEIGHT)
    }

    pub fn procedural(seed: u64, radius: f32) -> Self {
        let height = Self::procedural_height(radius);
        Self::uncut(
            AsteroidSource::Procedural { seed, radius },
            procedural_outline(seed, radius),
            height,
        )
    }

    pub fn model(id: AsteroidModelId, model: &AsteroidModel, scale: f32) -> Self {
        let outline = model.outline.iter().map(|&v| v * scale).collect();
        Self::uncut(
            AsteroidSource::Model { model: id, scale },
            outline,
            Self::model_height(model, scale),
        )
    }

    /// Capped at [`AsteroidShape::MAX_HEIGHT`]: very tall models are squashed a little.
    fn model_height(model: &AsteroidModel, scale: f32) -> f32 {
        (model.height * scale).min(Self::MAX_HEIGHT)
    }

    fn uncut(source: AsteroidSource, outline: Vec<Vec2>, height: f32) -> Self {
        Self {
            source,
            cuts: Vec::new(),
            source_offset: Vec2::ZERO,
            vertices: outline,
            height,
        }
    }

    /// The piece on the `normal` side of the line through `point` (both in local space),
    /// re-centred on its own centroid. Returns the piece and its centroid in the old local
    /// frame, or `None` if nothing (or only a sliver) is left on that side.
    ///
    /// The piece is as tall as a procedural rock of its thickness, but never taller than
    /// this one: cuts are vertical, so a thin slice would otherwise stand as a tall wall.
    pub fn cut(&self, point: Vec2, normal: Vec2) -> Option<(Self, Vec2)> {
        let piece = self.clipped(point, normal)?;
        let centroid = polygon_centroid(&piece.vertices);
        let fragment = Self {
            source_offset: self.source_offset + centroid,
            vertices: piece.vertices.iter().map(|&v| v - centroid).collect(),
            ..piece
        };
        Some((fragment, centroid))
    }

    /// Cuts off the piece on the `-normal` side of the line through `point` (local space).
    /// The rest keeps this frame; `None` if either side is empty.
    pub fn chip(&self, point: Vec2, normal: Vec2) -> Option<Chipped> {
        let rest = self.clipped(point, normal)?;
        let (chip, chip_centroid) = self.cut(point, -normal)?;
        Some(Chipped {
            rest,
            chip,
            chip_centroid,
        })
    }

    /// The part on the `normal` side, in this frame, with the cut appended and the cuts
    /// that no longer form an edge dropped.
    fn clipped(&self, point: Vec2, normal: Vec2) -> Option<Self> {
        let vertices = clip_half_plane(&self.vertices, point, normal);
        if vertices.len() < 3 {
            return None;
        }
        let in_source: Vec<Vec2> = vertices.iter().map(|&v| v + self.source_offset).collect();
        let mut cuts = self.cuts.clone();
        cuts.push(Cut {
            point: point + self.source_offset,
            normal,
        });
        cuts.retain(|cut| {
            in_source
                .iter()
                .filter(|&&v| (v - cut.point).dot(cut.normal).abs() < Self::ON_CUT)
                .count()
                >= 2
        });
        Some(Self {
            source: self.source.clone(),
            cuts,
            source_offset: self.source_offset,
            height: Self::procedural_height(polygon_width(&vertices) / Self::WIDTH_PER_RADIUS)
                .min(self.height),
            vertices,
        })
    }

    pub fn centroid(&self) -> Vec2 {
        polygon_centroid(&self.vertices)
    }

    pub fn area(&self) -> f32 {
        polygon_area(&self.vertices)
    }

    /// Narrowest width of the outline (m).
    pub fn thickness(&self) -> f32 {
        polygon_width(&self.vertices)
    }
}

/// How long (ticks) a [`RockDust`] stays around: long enough to replicate and be shown, also
/// by a client that stutters.
pub const ROCK_DUST_TICKS: u64 = 64;

/// Where a breaking asteroid, or the part of it that left no fragment, turned to dust. One per broken rock at most. Left by the
/// authoritative sim only and short-lived, like a [`ProjectileHit`](crate::weapon::ProjectileHit),
/// so clients show it once from replicated state, and never for a rock that is gone for
/// another reason. Nothing in the sim reacts to it.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct RockDust {
    /// The centroid of what turned to dust. Here rather than in a `Position`, which is only
    /// replicated for rigid bodies.
    pub position: Vec2,
    /// How much of the rock turned to dust (m²).
    pub area: f32,
    /// How that part of the rock was moving (m/s).
    pub velocity: Vec2,
    /// The way the shot that broke the rock flew.
    pub shot_direction: Dir2,
    /// Despawned at this tick.
    pub until_tick: u64,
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
    /// How far (m) what hurts ships (mines, seekers, grapplers) keeps from where ships
    /// spawn: the origin, the AI ships' spawns and a respawning ship's spot. Beyond a
    /// seeker's and a grappler's acquire range, so nothing goes for a ship that just
    /// spawned.
    pub hazard_clearance: f32,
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
    /// Rocks smaller than this (m²) crumble into chips and dust when destroyed instead of
    /// splitting in two.
    pub crumble_area: f32,
    /// How deep (m) a hit cuts a chip off the surface: this times the square root of the
    /// damage (0.3 m for a gun hit), up to `max_chip_depth`.
    pub chip_depth_per_sqrt_damage: f32,
    /// Hits that would cut less deep than this (m) leave no chip: soft bumps don't wear
    /// rocks down, and rocks don't collect hundreds of tiny cuts.
    pub min_chip_depth: f32,
    pub max_chip_depth: f32,
    /// A chip is at most this many times as wide as it is deep. A cut parallel to a flat
    /// face would take a slab off the whole face; such hits take the nearest corner off
    /// instead, as big as the chip may be.
    pub max_chip_width_per_depth: f32,
    /// Speed (m/s) at which chips and crumbled pieces fly off, along the surface normal.
    pub chip_speed: f32,
    /// Share of the field built from custom models (when any are loaded), 0..=1.
    pub custom_model_share: f32,
}

impl AsteroidFieldConfig {
    /// Depth of the chip a hit of `damage` cuts off, or `None` if it is too weak to chip.
    pub fn chip_depth(&self, damage: f32) -> Option<f32> {
        let depth =
            (self.chip_depth_per_sqrt_damage * damage.max(0.0).sqrt()).min(self.max_chip_depth);
        (depth >= self.min_chip_depth).then_some(depth)
    }

    /// The line a hit at `local_hit` of `damage` chips along, as a cut keeping the rest
    /// (point and normal, local space), or `None` if the hit is too weak to chip.
    ///
    /// The line runs parallel to the surface at the chip depth under the hit. Where the
    /// surface is too flat for that to stay a small cap (wider than
    /// `max_chip_width_per_depth` allows), the nearest corner is cut off along its bisector
    /// instead, as deep as gives the largest chip allowed. A convex rock cannot lose a cap
    /// from the middle of a flat face and stay convex.
    pub fn chip_line(
        &self,
        shape: &AsteroidShape,
        local_hit: Vec2,
        damage: f32,
    ) -> Option<(Vec2, Vec2)> {
        let depth = self.chip_depth(damage)?;
        let max_area = self.max_chip_width_per_depth * depth * depth;
        let removed = |point: Vec2, outward: Vec2| {
            polygon_area(&clip_half_plane(&shape.vertices, point, outward))
        };

        let (surface, outward) = nearest_surface(&shape.vertices, local_hit)?;
        let parallel = surface - outward * depth;
        if removed(parallel, outward) <= max_area {
            return Some((parallel, -outward));
        }

        let corner = shape.vertices.iter().copied().min_by(|a, b| {
            a.distance_squared(surface)
                .total_cmp(&b.distance_squared(surface))
        })?;
        let (_, bisector) = nearest_surface(&shape.vertices, corner)?;
        // The cap grows with its depth: bisect for the one as big as allowed.
        let (mut shallow, mut deep) = (0.0, depth);
        while removed(corner - bisector * deep, bisector) < max_area && deep < shape.thickness() {
            deep *= 2.0;
        }
        for _ in 0..16 {
            let middle = (shallow + deep) * 0.5;
            if removed(corner - bisector * middle, bisector) < max_area {
                shallow = middle;
            } else {
                deep = middle;
            }
        }
        Some((corner - bisector * shallow, -bisector))
    }

    /// Whether a piece is big and thick enough to stay an asteroid rather than turn to dust.
    pub fn is_fragment(&self, shape: &AsteroidShape) -> bool {
        shape.area() >= self.min_fragment_area && shape.thickness() >= self.min_fragment_thickness
    }
}

impl Default for AsteroidFieldConfig {
    fn default() -> Self {
        Self {
            count: 135,
            min_radius: 0.6,
            max_radius: 12.0,
            density: 3.0,
            max_initial_speed: 1.5,
            max_initial_spin: 0.3,
            spawn_clearance: 15.0,
            hazard_clearance: 45.0,
            health_per_area: 1.5,
            min_fragment_area: 0.5,
            min_fragment_thickness: 0.5,
            split_centroid_pull: 0.5,
            split_separation_speed: 1.5,
            crumble_area: 4.0,
            chip_depth_per_sqrt_damage: 0.095,
            min_chip_depth: 0.2,
            max_chip_depth: 1.5,
            max_chip_width_per_depth: 5.0,
            chip_speed: 2.5,
            custom_model_share: 0.5,
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Asteroid>()
        .register_type::<AsteroidShape>()
        .register_type::<AsteroidFieldConfig>()
        .register_type::<RockDust>()
        .init_resource::<AsteroidFieldConfig>()
        .init_resource::<AsteroidModels>()
        .add_observer(build_rock)
        .add_systems(
            FixedUpdate,
            (
                // Before this tick's explosions write their damage, so a chip only ever
                // follows damage that `apply_damage` has applied: a rock it destroyed
                // splits instead.
                chip_asteroids
                    .in_set(SimSet::Destruction)
                    .before(crate::explosion::apply_blasts)
                    .run_if(is_authoritative),
                // Clients see the pieces through replication: a client splitting a rock its
                // prediction destroyed would keep pieces the server never made.
                (expire_rock_dust, split_asteroids)
                    .chain()
                    .in_set(SimSet::Destruction)
                    .run_if(is_authoritative),
            ),
        );
}

/// Builds an asteroid's mesh from its shape, and its slices from the mesh: the
/// cross-section is its collider (Avian recomputes the mass from it) and blocks light and
/// sight, the part above the plane casts its star shadow (PLAN §7.4). Rebuilt whenever the
/// shape changes (chips), carving only the new cuts. An observer rather than part of
/// [`asteroid_bundle`], so replicated asteroids on network clients get it too.
///
/// A rock whose mesh can't be built (an unknown model, or cuts that leave nothing by
/// rounding) is a prism over its outline instead, as is the section of one whose mesh
/// misses the plane.
fn build_rock(
    trigger: On<Insert<AsteroidShape>>,
    rocks: Query<(&AsteroidShape, Option<&RockMesh>)>,
    models: Res<AsteroidModels>,
    mut commands: Commands,
) {
    let Ok((shape, previous)) = rocks.get(trigger.entity) else {
        return;
    };
    let mesh = RockMesh::new(shape, &models, previous);
    let section = mesh
        .as_ref()
        .and_then(RockMesh::cross_section)
        .unwrap_or_else(|| CrossSection::convex(&shape.vertices));
    let caster = match &mesh {
        Some(mesh) => mesh.shadow_caster(),
        None => {
            warn!(
                "could not build asteroid mesh from {:?}, using a prism",
                shape.source
            );
            ShadowCaster::prism(&shape.vertices, shape.height)
        }
    };
    let collider = section.collider().unwrap_or_else(|| Collider::circle(0.5));
    // One insert, so observers of the slices see the mesh they come from.
    let mut rock = commands.entity(trigger.entity);
    match mesh {
        Some(mesh) => rock.insert((collider, section, caster, mesh)),
        None => rock
            .remove::<RockMesh>()
            .insert((collider, section, caster)),
    };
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
        asteroid_physics(config),
        shape,
        health,
        Position(position),
        Rotation::radians(rotation),
        Transform::from_translation(position.extend(0.0))
            .with_rotation(Quat::from_rotation_z(rotation)),
    )
}

/// Constant physics components of an asteroid. Network clients add these to replicated
/// asteroids ("blueprint" pattern); the collider follows the shape (see
/// [`build_rock`]).
pub fn asteroid_physics(config: &AsteroidFieldConfig) -> impl Bundle + use<> {
    (RigidBody::Dynamic, ColliderDensity(config.density))
}

pub(crate) fn spawn_asteroid_field(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    field: Res<AsteroidFieldConfig>,
    models: Res<AsteroidModels>,
    arena: Res<ArenaConfig>,
    crystal_config: Res<CrystalConfig>,
    footprint: Res<MegastructureFootprint>,
    zones: Query<&ExtractionZone>,
) {
    let model_ids: Vec<AsteroidModelId> = models.ids().collect();
    let mut placed: Vec<(Vec2, f32)> = Vec::new();
    let mut rocks: Vec<(AsteroidShape, Vec2, Vec2, f32)> = Vec::new();
    let mut attempts = 0;

    while placed.len() < field.count && attempts < field.count * 50 {
        attempts += 1;
        // Bias towards smaller asteroids: lots of small, few big.
        let t: f32 = rng.random_range(0.0..1.0);
        let radius = field.min_radius + (field.max_radius - field.min_radius) * t * t;
        let pos = Vec2::from_angle(rng.random_range(0.0..TAU))
            * rng.random_range(0.0..1.0f32).sqrt()
            * (arena.radius - radius - 5.0);

        if pos.length() < field.spawn_clearance + radius
            || !footprint.is_clear(pos, radius + 2.0)
            || !clear_of_zones(zones.iter(), pos, radius + 2.0)
        {
            continue;
        }
        if placed
            .iter()
            .any(|&(p, r)| p.distance(pos) < r + radius + 1.0)
        {
            continue;
        }
        placed.push((pos, radius));

        let shape = if !model_ids.is_empty()
            && rng.random_bool(field.custom_model_share.clamp(0.0, 1.0).into())
        {
            let id = model_ids[rng.random_range(0..model_ids.len())];
            let model = models.get(id).expect("id comes from the registry");
            AsteroidShape::model(id, model, radius)
        } else {
            AsteroidShape::procedural(rng.random(), radius)
        };
        let velocity = Vec2::from_angle(rng.random_range(0.0..TAU))
            * rng.random_range(0.0..field.max_initial_speed);
        let spin = rng.random_range(-field.max_initial_spin..field.max_initial_spin);
        rocks.push((shape, pos, velocity, spin));
    }

    // A few rocks hold crystals, the rarer kinds further out.
    let mut kinds: Vec<Option<CrystalKind>> = vec![None; rocks.len()];
    for (index, kind) in choose_deposit_rocks(&mut rng, &placed, arena.radius, &crystal_config) {
        kinds[index] = Some(kind);
    }
    for ((shape, pos, velocity, spin), kind) in rocks.into_iter().zip(kinds) {
        let deposit = kind.map(|kind| {
            let reserve = rng.random_range(crystal_config.reserve(kind));
            CrystalDeposit::generate(&mut rng, &shape.vertices, kind, reserve, &crystal_config)
        });
        let mut rock = commands.spawn((
            asteroid_bundle(shape, &field, pos, 0.0),
            LinearVelocity(velocity),
            AngularVelocity(spin),
        ));
        if let Some(deposit) = deposit {
            rock.insert(deposit);
        }
    }
}

/// Share of the shot's direction along the surface that a chip takes along, on top of
/// flying off along the surface normal.
const CHIP_SHOT_SHARE: f32 = 0.5;

/// Every hit on an asteroid that survives it cuts a chip off at the impact point (see
/// [`AsteroidFieldConfig::chip_line`]). The rock keeps its frame and its health per
/// area. Of a deposit the chip takes its share of the reserve and the vein on it; nothing
/// spills, so shooting a rock mines nothing. A chip big enough to be a fragment flies off
/// as a small asteroid, with the deposit if the vein runs on it; anything smaller is dust,
/// and its crystals are lost with it.
///
/// Hits that would leave too little of the rock don't chip; it breaks once its health is
/// gone (see [`split_asteroids`]).
pub(crate) fn chip_asteroids(
    mut commands: Commands,
    mut hits: MessageReader<Damage>,
    mut rng: ResMut<SimRng>,
    config: Res<AsteroidFieldConfig>,
    mut asteroids: Query<
        (
            &AsteroidShape,
            Option<&mut CrystalDeposit>,
            &mut Health,
            &Position,
            &Rotation,
            &LinearVelocity,
            &AngularVelocity,
        ),
        With<Asteroid>,
    >,
) {
    // Shapes are inserted at the end: a rock hit twice in one tick is chipped twice.
    let mut chipped: EntityHashMap<AsteroidShape> = EntityHashMap::default();
    for hit in hits.read() {
        let Ok((shape, deposit, mut health, position, rotation, lin_vel, ang_vel)) =
            asteroids.get_mut(hit.target)
        else {
            continue;
        };
        if health.current <= 0.0 {
            continue; // destroyed: it splits
        }
        let shape = chipped.get(&hit.target).unwrap_or(shape).clone();
        let local_hit = rotation.inverse() * (hit.point - position.0);
        let Some((cut_point, cut_normal)) = config.chip_line(&shape, local_hit, hit.amount) else {
            continue;
        };
        let Some(Chipped {
            rest,
            chip,
            chip_centroid,
        }) = shape.chip(cut_point, cut_normal)
        else {
            continue;
        };
        if !config.is_fragment(&rest) {
            continue;
        }

        let area = shape.area().max(1e-6);
        // The chip takes its share of the deposit, and the vein on it, if any.
        let chip_deposit = deposit.and_then(|mut deposit| {
            let parent = deposit.clone();
            let reserve = deposit.take_chip(&mut rng, cut_point, cut_normal, chip.area() / area);
            parent.of_fragment(&chip.vertices, chip_centroid, reserve)
        });
        health.max = (rest.area() * config.health_per_area).max(1.0);
        health.current *= rest.area() / area;

        let normal = *rotation * -cut_normal;
        let offset = *rotation * (chip_centroid - shape.centroid());
        let surface_velocity = lin_vel.0 + ang_vel.0 * offset.perp();
        let shot = hit.direction.normalize_or_zero();
        let along_surface = shot - normal * shot.dot(normal);
        let chip_velocity =
            surface_velocity + (normal + along_surface * CHIP_SHOT_SHARE) * config.chip_speed;

        // A chip too small to be a fragment is dust, its crystals lost with it.
        if config.is_fragment(&chip) {
            let mut fragment = commands.spawn((
                asteroid_bundle(
                    chip,
                    &config,
                    position.0 + *rotation * chip_centroid,
                    rotation.as_radians(),
                ),
                LinearVelocity(chip_velocity),
                AngularVelocity(ang_vel.0),
            ));
            if let Some(chip_deposit) = chip_deposit {
                fragment.insert(chip_deposit);
            }
        }
        chipped.insert(hit.target, rest);
    }
    for (asteroid, shape) in chipped {
        commands.entity(asteroid).insert(shape);
    }
}

/// Breaks destroyed asteroids. A rock at least [`AsteroidFieldConfig::crumble_area`] big is
/// split along the line of the killing shot, moved part of the way towards the centroid
/// ([`AsteroidFieldConfig::split_centroid_pull`]); the two halves get pushed apart a
/// little. A smaller rock crumbles: it is cut into quarters along and across the shot,
/// which fly off as chips or turn to dust. Every piece keeps the parent's motion
/// (including the velocity from its spin). Of a deposit, the reserve that didn't spill
/// out is shared between the pieces by area; a piece the vein runs on keeps its share and
/// the vein on it, the others' shares are lost. The pieces that turn to dust leave one
/// [`RockDust`] between them.
pub(crate) fn split_asteroids(
    mut commands: Commands,
    mut destroyed: MessageReader<Destroyed>,
    mut rng: ResMut<SimRng>,
    config: Res<AsteroidFieldConfig>,
    crystal_config: Res<CrystalConfig>,
    tick: Res<SimTick>,
    asteroids: Query<
        (
            &AsteroidShape,
            Option<&CrystalDeposit>,
            &Position,
            &Rotation,
            &LinearVelocity,
            &AngularVelocity,
        ),
        With<Asteroid>,
    >,
) {
    for event in destroyed.read() {
        let Ok((shape, deposit, position, rotation, lin_vel, ang_vel)) =
            asteroids.get(event.entity)
        else {
            continue;
        };
        let parent_area = shape.area().max(1e-6);
        let kept_reserve =
            deposit.map_or(0.0, |deposit| kept_after_break(deposit, &crystal_config));
        commands.entity(event.entity).despawn();

        let inverse = rotation.inverse();
        let centroid = shape.centroid();
        let local_hit = inverse * (event.point - position.0);
        let local_dir = (inverse * event.direction).normalize_or(Vec2::X);
        let local_normal = local_dir.perp();

        // Each piece with its centroid in the parent's frame and its push (local).
        let pieces: Vec<(AsteroidShape, Vec2, Vec2)> = if shape.area() < config.crumble_area {
            [(1.0, 1.0), (1.0, -1.0), (-1.0, 1.0), (-1.0, -1.0)]
                .into_iter()
                .filter_map(|(along, across)| {
                    let (half, half_centroid) = shape.cut(centroid, local_dir * along)?;
                    let (quarter, quarter_centroid) =
                        half.cut(centroid - half_centroid, local_normal * across)?;
                    let piece_centroid = half_centroid + quarter_centroid;
                    let push = (piece_centroid - centroid).normalize_or_zero() * config.chip_speed;
                    Some((quarter, piece_centroid, push))
                })
                .collect()
        } else {
            // Cut line along the shot direction, through a point between the hit and the centroid.
            let local_point = local_hit.lerp(centroid, config.split_centroid_pull.clamp(0.0, 1.0));
            [1.0, -1.0]
                .into_iter()
                .filter_map(|side| {
                    let (half, half_centroid) = shape.cut(local_point, local_normal * side)?;
                    Some((
                        half,
                        half_centroid,
                        local_normal * side * config.split_separation_speed,
                    ))
                })
                .collect()
        };

        let mut dust_area = 0.0;
        let mut dust_moment = Vec2::ZERO;
        for (piece, piece_centroid, push) in pieces {
            if !config.is_fragment(&piece) {
                dust_area += piece.area();
                dust_moment += piece_centroid * piece.area();
                continue;
            }
            let piece_deposit = deposit.and_then(|deposit| {
                let reserve = whole_units(&mut rng, kept_reserve * piece.area() / parent_area);
                deposit.of_fragment(&piece.vertices, piece_centroid, reserve)
            });
            let spin_velocity = ang_vel.0 * (*rotation * (piece_centroid - centroid)).perp();
            let mut fragment = commands.spawn((
                asteroid_bundle(
                    piece,
                    &config,
                    position.0 + *rotation * piece_centroid,
                    rotation.as_radians(),
                ),
                LinearVelocity(lin_vel.0 + spin_velocity + *rotation * push),
                AngularVelocity(ang_vel.0),
            ));
            if let Some(piece_deposit) = piece_deposit {
                fragment.insert(piece_deposit);
            }
        }

        if dust_area > 0.0 {
            let dust_centroid = dust_moment / dust_area;
            let spin_velocity = ang_vel.0 * (*rotation * (dust_centroid - centroid)).perp();
            commands.spawn((
                Name::new("Rock dust"),
                RockDust {
                    position: position.0 + *rotation * dust_centroid,
                    area: dust_area,
                    velocity: lin_vel.0 + spin_velocity,
                    shot_direction: Dir2::new(*rotation * local_dir).unwrap_or(Dir2::X),
                    until_tick: tick.0 + ROCK_DUST_TICKS,
                },
            ));
        }
    }
}

fn expire_rock_dust(mut commands: Commands, tick: Res<SimTick>, dust: Query<(Entity, &RockDust)>) {
    for (entity, dust) in &dust {
        if tick.0 >= dust.until_tick {
            commands.entity(entity).despawn();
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
        let (first, _) = source
            .cut(Vec2::new(0.5, 0.2), Vec2::new(1.0, 0.3).normalize())
            .unwrap();
        let (second, _) = first
            .cut(Vec2::new(-0.4, 0.8), Vec2::new(-0.2, 1.0).normalize())
            .unwrap();
        assert_eq!(second.cuts.len(), 2);

        let mut expected = source.vertices.clone();
        for cut in &second.cuts {
            expected = clip_half_plane(&expected, cut.point, cut.normal);
        }
        let actual: Vec<Vec2> = second
            .vertices
            .iter()
            .map(|&v| v + second.source_offset)
            .collect();
        assert!((polygon_area(&expected) - polygon_area(&actual)).abs() < 1e-4);
        assert!(polygon_centroid(&expected).distance(second.source_offset) < 1e-4);
        assert!(
            polygon_centroid(&second.vertices).length() < 1e-4,
            "fragments are centred"
        );
    }

    #[test]
    fn thin_fragments_are_lower_and_cast_shorter_shadows() {
        let rock = AsteroidShape::procedural(42, 8.0);
        let edge = rock.vertices.iter().map(|v| v.x).fold(f32::MIN, f32::max);
        let (sliver, _) = rock.cut(Vec2::new(edge - 0.8, 0.0), Vec2::X).unwrap();
        let (chipped, _) = rock.cut(Vec2::new(edge - 0.8, 0.0), -Vec2::X).unwrap();
        assert!(sliver.thickness() < 0.85);
        assert!(
            sliver.height < rock.height * 0.25,
            "sliver {} vs rock {}",
            sliver.height,
            rock.height
        );
        assert_eq!(
            chipped.height, rock.height,
            "chipping a corner off keeps the rest as tall"
        );

        // The shadow is as long as the mesh is high.
        let top = |shape: &AsteroidShape| {
            RockMesh::new(shape, &AsteroidModels::default(), None)
                .unwrap()
                .shadow_caster()
                .top()
        };
        assert!(top(&sliver) < top(&rock) * 0.25);

        let (sliver_of_sliver, _) = sliver.cut(Vec2::ZERO, Vec2::Y).unwrap();
        assert!(
            sliver_of_sliver.height <= sliver.height,
            "never taller than the parent"
        );
    }

    #[test]
    fn procedural_outline_is_reproducible() {
        assert_eq!(procedural_outline(9, 3.0), procedural_outline(9, 3.0));
        assert_ne!(procedural_outline(9, 3.0), procedural_outline(10, 3.0));
    }
}
