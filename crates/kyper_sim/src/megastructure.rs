//! The megastructure (PLAN §6.8): a huge wrecked spar lying across the middle of the arena,
//! static, mostly below the plane. It breaks through the plane along a broken ridge of
//! girders, ribs and torn plates, so where it crosses the plane it is a long wall of cover
//! with gaps to slip through, and its parts below the plane only show its size.
//!
//! It is made of segments, each a static solid body of a few boxes ([`Slab`]s), and plays
//! by the rules every solid body does (PLAN §7.4): its cross-section blocks ships, sight and
//! lights, the part above the plane casts a star shadow, and what lies below the plane
//! blocks nothing. It is low where it crosses the plane, like the rocks, so it never hangs
//! over a ship.
//!
//! The authoritative instance lays it out from the match seed, on an RNG of its own (so
//! the rest of the world is laid out as before), before anything else is placed, and the
//! rest keeps clear of it ([`MegastructureFootprint`]). The segments are replicated with
//! their slabs; each side builds the mesh and its slices from them.

use std::f32::consts::PI;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::match_loop::{MatchState, RunningMatch};
use crate::slice::{CrossSection, ShadowCaster};

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<MegastructureSegment>()
        .register_type::<MegastructureConfig>()
        .init_resource::<MegastructureConfig>()
        .init_resource::<MegastructureFootprint>()
        .add_observer(build_segment);
}

/// Which megastructure a match has (F2; the next match takes it).
#[derive(Resource, Reflect, Debug, Clone, Default)]
#[reflect(Resource)]
pub struct MegastructureConfig {
    pub layout: MegastructureLayout,
}

#[derive(Reflect, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum MegastructureLayout {
    /// None: open space and rocks only.
    Absent,
    /// A broken spar across the middle, mostly below the plane.
    #[default]
    WreckedSpar,
}

/// One box of a megastructure segment, in the segment's frame (x along the spar, y across
/// it, z up).
#[derive(Reflect, Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
pub struct Slab {
    pub center: Vec3,
    pub half_size: Vec3,
    pub rotation: Quat,
    pub kind: SlabKind,
}

/// What a slab is part of, for its looks.
#[derive(Reflect, Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlabKind {
    /// The spar's main girder, whose top is the ridge in the plane.
    Girder,
    /// The wider hull under the girder, all below the plane.
    Keel,
    /// A frame across the girder, a little higher than it.
    Rib,
    /// A plate torn loose where the spar broke.
    Shard,
    /// A beam along the girder's side, below the plane.
    Stringer,
}

/// A piece of the wrecked spar: a static solid body made of [`Slab`]s.
#[derive(Component, Reflect, Serialize, Deserialize, Debug, Clone, PartialEq)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct MegastructureSegment {
    pub slabs: Vec<Slab>,
}

impl MegastructureSegment {
    /// The closed, outward-facing triangle mesh of the slabs (eight corners each), in the
    /// segment's frame.
    pub fn mesh(&self) -> (Vec<Vec3>, Vec<[u32; 3]>) {
        let mut vertices = Vec::with_capacity(self.slabs.len() * 8);
        let mut triangles = Vec::with_capacity(self.slabs.len() * 12);
        for slab in &self.slabs {
            let base = vertices.len() as u32;
            vertices.extend(slab.corners());
            triangles.extend(
                BOX_TRIANGLES
                    .iter()
                    .map(|triangle| triangle.map(|corner| base + corner)),
            );
        }
        (vertices, triangles)
    }

    /// Where the segment crosses the plane, in its frame.
    pub fn cross_section(&self) -> Option<CrossSection> {
        let (vertices, triangles) = self.mesh();
        CrossSection::of_mesh(&vertices, &triangles)
    }
}

impl Slab {
    /// Corner `i` has bit 0 for +x, bit 1 for +y, bit 2 for +z.
    pub fn corners(&self) -> [Vec3; 8] {
        std::array::from_fn(|index| {
            let sign = |bit: usize| if index & (1 << bit) != 0 { 1.0 } else { -1.0 };
            let local = self.half_size * Vec3::new(sign(0), sign(1), sign(2));
            self.center + self.rotation * local
        })
    }
}

