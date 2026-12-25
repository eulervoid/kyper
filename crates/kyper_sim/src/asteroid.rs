use std::collections::VecDeque;
use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{ecs::entity::EntityHashMap, prelude::*};
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, ArenaPart};
use crate::asteroid_model::{AsteroidModel, AsteroidModelId, AsteroidModels};
use crate::drill::DrillConfig;
use crate::extraction_zone::{ExtractionZone, clear_of_zones};
use crate::gas::{GasConfig, GasPocket, choose_gas_rocks};
use crate::geometry::{
    clip_half_plane, convex_hull, nearest_surface, polygon_area, polygon_centroid, polygon_width,
};
use crate::health::{Damage, Destroyed, Health};
use crate::match_loop::MatchState;
use crate::megastructure::MegastructureFootprint;
use crate::pickup::PickupConfig;
use crate::procedural_rock::{RockFamily, RockPlan};
use crate::rng::SimRng;
use crate::rock_mesh::RockMesh;
use crate::slice::{CrossSection, ShadowCaster};
use crate::substance::{
    HiddenVein, RockContents, Spill, SubstanceConfig, SubstanceDeposit, choose_deposit_rocks,
    spawn_substance_pickups,
};
use crate::{SimSet, is_authoritative};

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
    /// Generated ([`crate::procedural_rock`]). `radius` sets its size: about the area of a
    /// round rock that big, whatever the family.
    Procedural {
        family: RockFamily,
        seed: u64,
        radius: f32,
    },
    /// A custom mesh from [`AsteroidModels`], uniformly scaled.
    Model { model: AsteroidModelId, scale: f32 },
}

impl AsteroidSource {
    /// Height of the uncut asteroid (m), or `None` if the model is unknown.
    pub fn height(&self, models: &AsteroidModels) -> Option<f32> {
        match *self {
            AsteroidSource::Procedural {
                family,
                seed,
                radius,
            } => Some(RockPlan::new(family, seed, radius).height),
            AsteroidSource::Model { model, scale } => {
                Some(AsteroidShape::model_height(models.get(model)?, scale))
            }
        }
    }