/// A box's faces as triangles of its corners (`Slab::corners`), counter-clockwise seen
/// from outside.
pub const BOX_TRIANGLES: [[u32; 3]; 12] = [
    // -x, +x
    [0, 4, 6],
    [0, 6, 2],
    [1, 3, 7],
    [1, 7, 5],
    // -y, +y
    [0, 1, 5],
    [0, 5, 4],
    [2, 6, 7],
    [2, 7, 3],
    // -z, +z
    [0, 2, 3],
    [0, 3, 1],
    [4, 5, 7],
    [4, 7, 6],
];

/// A segment's mesh, slices and static body, built wherever its slabs are inserted (on the
/// server and on every client).
fn build_segment(
    insert: On<Insert<MegastructureSegment>>,
    segments: Query<&MegastructureSegment>,
    mut commands: Commands,
) {
    let Ok(segment) = segments.get(insert.entity) else {
        return;
    };
    let (vertices, triangles) = segment.mesh();
    let caster = ShadowCaster::of_mesh(&vertices, &triangles);
    let mut body = commands.entity(insert.entity);
    body.insert((RigidBody::Static, caster));
    // A segment sunk below the plane blocks nothing.
    match CrossSection::of_mesh(&vertices, &triangles) {
        Some(section) => {
            if let Some(collider) = section.collider() {
                body.insert(collider);
            }
            body.insert(section);
        }
        None => {
            body.remove::<(CrossSection, Collider)>();
        }
    }
}

/// Where the megastructure crosses the plane, in world space, for the placement of
/// everything else when a match starts. Only the authoritative instance fills it.
#[derive(Resource, Debug, Default, Clone)]
pub struct MegastructureFootprint {
    /// Counter-clockwise convex polygons.
    parts: Vec<Vec<Vec2>>,
}

impl MegastructureFootprint {
    /// Whether a circle at `point` of `radius` keeps clear of it.
    pub fn is_clear(&self, point: Vec2, radius: f32) -> bool {
        self.parts
            .iter()
            .all(|part| distance_to_convex(part, point) > radius)
    }
}

/// Distance from `point` to a counter-clockwise convex polygon (0 inside).
fn distance_to_convex(part: &[Vec2], point: Vec2) -> f32 {
    let edges = || (0..part.len()).map(|index| (part[index], part[(index + 1) % part.len()]));
    let inside = edges().all(|(a, b)| (b - a).perp_dot(point - a) >= 0.0);
    if inside {
        return 0.0;
    }
    edges()
        .map(|(a, b)| {
            let edge = b - a;
            let along = ((point - a).dot(edge) / edge.length_squared().max(1e-6)).clamp(0.0, 1.0);
            point.distance(a + edge * along)
        })
        .fold(f32::INFINITY, f32::min)
}

/// How the spar is laid out (m).
mod layout {
    /// The spar runs this far along its line on either side of its middle, past the
    /// arena's edge, so it never seems to end.
    pub const HALF_LENGTH: f32 = 300.0;
    /// Its line passes this far from the arena's centre, clear of the spawns.
    pub const OFFSET: std::ops::Range<f32> = 32.0..44.0;
    /// Height of the ridge's top above the plane, where the spar is whole.
    pub const RIDGE: f32 = 3.2;
    /// One end lies this deep and rises to the plane over `RISE`.
    pub const DEEP_END: f32 = -45.0;
    pub const RISE: f32 = 150.0;
    /// Past this far along, the far end has broken off and sinks this much per metre.
    pub const BREAK: f32 = 110.0;
    pub const SINK_PER_METRE: f32 = 0.09;
    pub const SEGMENT_LENGTH: std::ops::Range<f32> = 36.0..68.0;
    pub const GAP: std::ops::Range<f32> = 7.0..17.0;
    pub const GIRDER_WIDTH: std::ops::Range<f32> = 15.0..20.0;
    pub const GIRDER_DEPTH: f32 = 24.0;
    pub const KEEL_DEPTH: f32 = 18.0;
    /// The keel sticks out this far on either side of the girder.
    pub const KEEL_FLARE: f32 = 6.0;
    pub const RIB_SPACING: f32 = 9.0;
    /// How much higher than the girder its ribs reach, and how far past its sides.
    pub const RIB_RISE: f32 = 1.1;
    pub const RIB_FLARE: f32 = 1.6;
    pub const RIB_THICKNESS: f32 = 1.2;
    /// Share of ribs torn off.
    pub const MISSING_RIBS: f64 = 0.25;
    /// Depths below the ridge of the beams along the girder's sides, which stick out this
    /// far: low enough that they never reach the plane.
    pub const STRINGER_DEPTHS: [f32; 2] = [7.0, 15.0];
    pub const STRINGER_SIZE: f32 = 1.4;
}

/// The ridge's height along the spar (`along` from its middle), before a segment's own
/// sag.
fn ridge_height(along: f32) -> f32 {
    use layout::*;
    let start = -HALF_LENGTH;
    let risen = ((along - start) / RISE).clamp(0.0, 1.0);
    let rise = risen * risen * (3.0 - 2.0 * risen);
    let whole = DEEP_END + (RIDGE - DEEP_END) * rise;
    whole - (along - BREAK).max(0.0) * SINK_PER_METRE
}

/// Lays the spar out across the arena from the match seed. Authoritative; runs when a match
/// starts, before anything else is placed.
pub(crate) fn place_megastructure(
    running: Res<RunningMatch>,
    config: Res<MegastructureConfig>,
    mut commands: Commands,
) {
    match config.layout {
        MegastructureLayout::Absent => {
            commands.insert_resource(MegastructureFootprint::default());
            return;
        }
        MegastructureLayout::WreckedSpar => {}
    }
    // An RNG of its own, so the rest of the world comes out as without it.
    let mut rng = ChaCha8Rng::seed_from_u64(running.seed ^ 0x5ba5_7ac0_de5e_ed01);
    let direction = Vec2::from_angle(rng.random_range(0.0..PI));
    let side = if rng.random_bool(0.5) { 1.0 } else { -1.0 };
    let middle = direction.perp() * side * rng.random_range(layout::OFFSET);
    // One segment in the whole stretch has sunk, a gap ships can fly over.
    let sunk_at = rng.random_range(-40.0..layout::BREAK - 20.0);
    info!(
        "megastructure along {:.0}° through {middle:.0}, sunk around {sunk_at:.0} m along",
        direction.to_angle().to_degrees()
    );
    let mut footprint = MegastructureFootprint::default();
    let mut along = -layout::HALF_LENGTH;
    while along < layout::HALF_LENGTH {
        let length = rng.random_range(layout::SEGMENT_LENGTH);
        let centre_along = along + length / 2.0;
        let sag = if (centre_along - sunk_at).abs() < length / 2.0 {
            rng.random_range(5.0..7.0)
        } else {
            rng.random_range(0.0..1.2)
        };
        let top = ridge_height(centre_along) - sag;
        let slope = (ridge_height(along + length) - ridge_height(along)) / length;
        let segment = segment_slabs(&mut rng, length, top, slope);
        let yaw = direction.to_angle() + rng.random_range(-0.05..0.05);
        let position = middle + direction * centre_along;
        if let Some(section) = segment.cross_section() {
            let rotation = Rot2::radians(yaw);
            footprint.parts.extend(section.parts().iter().map(|part| {
                part.iter()
                    .map(|&point| position + rotation * point)
                    .collect()
            }));
        }
        commands.spawn((
            Name::new("MegastructureSegment"),
            segment,
            Position(position),
            Rotation::radians(yaw),
            Transform::from_translation(position.extend(0.0))
                .with_rotation(Quat::from_rotation_z(yaw)),
        ));
        along += length + rng.random_range(layout::GAP);
    }
    commands.insert_resource(footprint);
}