    /// The uncut asteroid from above with its bays, in source space, or `None` if the model
    /// is unknown. Cuts go by it.
    fn plan(&self, models: &AsteroidModels) -> Option<CrossSection> {
        match *self {
            AsteroidSource::Procedural {
                family,
                seed,
                radius,
            } => Some(CrossSection::of_outline(
                &RockPlan::new(family, seed, radius).outline,
            )),
            AsteroidSource::Model { model, scale } => {
                Some(models.get(model)?.section.scaled(scale))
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

/// What `cuts` leave of an asteroid's `plan`, or `None` if nothing.
fn carved_plan(plan: &CrossSection, cuts: &[Cut]) -> Option<CrossSection> {
    cuts.iter().try_fold(plan.clone(), |left, cut| {
        left.clipped(cut.point, cut.normal)
    })
}

/// A cut that keeps the convex polygon `kept` and takes off `other`, halfway between them,
/// or `None` if they overlap. Between two convex polygons that are apart, one of their edges
/// always gives such a line.
fn separating_cut(kept: &[Vec2], other: &[Vec2]) -> Option<Cut> {
    let widest_gap = |from: &[Vec2], to: &[Vec2]| {
        (0..from.len())
            .filter_map(|index| {
                let corner = from[index];
                let outward = -(from[(index + 1) % from.len()] - corner)
                    .try_normalize()?
                    .perp();
                let gap = to
                    .iter()
                    .map(|&point| (point - corner).dot(outward))
                    .fold(f32::INFINITY, f32::min);
                Some((gap, corner + outward * gap * 0.5, outward))
            })
            .max_by(|a, b| a.0.total_cmp(&b.0))
    };
    let (from_kept, point, outward) = widest_gap(kept, other)?;
    let (from_other, other_point, other_outward) = widest_gap(other, kept)?;
    let cut = if from_kept >= from_other {
        Cut {
            point,
            normal: -outward,
        }
    } else {
        Cut {
            point: other_point,
            normal: other_outward,
        }
    };
    (from_kept.max(from_other) > 0.0).then_some(cut)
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
    /// still form an edge of the outline (or keep another piece of the rock away) are kept: a deeper chip at the same spot replaces
    /// the shallower one, so the list stays short however often a rock is hit.
    pub cuts: Vec<Cut>,
    /// Where this asteroid's local origin lies in source space. Asteroids keep the
    /// orientation of their source, so this offset is the only difference between frames.
    pub source_offset: Vec2,
    /// Convex outline in local space, counter-clockwise: the hull of what `cuts` leave of
    /// the source, seen from above. Chips, splits and health follow it. Where the rock's
    /// surface really is, bays and all, says the mesh's cross-section
    /// ([`crate::rock_mesh::RockMesh::cross_section`]): the collider, and what things stand on. Centred on the centroid when the
    /// asteroid is spawned or split off; chips keep the frame (so welds, beam anchors and
    /// substance slots stay put) and leave the centroid off the origin.
    pub vertices: Vec<Vec2>,
    /// Vertical extent (m), centred on the plane. Uncut asteroids have the height of their
    /// source; cut ones the height a rock of their thickness would have (see
    /// [`AsteroidShape::cut`]), so thin pieces come out low. The carved source mesh is
    /// squashed to it, so it sets how long the asteroid's shadow is.
    pub height: f32,
}

/// A piece cut off an asteroid.
#[derive(Debug, Clone)]
pub struct RockPiece {
    /// Centred on its own centroid.
    pub shape: AsteroidShape,
    /// That centroid, in the frame of the asteroid it was cut from.
    pub centroid: Vec2,
}

/// An asteroid after a chip came off it ([`AsteroidShape::chip`]).
#[derive(Debug, Clone)]
pub struct Chipped {
    /// The asteroid without the chip, in the same local frame.
    pub rest: AsteroidShape,
    /// What came off: the chip, or several pieces if it spanned a bay or broke a neck.
    pub chips: Vec<RockPiece>,
}

impl AsteroidShape {
    /// Minimum width of a procedural outline per unit of radius, rounded down: outlines
    /// are about 1.3 to 1.7 radii across at their narrowest. Turns a fragment's thickness
    /// into the radius of a procedural rock that thick, so an uncut rock maps to at least
    /// its own height and chipping a corner off does not lower the rest.
    const WIDTH_PER_RADIUS: f32 = 1.3;

    /// Distance (m) within which an outline vertex counts as lying on a cut line.
    const ON_CUT: f32 = 1e-3;

    /// A cut that takes less than this (m²) off a piece doesn't matter to it.
    const MATTERING_AREA: f32 = 1e-3;

    /// Height of the tallest asteroid (m). Bounds the 2D light field's shadow rays.
    pub const MAX_HEIGHT: f32 = 6.0;

    /// Height of a procedural rock of the given radius. Bigger rocks are taller, so they
    /// read as more massive.
    pub fn procedural_height(radius: f32) -> f32 {
        (radius * 0.8).clamp(0.4, Self::MAX_HEIGHT)
    }

    /// Height of a rock whose outline is this narrow (m).
    pub(crate) fn height_for_width(width: f32) -> f32 {
        Self::procedural_height(width / Self::WIDTH_PER_RADIUS)
    }

    pub fn procedural(family: RockFamily, seed: u64, radius: f32) -> Self {
        let plan = RockPlan::new(family, seed, radius);
        Self::uncut(
            AsteroidSource::Procedural {
                family,
                seed,
                radius,
            },
            convex_hull(&plan.outline),
            plan.height,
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

    /// What is left on the `normal` side of the line through `point` (both in local space),
    /// each piece centred on its own centroid, the biggest first. A cut across a bay can
    /// leave several; none if there is nothing on that side.
    ///
    /// A piece is as tall as a procedural rock of its thickness, but never taller than
    /// this one: cuts are vertical, so a thin slice would otherwise stand as a tall wall.
    pub fn cut(&self, models: &AsteroidModels, point: Vec2, normal: Vec2) -> Vec<RockPiece> {
        self.clipped(models, point, normal)
            .into_iter()
            .map(Self::recentred)
            .collect()
    }

    /// Cuts off what is on the `-normal` side of the line through `point` (local space).
    /// The rest keeps this frame; `None` if either side is empty. Where the cut leaves the
    /// rest in several pieces, all but the biggest come off too.
    pub fn chip(&self, models: &AsteroidModels, point: Vec2, normal: Vec2) -> Option<Chipped> {
        let mut kept = self.clipped(models, point, normal).into_iter();
        let rest = kept.next()?;
        let mut chips = self.cut(models, point, -normal);
        if chips.is_empty() {
            return None;
        }
        chips.extend(kept.map(Self::recentred));
        Some(Chipped { rest, chips })
    }

    fn recentred(self) -> RockPiece {
        let centroid = self.centroid();
        RockPiece {
            shape: Self {
                source_offset: self.source_offset + centroid,
                vertices: self.vertices.iter().map(|&v| v - centroid).collect(),
                ..self
            },
            centroid,
        }
    }

    /// The pieces on the `normal` side, in this frame, the biggest first.
    ///
    /// Goes by the rock as seen from above with its bays, not by the outline: a piece's
    /// outline spans what rock there is, and what a cut leaves apart becomes several
    /// pieces, each with the cuts that separate it from the others.
    fn clipped(&self, models: &AsteroidModels, point: Vec2, normal: Vec2) -> Vec<Self> {
        let Some(normal) = normal.try_normalize() else {
            return Vec::new();
        };
        let plan = self.source.plan(models).unwrap_or_else(|| {
            let outline: Vec<Vec2> = self
                .vertices
                .iter()
                .map(|&v| v + self.source_offset)
                .collect();
            CrossSection::convex(&outline)
        });
        let mut cuts = self.cuts.clone();
        cuts.push(Cut {
            point: point + self.source_offset,
            normal,
        });
        let Some(left) = carved_plan(&plan, &cuts) else {
            return Vec::new();
        };
        let islands = left.island_hulls();
        let separated: Option<Vec<Vec<Cut>>> = (0..islands.len())
            .map(|island| {
                let mut cuts = cuts.clone();
                for other in (0..islands.len()).filter(|&other| other != island) {
                    cuts.push(separating_cut(&islands[island], &islands[other])?);
                }
                Some(cuts)
            })
            .collect();
        match separated {
            Some(cuts) => islands
                .into_iter()
                .zip(cuts)
                .map(|(outline, cuts)| self.piece(&plan, outline, cuts))
                .collect(),
            // One reaches into another's bay, so no straight cut parts them: they stay one
            // rock.
            None => vec![self.piece(&plan, convex_hull(&islands.concat()), cuts)],
        }
    }

    /// The piece of this rock with `outline` (source space) that `cuts` carve out of its
    /// `plan`, without the cuts that don't matter any more.
    fn piece(&self, plan: &CrossSection, outline: Vec<Vec2>, mut cuts: Vec<Cut>) -> Self {
        let forms_an_edge = |cut: &Cut| {
            outline
                .iter()
                .filter(|&&corner| (corner - cut.point).dot(cut.normal).abs() < Self::ON_CUT)
                .count()
                >= 2
        };
        // A cut through thin air next to the piece may still keep another piece away. Never
        // of a convex rock, which no cut leaves in pieces.
        let area = |cuts: &[Cut]| carved_plan(plan, cuts).map_or(0.0, |left| left.area());
        let own_area = (plan.parts().len() > 1).then(|| area(&cuts));
        let mut index = 0;
        while index < cuts.len() {
            let cut = cuts.remove(index);
            let matters = forms_an_edge(&cut)
                || own_area.is_some_and(|own| area(&cuts) - own > Self::MATTERING_AREA);
            if matters {
                cuts.insert(index, cut);
                index += 1;
            }
        }
        Self {
            source: self.source.clone(),
            cuts,
            source_offset: self.source_offset,
            height: Self::height_for_width(polygon_width(&outline)).min(self.height),
            vertices: outline
                .into_iter()
                .map(|corner| corner - self.source_offset)
                .collect(),
        }
    }

    pub fn centroid(&self) -> Vec2 {
        polygon_centroid(&self.vertices)
    }

    pub fn area(&self) -> f32 {
        polygon_area(&self.vertices)
    }

    /// How far the outline reaches from the local origin (m).
    pub fn reach(&self) -> f32 {
        self.vertices
            .iter()
            .map(|vertex| vertex.length())
            .fold(0.0, f32::max)
    }

    /// Narrowest width of the outline (m).
    pub fn thickness(&self) -> f32 {
        polygon_width(&self.vertices)
    }
}

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct AsteroidFieldConfig {
    pub count: usize,
    pub min_radius: f32,
    pub max_radius: f32,
    /// Density (kg/m²). Ships use ~125, so even small rocks are heavier than a ship.
    pub density: f32,
    pub max_initial_speed: f32,
    pub max_initial_spin: f32,
    /// Keep this area around the origin free for spawning.
    pub spawn_clearance: f32,
    /// How far (m) what hurts ships (mines, seekers, grapplers) keeps from where ships
    /// spawn: the origin, the AI ships' spawns and where their next runs start. Beyond a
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
    ///
    /// A hit deeper in a bay than the chip is leaves none: a straight cut there would take
    /// off the bay's shoulders, metres from the hit.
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
        if (surface - local_hit).dot(outward) > depth {
            return None;
        }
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
            density: 750.0,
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
            custom_model_share: 0.1,
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Asteroid>()
        .register_type::<AsteroidShape>()
        .register_type::<AsteroidFieldConfig>()
        .init_resource::<AsteroidFieldConfig>()
        .init_resource::<AsteroidModels>()
        .init_resource::<BrokenRocks>()
        .add_observer(build_rock)
        .add_observer(keep_broken_rock)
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
                split_asteroids
                    .in_set(SimSet::Destruction)
                    .run_if(is_authoritative),
            ),
        );
}

/// The meshes of the last few rocks to despawn, for [`build_rock`] to carve their pieces from.
/// A rock is gone by the time its pieces spawn, on the server ([`split_asteroids`]) and on
/// network clients, where replication applies a tick's despawns first.
#[derive(Resource, Default)]
struct BrokenRocks(VecDeque<RockMesh>);

impl BrokenRocks {
    /// More than a big explosion breaks at once.
    const CAPACITY: usize = 16;
}

fn keep_broken_rock(
    trigger: On<Despawn<RockMesh>>,
    meshes: Query<&RockMesh>,
    mut broken: ResMut<BrokenRocks>,
) {
    let Ok(mesh) = meshes.get(trigger.entity) else {
        return;
    };
    if broken.0.len() == BrokenRocks::CAPACITY {
        broken.0.pop_front();
    }
    broken.0.push_back(mesh.clone());
}

/// Builds an asteroid's mesh from its shape, and its slices from the mesh: the
/// cross-section is its collider (Avian recomputes the mass from it) and blocks light and
/// sight, the part above the plane casts its star shadow (PLAN §7.4). Rebuilt whenever the
/// shape changes (chips), carving only the new cuts; a new piece of a rock starts from that
/// rock's mesh. An observer rather than part of
/// [`asteroid_bundle`], so replicated asteroids on network clients get it too.
///
/// A rock whose mesh can't be built (an unknown model, or cuts that leave nothing by
/// rounding) is a prism over its outline instead, as is the section of one whose mesh
/// misses the plane.
fn build_rock(
    trigger: On<Insert<AsteroidShape>>,
    rocks: Query<(&AsteroidShape, Option<&RockMesh>)>,
    meshes: Query<&RockMesh>,
    broken: Res<BrokenRocks>,
    models: Res<AsteroidModels>,
    mut commands: Commands,
) {
    let Ok((shape, own_mesh)) = rocks.get(trigger.entity) else {
        return;
    };
    // Of the rocks a new piece lies in, the one with the most cuts leaves the fewest to make.
    let previous = own_mesh.or_else(|| {
        meshes
            .iter()
            .chain(&broken.0)
            .filter(|mesh| mesh.contains(shape))
            .max_by_key(|mesh| mesh.cut_count())
    });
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
    substance_config: Res<SubstanceConfig>,
    drill_config: Res<DrillConfig>,
    gas_config: Res<GasConfig>,
    footprint: Res<MegastructureFootprint>,
    zones: Query<&ExtractionZone>,
) {
    let model_ids: Vec<AsteroidModelId> = models.ids().collect();
    // Where each rock is and its radius, which doesn't tell its family: what deposits go by.
    let mut placed: Vec<(Vec2, f32)> = Vec::new();
    let mut rocks: Vec<(AsteroidShape, Vec2, Vec2, f32)> = Vec::new();
    let mut attempts = 0;

    // The motherlodes come first, while there is room for rocks as big as those.
    let motherlodes = rng
        .random_range(substance_config.motherlodes.clone())
        .min(field.count);
    while placed.len() < field.count && attempts < field.count * 50 {
        attempts += 1;
        // Bias towards smaller asteroids: lots of small, few big.
        let t: f32 = rng.random_range(0.0..1.0);
        let is_motherlode = placed.len() < motherlodes;
        let radius = if is_motherlode {
            rng.random_range(substance_config.motherlode_radius.clone())
        } else {
            field.min_radius + (field.max_radius - field.min_radius) * t * t
        };
        let shape = if !model_ids.is_empty()
            && rng.random_bool(field.custom_model_share.clamp(0.0, 1.0).into())
        {
            let id = model_ids[rng.random_range(0..model_ids.len())];
            let model = models.get(id).expect("id comes from the registry");
            AsteroidShape::model(id, model, radius)
        } else {
            AsteroidShape::procedural(RockFamily::draw(&mut *rng), rng.random(), radius)
        };
        let reach = shape.reach();
        let pos = arena.random_point(ArenaPart::Field, reach, &mut rng);

        if pos.length() < field.spawn_clearance + reach
            || !footprint.is_clear(pos, reach + 2.0)
            || !clear_of_zones(zones.iter(), pos, reach + 2.0)
        {
            continue;
        }
        let depth = arena.distance_to_edge(ArenaPart::Field, pos);
        if is_motherlode && depth > substance_config.max_depth(substance_config.motherlode_kind) {
            continue;
        }
        if rocks
            .iter()
            .any(|(other, p, ..)| p.distance(pos) < other.reach() + reach + 1.0)
        {
            continue;
        }
        placed.push((pos, radius));
        let velocity = Vec2::from_angle(rng.random_range(0.0..TAU))
            * rng.random_range(0.0..field.max_initial_speed);
        let spin = rng.random_range(-field.max_initial_spin..field.max_initial_spin);
        rocks.push((shape, pos, velocity, spin));
    }

    // A few more rocks hold substances, the rarer kinds further out.
    let mut deposits: Vec<Option<SubstanceDeposit>> = vec![None; rocks.len()];
    let motherlodes = motherlodes.min(rocks.len());
    for deposit in &mut deposits[..motherlodes] {
        let drills = rng.random_range(substance_config.drills_fed_by_motherlode.clone());
        let kind = substance_config.motherlode_kind;
        *deposit = Some(SubstanceDeposit::feeding(kind, drills, &drill_config));
    }
    let others = &placed[motherlodes..];
    let showing = choose_deposit_rocks(&mut rng, others, &arena, &substance_config, &[], |kind| {
        substance_config.deposits(kind)
    });
    for &(index, kind) in &showing {
        let drills = rng.random_range(substance_config.drills_fed.clone());
        let deposit = SubstanceDeposit::feeding(kind, drills, &drill_config);
        deposits[motherlodes + index] = Some(deposit);
    }
    // And a few rich ones look bare.
    let mut veins: Vec<Option<HiddenVein>> = vec![None; rocks.len()];
    let taken: Vec<usize> = showing.iter().map(|&(index, _)| index).collect();
    let hiding = choose_deposit_rocks(
        &mut rng,
        others,
        &arena,
        &substance_config,
        &taken,
        |kind| substance_config.hidden_veins(kind),
    );
    for (index, kind) in hiding {
        let drills = rng.random_range(substance_config.drills_fed_by_hidden_vein.clone());
        let deposit = SubstanceDeposit::feeding(kind, drills, &drill_config);
        veins[motherlodes + index] = Some(HiddenVein(deposit));
    }
    // Others hold gas. They look bare too, and are as big, but lie anywhere.
    let mut pockets: Vec<Option<GasPocket>> = vec![None; rocks.len()];
    let bare = (motherlodes..rocks.len())
        .filter(|&index| {
            placed[index].1 >= substance_config.min_deposit_radius
                && deposits[index].is_none()
                && veins[index].is_none()
        })
        .collect();
    for (index, pocket) in choose_gas_rocks(&mut rng, bare, &gas_config) {
        pockets[index] = Some(pocket);
    }
    for ((((shape, pos, velocity, spin), deposit), vein), pocket) in
        rocks.into_iter().zip(deposits).zip(veins).zip(pockets)
    {
        let mut rock = commands.spawn((
            asteroid_bundle(shape, &field, pos, 0.0),
            LinearVelocity(velocity),
            AngularVelocity(spin),
        ));
        if let Some(deposit) = deposit {
            rock.insert(deposit);
        }
        if let Some(vein) = vein {
            rock.insert(vein);
        }
        if let Some(pocket) = pocket {
            rock.insert(pocket);
        }
    }
}

/// Share of the shot's direction along the surface that a chip takes along, on top of
/// flying off along the surface normal.
const CHIP_SHOT_SHARE: f32 = 0.5;

/// Every hit on an asteroid that survives it cuts a chip off at the impact point (see
/// [`AsteroidFieldConfig::chip_line`]). The rock keeps its frame and its health per
/// area. Of a deposit the chip takes its share of the richness by area. A chip big enough to be
/// a fragment flies off with it as a small asteroid; anything smaller is dust, which spills a
/// few substances ([`SubstanceConfig::blasted_secs`]). A chip big enough to fly off lays a
/// [`HiddenVein`] bare; dust off one gives nothing away.
///
/// Hits that would leave too little of the rock don't chip; it breaks once its health is
/// gone (see [`split_asteroids`]).
pub(crate) fn chip_asteroids(
    mut commands: Commands,
    mut hits: MessageReader<Damage>,
    mut rng: ResMut<SimRng>,
    config: Res<AsteroidFieldConfig>,
    substance_config: Res<SubstanceConfig>,
    pickup_config: Res<PickupConfig>,
    models: Res<AsteroidModels>,
    mut asteroids: Query<
        (
            &AsteroidShape,
            Option<&mut SubstanceDeposit>,
            Option<&mut HiddenVein>,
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
        let Ok((shape, mut deposit, mut vein, mut health, position, rotation, lin_vel, ang_vel)) =
            asteroids.get_mut(hit.target)
        else {
            continue;
        };
        if health.current <= 0.0 {
            continue; // destroyed: it splits
        }
        let shape = chipped.get(&hit.target).unwrap_or(shape).clone();
        let local_hit = rotation.inverse() * (hit.point - position.0);
        let Some((cut_point, cut_normal)) = config.chip_line(&shape, local_hit, hit.past_shield())
        else {
            continue;
        };
        let Some(Chipped { rest, chips }) = shape.chip(&models, cut_point, cut_normal) else {
            continue;
        };
        if !config.is_fragment(&rest) {
            continue;
        }

        let area = shape.area().max(1e-6);
        health.max = (rest.area() * config.health_per_area).max(1.0);
        health.current *= rest.area() / area;

        let cut_open = chips.iter().any(|chip| config.is_fragment(&chip.shape));
        let shows = vein.is_none() || cut_open;
        let normal = *rotation * -cut_normal;
        let shot = hit.direction.normalize_or_zero();
        let along_surface = shot - normal * shot.dot(normal);
        let mut area_left = area;
        for RockPiece {
            shape: chip,
            centroid: chip_centroid,
        } in chips
        {
            // Of what the pieces before it left.
            let share = (chip.area() / area_left).min(1.0);
            area_left = (area_left - chip.area()).max(1e-6);
            let chip_deposit = match (&mut deposit, &mut vein) {
                (Some(deposit), _) => Some(deposit.split_off(share)),
                (None, Some(vein)) => Some(vein.0.split_off(share)),
                (None, None) => None,
            };
            let offset = *rotation * (chip_centroid - shape.centroid());
            let surface_velocity = lin_vel.0 + ang_vel.0 * offset.perp();
            let chip_velocity =
                surface_velocity + (normal + along_surface * CHIP_SHOT_SHARE) * config.chip_speed;

            // A chip too small to be a fragment is dust.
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
            } else if let Some(chip_deposit) = chip_deposit.filter(|_| shows) {
                let substances = chip_deposit.blasted(&mut rng, &substance_config);
                spawn_substance_pickups(
                    &mut commands,
                    &mut rng,
                    &pickup_config,
                    &substance_config,
                    Spill {
                        substances,
                        origin: hit.point + normal * (pickup_config.radius + 0.3),
                        velocity: surface_velocity,
                        direction: normal,
                    },
                );
            }
        }
        if let Some(vein) = vein
            && cut_open
        {
            vein.open(&mut commands.entity(hit.target));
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
/// (including the velocity from its spin). Of a deposit, the richness that wasn't
/// blasted out is shared between the pieces by area; the shares of those that turn to dust
/// are lost.
pub(crate) fn split_asteroids(
    mut commands: Commands,
    mut destroyed: MessageReader<Destroyed>,
    config: Res<AsteroidFieldConfig>,
    substance_config: Res<SubstanceConfig>,
    models: Res<AsteroidModels>,
    asteroids: Query<
        (
            &AsteroidShape,
            RockContents,
            &Position,
            &Rotation,
            &LinearVelocity,
            &AngularVelocity,
        ),
        With<Asteroid>,
    >,
) {
    for event in destroyed.read() {
        let models = &*models;
        let Ok((shape, contents, position, rotation, lin_vel, ang_vel)) =
            asteroids.get(event.entity)
        else {
            continue;
        };
        let parent_area = shape.area().max(1e-6);
        let kept_deposit = contents
            .deposit()
            .map(|deposit| deposit.broken(&substance_config).kept);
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
                .flat_map(|(along, across)| {
                    let halves = shape.cut(models, centroid, local_dir * along);
                    halves.into_iter().flat_map(move |half| {
                        let line = centroid - half.centroid;
                        half.shape
                            .cut(models, line, local_normal * across)
                            .into_iter()
                            .map(move |quarter| (quarter.shape, half.centroid + quarter.centroid))
                    })
                })
                .map(|(quarter, piece_centroid)| {
                    let push = (piece_centroid - centroid).normalize_or_zero() * config.chip_speed;
                    (quarter, piece_centroid, push)
                })
                .collect()
        } else {
            // Cut line along the shot direction, through a point between the hit and the centroid.
            let local_point = local_hit.lerp(centroid, config.split_centroid_pull.clamp(0.0, 1.0));
            [1.0, -1.0]
                .into_iter()
                .flat_map(|side| {
                    let push = local_normal * side * config.split_separation_speed;
                    shape
                        .cut(models, local_point, local_normal * side)
                        .into_iter()
                        .map(move |piece| (piece.shape, piece.centroid, push))
                })
                .collect()
        };

        for (piece, piece_centroid, push) in pieces {
            if !config.is_fragment(&piece) {
                continue; // dust
            }
            let piece_deposit = kept_deposit.map(|kept| kept.piece(piece.area() / parent_area));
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
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn biggest(shape: &AsteroidShape, point: Vec2, normal: Vec2) -> AsteroidShape {
        let models = AsteroidModels::default();
        shape.cut(&models, point, normal).swap_remove(0).shape
    }

    fn section(shape: &AsteroidShape) -> CrossSection {
        RockMesh::new(shape, &AsteroidModels::default(), None)
            .and_then(|mesh| mesh.cross_section())
            .expect("a rock on the plane")
    }

    /// Whether the rock hangs together, but for crumbs where its mesh rounds its outline.
    fn is_in_one_piece(shape: &AsteroidShape) -> bool {
        let islands = section(shape).island_hulls();
        let crumbs: f32 = islands[1..].iter().map(|crumb| polygon_area(crumb)).sum();
        crumbs < 0.01 * shape.area()
    }

    /// The client rebuilds fragment meshes from the source and the cuts, so a fragment's
    /// outline must equal the source outline clipped by its cuts, shifted into local space.
    #[test]
    fn fragment_outline_matches_source_clipped_by_cuts() {
        let source = AsteroidShape::procedural(RockFamily::Boulder, 42, 5.0);
        let first = biggest(&source, Vec2::new(0.5, 0.2), Vec2::new(1.0, 0.3));
        let second = biggest(&first, Vec2::new(-0.4, 0.8), Vec2::new(-0.2, 1.0));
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
        let rock = AsteroidShape::procedural(RockFamily::Boulder, 42, 8.0);
        let edge = rock.vertices.iter().map(|v| v.x).fold(f32::MIN, f32::max);
        let sliver = biggest(&rock, Vec2::new(edge - 0.8, 0.0), Vec2::X);
        let chipped = biggest(&rock, Vec2::new(edge - 0.8, 0.0), -Vec2::X);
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

        // The mesh is squashed to that height, and the shadow is as long as the mesh is high.
        let mesh = |shape| RockMesh::new(shape, &AsteroidModels::default(), None).unwrap();
        let sliver_mesh = mesh(&sliver);
        let tops = sliver_mesh.vertices().iter().map(|vertex| vertex.z);
        let top = tops.fold(f32::MIN, f32::max);
        assert!(
            top <= sliver.height * 0.5 * 1.3,
            "top {top} for height {}",
            sliver.height
        );
        let shadow_top = |mesh: &RockMesh| mesh.shadow_caster().top();
        assert!(shadow_top(&sliver_mesh) < shadow_top(&mesh(&rock)) * 0.25);

        let sliver_of_sliver = biggest(&sliver, Vec2::ZERO, Vec2::Y);
        assert!(
            sliver_of_sliver.height <= sliver.height,
            "never taller than the parent"
        );
    }

    /// A cut right across a bay, below its bottom's level, leaves its two shoulders: two
    /// pieces, each with its own outline and mesh, not one with a gap.
    #[test]
    fn a_cut_across_a_bay_leaves_two_pieces() {
        let models = AsteroidModels::default();
        for seed in 0..10 {
            let rock = AsteroidShape::procedural(RockFamily::Bitten, seed, 6.0);
            let section = section(&rock);
            // Where the bay is: the outline's point farthest from the rock.
            let (mouth, outward) = (0..rock.vertices.len())
                .map(|index| {
                    let next = rock.vertices[(index + 1) % rock.vertices.len()];
                    let edge = next - rock.vertices[index];
                    let middle = rock.vertices[index].midpoint(next);
                    (middle, -edge.perp().normalize())
                })
                .max_by(|a, b| section.distance(a.0).total_cmp(&section.distance(b.0)))
                .unwrap();
            let depth = section.distance(mouth);
            assert!(depth > 1.0, "seed {seed}: a bay {depth} m deep");
            let shoulders = rock.cut(&models, mouth - outward * depth * 0.5, outward);
            assert_eq!(shoulders.len(), 2, "seed {seed}");
            for shoulder in &shoulders {
                let area = self::section(&shoulder.shape).area();
                assert!(area > 0.8 * shoulder.shape.area(), "seed {seed}: no gap");
                assert!(is_in_one_piece(&shoulder.shape), "seed {seed}");
            }
        }
    }

    /// Cutting any family any way loses no rock and leaves only pieces that hang together,
    /// with outlines that span them and meshes of their own.
    #[test]
    fn cuts_of_every_family_keep_all_the_rock_in_whole_pieces() {
        let models = AsteroidModels::default();
        for family in RockFamily::ALL {
            for seed in 0..4 {
                let rock = AsteroidShape::procedural(family, seed, 5.0);
                let mut pieces = vec![rock.clone()];
                for turn in 0..3 {
                    let normal = Vec2::from_angle(seed as f32 + turn as f32 * 2.1);
                    pieces = pieces
                        .iter()
                        .flat_map(|piece| {
                            let mut halves = piece.cut(&models, Vec2::ZERO, normal);
                            halves.extend(piece.cut(&models, Vec2::ZERO, -normal));
                            halves
                        })
                        .map(|piece| piece.shape)
                        .collect();
                }
                let mut area = 0.0;
                for piece in &pieces {
                    let section = section(piece);
                    area += section.area();
                    if piece.area() < 0.5 {
                        continue;
                    }
                    assert!(is_in_one_piece(piece), "{family:?} {seed}");
                    let hull = convex_hull(&section.parts().concat());
                    assert!(
                        (polygon_area(&hull) - piece.area()).abs() < 0.05 * piece.area() + 0.2,
                        "{family:?} {seed}: outline {} around {}",
                        piece.area(),
                        polygon_area(&hull)
                    );
                }
                let whole = self::section(&rock).area();
                assert!(
                    (area - whole).abs() < 0.01 * whole,
                    "{family:?} {seed}: {area} of {whole}"
                );
            }
        }
    }

    /// A hit on the bottom of a bay leaves the shoulders alone.
    #[test]
    fn a_hit_deep_in_a_bay_takes_no_chip() {
        let config = AsteroidFieldConfig::default();
        let rock = AsteroidShape::procedural(RockFamily::Bitten, 3, 8.0);
        let deepest = section(&rock)
            .surface()
            .iter()
            .map(|edge| edge[0])
            .max_by(|&a, &b| {
                let depth = |point| crate::geometry::polygon_distance(&rock.vertices, point);
                depth(a).total_cmp(&depth(b))
            })
            .unwrap();
        assert!(config.chip_line(&rock, deepest, 10.0).is_none());
        assert!(config.chip_line(&rock, rock.vertices[0], 10.0).is_some());
    }

    /// The families take the same share of the field: about the same area at a radius.
    #[test]
    fn families_are_about_as_big_as_each_other() {
        let mean_area = |family| {
            let area = |seed| section(&AsteroidShape::procedural(family, seed, 5.0)).area();
            (0..40).map(area).sum::<f32>() / 40.0
        };
        let boulder = mean_area(RockFamily::Boulder);
        for family in RockFamily::ALL {
            let share = mean_area(family) / boulder;
            assert!((0.75..1.15).contains(&share), "{family:?}: {share}");
        }
    }
}