/// The slabs of a segment `length` long, its ridge at `top`, tilted along `slope`.
fn segment_slabs(rng: &mut ChaCha8Rng, length: f32, top: f32, slope: f32) -> MegastructureSegment {
    use layout::*;
    let width = rng.random_range(GIRDER_WIDTH);
    let tilt = Quat::from_rotation_y(-slope.atan() + rng.random_range(-0.02..0.02))
        * Quat::from_rotation_x(rng.random_range(-0.04..0.04));
    // A point at height `z` over the segment's middle, tilted with it.
    let at = |x: f32, y: f32, z: f32| tilt * Vec3::new(x, y, z);
    let mut slabs = vec![
        Slab {
            center: at(0.0, 0.0, top - GIRDER_DEPTH / 2.0),
            half_size: Vec3::new(length / 2.0, width / 2.0, GIRDER_DEPTH / 2.0),
            rotation: tilt,
            kind: SlabKind::Girder,
        },
        Slab {
            center: at(0.0, 0.0, top - GIRDER_DEPTH - KEEL_DEPTH / 2.0),
            half_size: Vec3::new(length * 0.45, width / 2.0 + KEEL_FLARE, KEEL_DEPTH / 2.0),
            rotation: tilt,
            kind: SlabKind::Keel,
        },
    ];
    for depth in STRINGER_DEPTHS {
        for side in [-1.0, 1.0] {
            slabs.push(Slab {
                center: at(0.0, side * (width / 2.0 + STRINGER_SIZE / 2.0), top - depth),
                half_size: Vec3::new(length * 0.48, STRINGER_SIZE / 2.0, STRINGER_SIZE / 2.0),
                rotation: tilt,
                kind: SlabKind::Stringer,
            });
        }
    }
    let ribs = (length / RIB_SPACING).floor() as i32;
    for index in 0..ribs {
        if rng.random_bool(MISSING_RIBS) {
            continue;
        }
        let x = (index as f32 + 0.5) * length / ribs as f32 - length / 2.0;
        let height = GIRDER_DEPTH + RIB_RISE;
        slabs.push(Slab {
            center: at(x, 0.0, top + RIB_RISE - height / 2.0),
            half_size: Vec3::new(RIB_THICKNESS / 2.0, width / 2.0 + RIB_FLARE, height / 2.0),
            rotation: tilt,
            kind: SlabKind::Rib,
        });
    }
    // Torn plates at both broken ends.
    for end in [-1.0, 1.0] {
        for _ in 0..rng.random_range(2..=4) {
            let plate_length = rng.random_range(4.0..9.0);
            let x = end * (length / 2.0 + rng.random_range(-1.0..3.0));
            let y = rng.random_range(-width / 2.0..width / 2.0);
            let plate_top = top + rng.random_range(-1.5..1.6);
            let height = GIRDER_DEPTH * 0.8;
            let turn = Quat::from_rotation_z(rng.random_range(-0.7..0.7))
                * Quat::from_rotation_x(rng.random_range(-0.1..0.1));
            slabs.push(Slab {
                center: at(x, y, plate_top - height / 2.0),
                half_size: Vec3::new(plate_length / 2.0, rng.random_range(0.6..1.4), height / 2.0),
                rotation: tilt * turn,
                kind: SlabKind::Shard,
            });
        }
    }
    MegastructureSegment { slabs }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slab(center: Vec3, half_size: Vec3) -> Slab {
        Slab {
            center,
            half_size,
            rotation: Quat::IDENTITY,
            kind: SlabKind::Girder,
        }
    }

    #[test]
    fn a_slab_through_the_plane_has_its_footprint_as_section() {
        let segment = MegastructureSegment {
            slabs: vec![slab(Vec3::new(0.0, 0.0, -5.0), Vec3::new(10.0, 4.0, 8.0))],
        };
        let section = segment.cross_section().expect("crosses the plane");
        assert!((section.area() - 20.0 * 8.0).abs() < 1e-3);
        assert!(section.contains(Vec2::new(9.0, 3.0)));
        assert!(!section.contains(Vec2::new(11.0, 0.0)));
    }

    #[test]
    fn a_slab_below_the_plane_has_no_section_and_casts_nothing() {
        let segment = MegastructureSegment {
            slabs: vec![slab(Vec3::new(0.0, 0.0, -20.0), Vec3::new(10.0, 4.0, 8.0))],
        };
        assert!(segment.cross_section().is_none());
    }

    #[test]
    fn footprint_keeps_circles_clear() {
        let footprint = MegastructureFootprint {
            parts: vec![vec![
                Vec2::new(0.0, 0.0),
                Vec2::new(10.0, 0.0),
                Vec2::new(10.0, 10.0),
                Vec2::new(0.0, 10.0),
            ]],
        };
        assert!(!footprint.is_clear(Vec2::new(5.0, 5.0), 1.0));
        assert!(!footprint.is_clear(Vec2::new(12.0, 5.0), 3.0));
        assert!(footprint.is_clear(Vec2::new(12.0, 5.0), 1.0));
    }

    #[test]
    fn the_spar_crosses_the_plane_and_sinks_at_its_ends() {
        assert!(ridge_height(0.0) > 2.0);
        assert!(ridge_height(-layout::HALF_LENGTH) < -30.0);
        assert!(ridge_height(layout::HALF_LENGTH) < 0.0);
    }
}
