//! The megastructure (PLAN §6.8): a huge wrecked spar lying across the middle of the arena,
//! static, mostly below the plane. It breaks through the plane along a broken ridge, a deck
//! of girders and ribs, so where it crosses the plane it is a long wall of cover with
//! openings: gaps between its segments, segments sunk below the plane to fly over, and
//! arches to fly under. Below the plane it is an open truss that only shows its size.
//!
//! It is made of segments, each a static solid body of a few boxes ([`Slab`]s), and plays
//! by the rules every solid body does (PLAN §7.4): its cross-section blocks ships, sight and
//! lights, the part above the plane casts a star shadow, and what lies below the plane
//! blocks nothing. An arch's span lies wholly above the plane: it blocks nothing but casts
//! its shadow (the client draws it cut away around what the view sees under it).
//!
//! It is never unclear what is in the plane: a segment that crosses it rises at least
//! 3.6 m above it all along its top, one that doesn't lies at least 5.5 m below it.
//!
//! The authoritative instance lays it out from the match seed, on an RNG of its own (so
//! the rest of the world is laid out as before), before anything else is placed, and the
//! rest keeps clear of it ([`MegastructureFootprint`]). The segments are replicated with
//! their slabs; each side builds the mesh and its slices from them.

use std::f32::consts::PI;
use std::ops::Range;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::{RngExt, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, ArenaPart};
use crate::match_loop::{MatchState, RunningMatch};
use crate::slice::{CrossSection, ShadowCaster};

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<MegastructureSegment>()
        .register_type::<MegastructureConfig>()
        .init_resource::<MegastructureConfig>()
        .init_resource::<MegastructureFootprint>()
        .init_resource::<MegastructureOpenings>()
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
    /// The spar's main girder: a deck whose top is the ridge, reaching a little below the
    /// plane, jagged where it broke.
    Girder,
    /// A frame across the girder, a little higher than it.
    Rib,
    /// A plate torn loose where the spar broke: bent up on the girder's top, or hanging
    /// into the depth.
    Shard,
    /// The open truss under the girder, all below the plane: chords, posts, diagonals.
    Truss,
    /// The wider hull far below, under the truss.
    Keel,
    /// The span of an arch, over the plane.
    ArchSpan,
    /// A leg an arch's span stands on, on a pier of the girder.
    ArchLeg,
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

/// Where the megastructure crosses the plane or hangs over it, in world space, for the
/// placement of everything else when a match starts: nothing is placed in it, or under an
/// arch. Only the authoritative instance fills it.
#[derive(Resource, Debug, Default, Clone)]
pub struct MegastructureFootprint {
    /// Counter-clockwise convex polygons.
    parts: Vec<Vec<Vec2>>,
}

impl MegastructureFootprint {
    /// Of the segments `placed`: their cross-sections and arches.
    fn of(placed: &[PlacedSegment]) -> Self {
        Self {
            parts: placed
                .iter()
                .flat_map(|placed| [placed.world_section(), placed.world_overhangs()])
                .flatten()
                .collect(),
        }
    }

    /// Whether a circle at `point` of `radius` keeps clear of it.
    pub fn is_clear(&self, point: Vec2, radius: f32) -> bool {
        self.parts
            .iter()
            .all(|part| distance_to_convex(part, point) > radius)
    }
}

/// Where the spar blocks the plane along its line, and so where it opens: the gaps between
/// its segments, the sunk ones and the arches. AI pilots steer through the openings to get
/// to the other side. Only the authoritative instance fills it.
#[derive(Resource, Debug, Default, Clone)]
pub struct MegastructureOpenings {
    /// A point on the spar's line, and the line's direction.
    origin: Vec2,
    direction: Vec2,
    /// How far the cross-sections reach from the line on either side.
    half_width: f32,
    /// Stretches along the line (from `origin`) where the cross-sections block the plane:
    /// sorted, apart from each other. Past the first and the last it is open.
    blocked: Vec<Range<f32>>,
}

impl MegastructureOpenings {
    /// Of the segments `placed` along a straight line.
    fn of(placed: &[PlacedSegment]) -> Self {
        let (Some(first), Some(last)) = (placed.first(), placed.last()) else {
            return Self::default();
        };
        let origin = first.position;
        let direction = (last.position - first.position).normalize_or(Vec2::X);
        let mut openings = Self {
            origin,
            direction,
            ..default()
        };
        let mut stretches: Vec<Range<f32>> = placed
            .iter()
            .flat_map(PlacedSegment::world_section)
            .map(|part| {
                let mut stretch = f32::INFINITY..f32::NEG_INFINITY;
                for &point in &part {
                    let (along, across) = openings.line_coordinates(point);
                    stretch = stretch.start.min(along)..stretch.end.max(along);
                    openings.half_width = openings.half_width.max(across.abs());
                }
                stretch
            })
            .collect();
        stretches.sort_by(|a, b| a.start.total_cmp(&b.start));
        for stretch in stretches {
            match openings.blocked.last_mut() {
                Some(last) if stretch.start <= last.end => last.end = last.end.max(stretch.end),
                Some(_) | None => openings.blocked.push(stretch),
            }
        }
        openings
    }

    /// How far `point` lies along the line from `origin`, and how far across it (positive
    /// to the left).
    fn line_coordinates(&self, point: Vec2) -> (f32, f32) {
        let offset = point - self.origin;
        (offset.dot(self.direction), self.direction.perp_dot(offset))
    }

    fn point(&self, along: f32, across: f32) -> Vec2 {
        self.origin + self.direction * along + self.direction.perp() * across
    }

    /// Where a ship at `from` heads first on its way to `to`, if the spar is in the way:
    /// in front of the opening that makes the shortest way, keeping `clearance` off the
    /// cross-sections and inside the arena, then through it to behind it. `None` while the
    /// straight course is clear of the spar.
    pub fn waypoint(
        &self,
        from: Vec2,
        to: Vec2,
        clearance: f32,
        arena: &ArenaConfig,
    ) -> Option<Vec2> {
        // Leeway (m) for where a ship gets to.
        const SLACK: f32 = 0.5;
        if self.blocked.is_empty() {
            return None;
        }
        let (from_along, from_across) = self.line_coordinates(from);
        let (to_along, to_across) = self.line_coordinates(to);
        let reach = self.half_width + clearance;
        // Where the course runs within `reach` of the line, along it.
        let across_range = from_across.min(to_across)..from_across.max(to_across);
        if across_range.start > reach || across_range.end < -reach {
            return None;
        }
        let along_at = |across: f32| {
            let share = if (to_across - from_across).abs() < 1e-6 {
                0.0
            } else {
                ((across - from_across) / (to_across - from_across)).clamp(0.0, 1.0)
            };
            from_along + (to_along - from_along) * share
        };
        let (start, end) = (along_at(-reach), along_at(reach));
        // A little less than the clearance, which the openings are narrowed by, so a
        // course from where a ship passes them counts as clear.
        let margin = clearance - SLACK;
        let crossing = start.min(end) - margin..start.max(end) + margin;
        if !self
            .blocked
            .iter()
            .any(|blocked| blocked.start < crossing.end && crossing.start < blocked.end)
        {
            return None;
        }
        // Both on one side: only step out of the band, straight off the line.
        if from_across.signum() == to_across.signum() {
            return (from_across.abs() < reach)
                .then(|| self.point(from_along, from_across.signum() * (reach + SLACK)));
        }
        // Where along the line a ship can pass it, in front and behind still in the arena.
        let direction = Dir2::new(self.direction).unwrap_or(Dir2::X);
        let inside =
            |across: f32| arena.stretches_inside(self.point(0.0, across), direction, clearance);
        let (right, left) = (inside(-reach), inside(reach));
        let passable: Vec<Range<f32>> = right
            .iter()
            .flat_map(|right| left.iter().map(|left| intersection(right, left)))
            .collect();
        // The openings, narrowed by the clearance, within the arena.
        let ends = std::iter::once(f32::NEG_INFINITY)
            .chain(
                self.blocked
                    .iter()
                    .flat_map(|blocked| [blocked.start, blocked.end]),
            )
            .chain(std::iter::once(f32::INFINITY))
            .collect::<Vec<_>>();
        let (opening, along) = ends
            .chunks(2)
            .map(|pair| pair[0] + clearance..pair[1] - clearance)
            .flat_map(|opening| {
                passable
                    .iter()
                    .map(move |passable| intersection(&opening, passable))
            })
            .filter(|opening| opening.start <= opening.end)
            .map(|opening| {
                // The shortest way through it passes where the course crosses the line,
                // or else the opening's nearest end.
                let along = along_at(0.0).clamp(opening.start, opening.end);
                (opening, along)
            })
            .min_by(|(_, a), (_, b)| {
                let length = |along: f32| {
                    let pass = self.point(along, 0.0);
                    from.distance(pass) + pass.distance(to)
                };
                length(*a).total_cmp(&length(*b))
            })?;
        let side = to_across.signum();
        // In front of it or in it already (with some slack, as it gets there): through.
        let within = from_across.abs() <= reach + SLACK
            && (opening.start - SLACK..=opening.end + SLACK).contains(&from_along);
        Some(if within {
            self.point(along, side * reach)
        } else {
            self.point(along, -side * reach)
        })
    }
}

/// What two ranges share; its end lies before its start if that is nothing.
fn intersection(a: &Range<f32>, b: &Range<f32>) -> Range<f32> {
    a.start.max(b.start)..a.end.min(b.end)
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
    use std::ops::Range;

    use super::Opening;

    /// The spar runs on until it is this far off the arena's edge at either end, so it never
    /// seems to end: a view at the edge sees about 215 m along the plane at the depth of its deep
    /// end, on the widest window.
    pub const PAST_EDGE: f32 = 220.0;
    /// Its line passes this far from the arena's centre, clear of the spawns.
    pub const OFFSET: Range<f32> = 32.0..44.0;
    /// Height of the ridge's top above the plane, where the spar is whole.
    pub const RIDGE: f32 = 3.8;
    /// A segment that crosses the plane has its top at least this high all along, one that
    /// doesn't at least `MIN_SUNK` deep, so it is never unclear whether a ship can pass:
    /// nothing has its top close to the plane.
    pub const MIN_RIDGE: f32 = 3.6;
    pub const MIN_SUNK: f32 = 5.5;
    /// Outside the arena one end lies this deep; it rises to the plane over the last `RISE`
    /// up to the edge.
    pub const DEEP_END: f32 = -45.0;
    pub const RISE: f32 = 90.0;
    /// From this far before the edge on, the far end has broken off and sinks this much per
    /// metre.
    pub const BREAK_BEFORE_EDGE: f32 = 90.0;
    pub const SINK_PER_METRE: f32 = 0.05;
    pub const SEGMENT_LENGTH: Range<f32> = 36.0..56.0;
    /// Gaps between segments: most `GAP` wide, `WIDE_GAP_SHARE` of them `WIDE_GAP`.
    pub const GAP: Range<f32> = 19.0..26.0;
    pub const WIDE_GAP: Range<f32> = 30.0..40.0;
    pub const WIDE_GAP_SHARE: f64 = 0.3;
    /// The openings besides the gaps, in this order along the run of segments that cross
    /// the plane, each in a segment of its own, with whole ones at both ends of the run
    /// and maybe between them.
    pub const OPENINGS: [Opening; 3] = [Opening::Sunk, Opening::Arch, Opening::Sunk];
    /// How much lower than the ridge a sunk segment lies.
    pub const SUNK_SAG: Range<f32> = 10.0..12.0;
    pub const GIRDER_WIDTH: Range<f32> = 15.0..20.0;
    /// The girder is a deck this deep, from the ridge to a little below the plane.
    pub const GIRDER_DEPTH: f32 = 9.0;
    /// Under it an open truss this deep, in bays this long, of beams this thick.
    pub const TRUSS_DEPTH: f32 = 14.0;
    pub const TRUSS_BAY: f32 = 10.0;
    pub const TRUSS_THICKNESS: f32 = 0.9;
    /// Under the truss the keel, this deep, sticking out this far on either side.
    pub const KEEL_DEPTH: f32 = 7.0;
    pub const KEEL_FLARE: f32 = 4.0;
    pub const RIB_SPACING: f32 = 9.0;
    /// How much higher than the girder its ribs reach.
    pub const RIB_RISE: f32 = 1.1;
    pub const RIB_THICKNESS: f32 = 1.2;
    /// Share of ribs torn off.
    pub const MISSING_RIBS: f64 = 0.25;
    /// Where the spar broke, the girder ends in this many strips, each torn off up to
    /// `TORN_DEPTH` short of the segment's end, so the end is jagged but never reaches
    /// into the gap.
    pub const TORN_STRIPS: usize = 3;
    pub const TORN_DEPTH: f32 = 4.0;
    /// An arch: a pier at either end (at least `ARCH_MIN_PIER` long), the opening between
    /// them, and a span over it, its underside `ARCH_CLEARANCE` above the plane, on legs
    /// standing on the piers.
    pub const ARCH_OPENING: Range<f32> = 20.0..34.0;
    pub const ARCH_MIN_PIER: f32 = 8.0;
    pub const ARCH_CLEARANCE: Range<f32> = 7.0..11.0;
    pub const ARCH_SPAN_DEPTH: f32 = 2.2;
    pub const ARCH_SPAN_WIDTH: f32 = 5.5;
    pub const ARCH_LEG: f32 = 1.6;
}

/// An opening in the stretch of the spar that crosses the plane, besides the gaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opening {
    /// A segment sunk below the plane, to fly over.
    Sunk,
    /// A segment whose middle is gone, bridged by an arch over the plane, to fly under.
    Arch,
}

/// The shape of a segment's girder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GirderShape {
    /// Whole along the segment, torn at both ends.
    Whole,
    /// A pier at either end (torn on its outer end), an arch over the opening between them.
    Arch,
}

/// The ridge's height along the spar (`along` from its middle), before a segment's own
/// sag. `in_arena` is where along it the arena lies.
fn ridge_height(along: f32, in_arena: &Range<f32>) -> f32 {
    use layout::*;
    let risen = ((along - in_arena.start) / RISE + 1.0).clamp(0.0, 1.0);
    let rise = risen * risen * (3.0 - 2.0 * risen);
    let whole = DEEP_END + (RIDGE - DEEP_END) * rise;
    let broken = along - (in_arena.end - BREAK_BEFORE_EDGE);
    whole - broken.max(0.0) * SINK_PER_METRE
}

/// A segment where the layout puts it.
#[derive(Debug, Clone)]
struct PlacedSegment {
    segment: MegastructureSegment,
    position: Vec2,
    yaw: f32,
}

impl PlacedSegment {
    /// Where it crosses the plane, in world space: counter-clockwise convex polygons.
    fn world_section(&self) -> Vec<Vec<Vec2>> {
        let Some(section) = self.segment.cross_section() else {
            return Vec::new();
        };
        let rotation = Rot2::radians(self.yaw);
        section
            .parts()
            .iter()
            .map(|part| {
                part.iter()
                    .map(|&point| self.position + rotation * point)
                    .collect()
            })
            .collect()
    }

    /// Where its arches hang over the plane, seen from above, in world space:
    /// counter-clockwise convex polygons.
    fn world_overhangs(&self) -> Vec<Vec<Vec2>> {
        let rotation = Rot2::radians(self.yaw);
        self.segment
            .slabs
            .iter()
            .filter(|slab| slab.kind == SlabKind::ArchSpan)
            .map(|slab| {
                // The bottom corners, counter-clockwise from above (`Slab::corners`).
                let corners = slab.corners();
                [0, 1, 3, 2]
                    .map(|corner| self.position + rotation * corners[corner].truncate())
                    .to_vec()
            })
            .collect()
    }
}

/// Lays the spar out across the arena from the match seed. Authoritative; runs when a match
/// starts, before anything else is placed.
pub(crate) fn place_megastructure(
    running: Res<RunningMatch>,
    config: Res<MegastructureConfig>,
    arena: Res<ArenaConfig>,
    mut commands: Commands,
) {
    match config.layout {
        MegastructureLayout::Absent => {
            commands.insert_resource(MegastructureFootprint::default());
            commands.insert_resource(MegastructureOpenings::default());
            return;
        }
        MegastructureLayout::WreckedSpar => {}
    }
    let placed = lay_out_spar(running.seed, &arena);
    let footprint = MegastructureFootprint::of(&placed);
    let openings = MegastructureOpenings::of(&placed);
    for PlacedSegment {
        segment,
        position,
        yaw,
    } in placed
    {
        commands.spawn((
            Name::new("MegastructureSegment"),
            segment,
            Position(position),
            Rotation::radians(yaw),
            Transform::from_translation(position.extend(0.0))
                .with_rotation(Quat::from_rotation_z(yaw)),
        ));
    }
    commands.insert_resource(footprint);
    commands.insert_resource(openings);
}

/// The spar's segments for a match `seed`, on an RNG of their own, so the rest of the world
/// comes out as without it.
fn lay_out_spar(seed: u64, arena: &ArenaConfig) -> Vec<PlacedSegment> {
    use layout::*;
    let mut rng = ChaCha8Rng::seed_from_u64(seed ^ 0x5ba5_7ac0_de5e_ed01);
    let direction = Vec2::from_angle(rng.random_range(0.0..PI));
    let side = if rng.random_bool(0.5) { 1.0 } else { -1.0 };
    let middle = direction.perp() * side * rng.random_range(OFFSET);
    let exit = |direction: Vec2| {
        let direction = Dir2::new(direction).expect("a unit vector");
        arena.distance_to_exit(middle, direction)
    };
    let in_arena = -exit(-direction)..exit(direction);
    // At a slant it takes a longer way to get as far off the edge.
    let run_on = |edge: f32, step: f32| {
        let far_enough = |along: f32| {
            arena.distance_to_edge(ArenaPart::Whole, middle + direction * along) <= -PAST_EDGE
        };
        let mut along = edge + step * PAST_EDGE;
        while !far_enough(along) {
            along += step * 10.0;
        }
        along
    };
    let (start, end) = (run_on(in_arena.start, -1.0), run_on(in_arena.end, 1.0));
    // Where the segments lie along the spar, and how much each sags.
    let mut spans = Vec::new();
    let mut along = start;
    while along < end {
        let span = along..along + rng.random_range(SEGMENT_LENGTH);
        let gap = if rng.random_bool(WIDE_GAP_SHARE) {
            WIDE_GAP
        } else {
            GAP
        };
        along = span.end + rng.random_range(gap);
        spans.push((span, rng.random_range(0.0..0.6)));
    }
    let ends = |span: &std::ops::Range<f32>, sag: f32| {
        [span.start, span.end].map(|along| ridge_height(along, &in_arena) - sag)
    };
    // The openings go inside the run of segments that cross the plane, with a whole one
    // at either end of it, so ships fly over a sunk one, not past the spar's end.
    let crossing: Vec<usize> = spans
        .iter()
        .enumerate()
        .filter(|(_, (span, sag))| ends(span, *sag).iter().sum::<f32>() >= 0.0)
        .map(|(index, _)| index)
        .collect();
    let mut openings = vec![None; spans.len()];
    if let (Some(&first), Some(&last)) = (crossing.first(), crossing.last()) {
        let inner = (last - first).saturating_sub(1);
        let mut slack = inner.saturating_sub(OPENINGS.len());
        let mut index = first + 1;
        for opening in OPENINGS.into_iter().take(inner) {
            let skip = rng.random_range(0..=slack);
            slack -= skip;
            index += skip;
            openings[index] = Some(opening);
            index += 1;
        }
    }
    info!(
        "megastructure along {:.0}° through {middle:.0}, openings at {:?}",
        direction.to_angle().to_degrees(),
        spans
            .iter()
            .zip(&openings)
            .filter_map(|((span, _), opening)| {
                let centre = middle + direction * (span.start + span.end) / 2.0;
                opening.map(|opening| (centre.round(), opening))
            })
            .collect::<Vec<_>>()
    );
    spans
        .into_iter()
        .zip(openings)
        .map(|((span, sag), opening)| {
            let sag = match opening {
                Some(Opening::Sunk) => rng.random_range(SUNK_SAG),
                Some(Opening::Arch) | None => sag,
            };
            let ends = ends(&span, sag);
            // What crosses the plane rises clearly above it, what doesn't lies clearly
            // below.
            let crosses = ends[0] + ends[1] >= 0.0;
            let ends = if crosses {
                ends.map(|end| end.max(MIN_RIDGE))
            } else {
                ends.map(|end| end.min(-MIN_SUNK))
            };
            let shape = match opening {
                Some(Opening::Arch) if crosses => GirderShape::Arch,
                _ => GirderShape::Whole,
            };
            let length = span.end - span.start;
            let top = (ends[0] + ends[1]) / 2.0;
            let slope = (ends[1] - ends[0]) / length;
            PlacedSegment {
                segment: segment_slabs(&mut rng, length, top, slope, shape),
                position: middle + direction * (span.start + length / 2.0),
                yaw: direction.to_angle() + rng.random_range(-0.03..0.03),
            }
        })
        .collect()
}

/// The slabs of a segment `length` long, its ridge at `top` in its middle, tilted along
/// `slope`.
fn segment_slabs(
    rng: &mut ChaCha8Rng,
    length: f32,
    top: f32,
    slope: f32,
    shape: GirderShape,
) -> MegastructureSegment {
    use layout::*;
    let width = rng.random_range(GIRDER_WIDTH);
    let tilt = Quat::from_rotation_y(-slope.atan() + rng.random_range(-0.01..0.01))
        * Quat::from_rotation_x(rng.random_range(-0.015..0.015));
    let crosses = top > 0.0;
    let mut slabs = Vec::new();
    // A box from `min` to `max`, in the segment's frame before its tilt.
    let mut add = |min: Vec3, max: Vec3, turn: Quat, kind: SlabKind| {
        slabs.push(Slab {
            center: tilt * ((min + max) / 2.0),
            half_size: (max - min) / 2.0,
            rotation: tilt * turn,
            kind,
        });
    };
    let end = length / 2.0;
    match shape {
        GirderShape::Whole => {
            girder(rng, &mut add, -end..end, [true, true], top, width, crosses);
        }
        GirderShape::Arch => {
            let opening = rng
                .random_range(ARCH_OPENING)
                .min(length - 2.0 * ARCH_MIN_PIER);
            let pier = (length - opening) / 2.0;
            girder(
                rng,
                &mut add,
                -end..-opening / 2.0,
                [true, false],
                top,
                width,
                crosses,
            );
            girder(
                rng,
                &mut add,
                opening / 2.0..end,
                [false, true],
                top,
                width,
                crosses,
            );
            // The span rests on a pair of legs on each pier.
            let clearance = rng.random_range(ARCH_CLEARANCE);
            let legs_at = opening / 2.0 + pier * 0.45;
            let span_top = clearance + ARCH_SPAN_DEPTH;
            let half_width = ARCH_SPAN_WIDTH / 2.0;
            add(
                Vec3::new(-legs_at - ARCH_LEG, -half_width, clearance),
                Vec3::new(legs_at + ARCH_LEG, half_width, span_top),
                Quat::IDENTITY,
                SlabKind::ArchSpan,
            );
            for x in [-legs_at, legs_at] {
                for y in [-half_width + ARCH_LEG / 2.0, half_width - ARCH_LEG / 2.0] {
                    let corner = Vec3::new(ARCH_LEG / 2.0, ARCH_LEG / 2.0, 0.0);
                    add(
                        Vec3::new(x, y, top - 0.5) - corner,
                        Vec3::new(x, y, clearance + 0.5) + corner,
                        Quat::IDENTITY,
                        SlabKind::ArchLeg,
                    );
                }
            }
        }
    }
    truss(&mut add, length, top - GIRDER_DEPTH, width);
    // The keel, wider, far below.
    let keel_top = top - GIRDER_DEPTH - TRUSS_DEPTH;
    add(
        Vec3::new(
            -length * 0.42,
            -width / 2.0 - KEEL_FLARE,
            keel_top - KEEL_DEPTH,
        ),
        Vec3::new(length * 0.42, width / 2.0 + KEEL_FLARE, keel_top),
        Quat::IDENTITY,
        SlabKind::Keel,
    );
    MegastructureSegment { slabs }
}

/// The girder over `stretch` (along the segment), torn at the ends `torn` says (start,
/// end): its deck, the ribs across it, and plates torn loose at its broken ends, on its top
/// (only where it `crosses` the plane, so a sunk one stays clearly below it) or hanging
/// below the plane. Nothing of it reaches past `stretch` at the plane.
fn girder(
    rng: &mut ChaCha8Rng,
    add: &mut impl FnMut(Vec3, Vec3, Quat, SlabKind),
    stretch: std::ops::Range<f32>,
    torn: [bool; 2],
    top: f32,
    width: f32,
    crosses: bool,
) {
    use layout::*;
    let bottom = top - GIRDER_DEPTH;
    let half_width = width / 2.0;
    // The whole deck stops short of a torn end; strips across it reach on, each torn off
    // at its own length.
    let whole = (stretch.start + if torn[0] { TORN_DEPTH } else { 0.0 })
        ..(stretch.end - if torn[1] { TORN_DEPTH } else { 0.0 });
    add(
        Vec3::new(whole.start, -half_width, bottom),
        Vec3::new(whole.end, half_width, top),
        Quat::IDENTITY,
        SlabKind::Girder,
    );
    for (end, inward) in [(stretch.start, 1.0), (stretch.end, -1.0)]
        .into_iter()
        .zip(torn)
        .filter_map(|(end, torn)| torn.then_some(end))
    {
        let strip_width = width / TORN_STRIPS as f32;
        for strip in 0..TORN_STRIPS {
            let reach = end + inward * rng.random_range(0.0..TORN_DEPTH);
            let inner = end + inward * (TORN_DEPTH + 0.5);
            let y = -half_width + strip as f32 * strip_width;
            add(
                Vec3::new(reach.min(inner), y, bottom),
                Vec3::new(
                    reach.max(inner),
                    y + strip_width,
                    top - rng.random_range(0.0..0.2),
                ),
                Quat::IDENTITY,
                SlabKind::Girder,
            );
        }
        // Plates bent up on the deck, inside the strips.
        if crosses {
            for _ in 0..rng.random_range(1..=2) {
                let half = Vec3::new(
                    rng.random_range(1.2..2.6),
                    rng.random_range(0.15..0.3),
                    rng.random_range(0.8..1.6),
                );
                let x = end + inward * (TORN_DEPTH + half.x + rng.random_range(0.5..3.0));
                let y = rng.random_range(-half_width + 3.0..half_width - 3.0);
                let centre = Vec3::new(x, y, top + half.z - 0.4);
                let turn = Quat::from_rotation_z(rng.random_range(-0.8..0.8))
                    * Quat::from_rotation_x(rng.random_range(-0.5..0.5));
                add(centre - half, centre + half, turn, SlabKind::Shard);
            }
        }
        // Plates hanging into the depth past the end, all below the plane.
        for _ in 0..rng.random_range(2..=3) {
            let half = Vec3::new(
                rng.random_range(2.0..4.5),
                rng.random_range(0.3..0.6),
                rng.random_range(3.0..6.0),
            );
            let x = end - inward * rng.random_range(-2.0..3.0);
            let y = rng.random_range(-half_width..half_width);
            let plate_top = top.min(0.0) - MIN_SUNK - rng.random_range(0.5..3.0);
            let centre = Vec3::new(x, y, plate_top - half.z);
            let turn = Quat::from_rotation_z(rng.random_range(-0.6..0.6))
                * Quat::from_rotation_x(rng.random_range(-0.25..0.25));
            add(centre - half, centre + half, turn, SlabKind::Shard);
        }
    }
    // Ribs across the whole deck, a little higher than it, inside its sides.
    let ribs = ((whole.end - whole.start) / RIB_SPACING).floor() as i32;
    for index in 0..ribs {
        if rng.random_bool(MISSING_RIBS) {
            continue;
        }
        let x = whole.start + (index as f32 + 0.5) * (whole.end - whole.start) / ribs as f32;
        add(
            Vec3::new(x - RIB_THICKNESS / 2.0, -half_width + 0.1, top - 1.0),
            Vec3::new(x + RIB_THICKNESS / 2.0, half_width - 0.1, top + RIB_RISE),
            Quat::IDENTITY,
            SlabKind::Rib,
        );
    }
}

/// The open truss under the girder, from `truss_top` down `TRUSS_DEPTH`, along a segment
/// `length` long: chords along both sides at the top and bottom, posts and diagonals
/// between them, beams across at the bottom.
fn truss(
    add: &mut impl FnMut(Vec3, Vec3, Quat, SlabKind),
    length: f32,
    truss_top: f32,
    width: f32,
) {
    use layout::*;
    let thickness = TRUSS_THICKNESS;
    let half = thickness / 2.0;
    let truss_bottom = truss_top - TRUSS_DEPTH;
    let start = -length / 2.0 + 1.0;
    let end = length / 2.0 - 1.0;
    let bays = ((end - start) / TRUSS_BAY).round().max(1.0) as usize;
    let bay = (end - start) / bays as f32;
    let side_y = width / 2.0 - half;
    for y in [-side_y, side_y] {
        for z in [truss_top - half, truss_bottom + half] {
            add(
                Vec3::new(start, y - half, z - half),
                Vec3::new(end, y + half, z + half),
                Quat::IDENTITY,
                SlabKind::Truss,
            );
        }
        for index in 0..=bays {
            let x = start + index as f32 * bay;
            add(
                Vec3::new(x - half, y - half, truss_bottom),
                Vec3::new(x + half, y + half, truss_top),
                Quat::IDENTITY,
                SlabKind::Truss,
            );
        }
        // Diagonals, zigzagging from bay to bay.
        for index in 0..bays {
            let x = start + (index as f32 + 0.5) * bay;
            let rise = if index % 2 == 0 { 1.0 } else { -1.0 };
            let run = Vec2::new(bay, rise * TRUSS_DEPTH);
            let angle = (-run.y).atan2(run.x);
            let half_length = run.length() / 2.0 - thickness;
            let centre = Vec3::new(x, y, (truss_top + truss_bottom) / 2.0);
            let half_size = Vec3::new(half_length, half, half);
            add(
                centre - half_size,
                centre + half_size,
                Quat::from_rotation_y(angle),
                SlabKind::Truss,
            );
        }
    }
    for index in 0..=bays {
        let x = start + index as f32 * bay;
        add(
            Vec3::new(x - half, -side_y, truss_bottom),
            Vec3::new(x + half, side_y, truss_bottom + thickness),
            Quat::IDENTITY,
            SlabKind::Truss,
        );
    }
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

    /// A spar along x through the origin, 10 m wide, open from -10 to 10 m.
    fn one_opening() -> MegastructureOpenings {
        MegastructureOpenings {
            origin: Vec2::ZERO,
            direction: Vec2::X,
            half_width: 5.0,
            blocked: vec![-100.0..-10.0, 10.0..100.0],
        }
    }

    #[test]
    fn a_ship_goes_round_by_the_opening_in_front_of_it_then_through() {
        let (openings, arena) = (one_opening(), ArenaConfig::default());
        let waypoint = |from, to| openings.waypoint(from, to, 4.0, &arena);
        // In front of the opening's nearer edge, then through to behind it.
        let entry = waypoint(Vec2::new(50.0, 30.0), Vec2::new(50.0, -30.0));
        assert_eq!(entry, Some(Vec2::new(6.0, 9.0)));
        let exit = waypoint(Vec2::new(6.0, 9.0), Vec2::new(50.0, -30.0));
        assert_eq!(exit, Some(Vec2::new(6.0, -9.0)));
        // Straight through the opening, along the spar, or past its end: no detour.
        assert_eq!(waypoint(Vec2::new(0.0, 30.0), Vec2::new(2.0, -30.0)), None);
        assert_eq!(
            waypoint(Vec2::new(50.0, 30.0), Vec2::new(-50.0, 30.0)),
            None
        );
        assert_eq!(
            waypoint(Vec2::new(150.0, 30.0), Vec2::new(150.0, -30.0)),
            None
        );
        // Without a spar, never.
        let none = MegastructureOpenings::default();
        assert_eq!(
            none.waypoint(Vec2::new(50.0, 30.0), Vec2::new(50.0, -30.0), 4.0, &arena),
            None
        );
    }

    #[test]
    fn following_the_waypoints_crosses_the_spar_without_touching_it() {
        const SHIP_RADIUS: f32 = 1.4;
        let arena = ArenaConfig::default();
        for seed in SEEDS.take(40) {
            let placed = lay_out_spar(seed, &arena);
            let openings = MegastructureOpenings::of(&placed);
            let (centre, _) = openings.line_coordinates(Vec2::ZERO);
            let sections: Vec<Vec<Vec2>> = placed
                .iter()
                .flat_map(PlacedSegment::world_section)
                .collect();
            for (from_along, to_along) in
                [(-120.0, 40.0), (-30.0, -30.0), (0.0, 90.0), (140.0, -60.0)]
            {
                for side in [1.0, -1.0] {
                    let from = openings.point(centre + from_along, side * 50.0);
                    let to = openings.point(centre + to_along, -side * 50.0);
                    let mut here = from;
                    for _ in 0..2000 {
                        if here == to {
                            break;
                        }
                        let target = openings.waypoint(here, to, 4.0, &arena).unwrap_or(to);
                        here += (target - here).clamp_length_max(0.5);
                        for part in &sections {
                            assert!(
                                distance_to_convex(part, here) > SHIP_RADIUS,
                                "seed {seed}: from {from:.0} to {to:.0} touches the spar at {here:.0}"
                            );
                        }
                        assert!(
                            arena.is_inside(ArenaPart::Whole, here, 0.0),
                            "seed {seed}: left the arena at {here:.0}"
                        );
                    }
                    assert!(
                        here.distance(to) < 0.1,
                        "seed {seed}: stuck at {here:.0} on the way to {to:.0}"
                    );
                }
            }
        }
    }

    #[test]
    fn the_spar_crosses_the_plane_and_sinks_past_the_edge() {
        let in_arena = -300.0..260.0;
        assert!(ridge_height(0.0, &in_arena) > 3.0);
        assert!(ridge_height(in_arena.start, &in_arena) > 3.0);
        assert!(ridge_height(in_arena.start - layout::RISE, &in_arena) < -30.0);
        assert!(ridge_height(in_arena.end, &in_arena) < 0.0);
    }

    /// Whichever way it lies, along the diagonal too.
    #[test]
    fn the_spar_runs_well_past_the_edge_at_both_ends() {
        let arena = ArenaConfig::default();
        for seed in SEEDS {
            let placed = lay_out_spar(seed, &arena);
            for end in [placed.first(), placed.last()] {
                let past_edge = -arena.distance_to_edge(ArenaPart::Whole, end.unwrap().position);
                // Its middle: up to half a segment and a gap short of the end.
                assert!(
                    past_edge > layout::PAST_EDGE - 70.0,
                    "seed {seed}: ends {past_edge:.0} m past the edge"
                );
            }
        }
    }

    const SEEDS: std::ops::Range<u64> = 0..200;

    #[test]
    fn nothing_has_its_top_close_to_the_plane() {
        for seed in SEEDS {
            for placed in lay_out_spar(seed, &ArenaConfig::default()) {
                for slab in &placed.segment.slabs {
                    let top = slab
                        .corners()
                        .map(|corner| corner.z)
                        .into_iter()
                        .fold(f32::MIN, f32::max);
                    assert!(
                        !(-4.0..3.0).contains(&top),
                        "seed {seed}: a {:?} has its top {top:.2} m from the plane",
                        slab.kind
                    );
                }
            }
        }
    }

    #[test]
    fn gaps_at_the_plane_are_wide() {
        for seed in SEEDS {
            let placed = lay_out_spar(seed, &ArenaConfig::default());
            for pair in placed.windows(2) {
                let (first, second) = (pair[0].world_section(), pair[1].world_section());
                for part in &first {
                    for other in &second {
                        let gap = part
                            .iter()
                            .map(|&point| distance_to_convex(other, point))
                            .chain(other.iter().map(|&point| distance_to_convex(part, point)))
                            .fold(f32::INFINITY, f32::min);
                        assert!(gap >= 18.0, "seed {seed}: a gap of {gap:.1} m");
                    }
                }
            }
        }
    }

    #[test]
    fn every_spar_has_an_arch_and_sunk_stretches() {
        for seed in SEEDS {
            let placed = lay_out_spar(seed, &ArenaConfig::default());
            let arches = placed
                .iter()
                .filter(|placed| {
                    placed
                        .segment
                        .slabs
                        .iter()
                        .any(|slab| slab.kind == SlabKind::ArchSpan)
                })
                .count();
            // Sunk in the stretch that otherwise crosses the plane, between segments that cross it.
            let crosses: Vec<bool> = placed
                .iter()
                .map(|placed| placed.segment.cross_section().is_some())
                .collect();
            let sunk = crosses
                .windows(3)
                .filter(|window| *window == [true, false, true])
                .count();
            assert!(arches >= 1, "seed {seed}: no arch");
            assert!(
                sunk >= 2,
                "seed {seed}: {sunk} sunk stretches in {crosses:?}"
            );
        }
    }

    #[test]
    fn an_arch_spans_its_opening_without_blocking_it_and_shades_the_plane() {
        let mut found = 0;
        for seed in SEEDS {
            for placed in lay_out_spar(seed, &ArenaConfig::default()) {
                let segment = &placed.segment;
                let Some(span) = segment
                    .slabs
                    .iter()
                    .find(|slab| slab.kind == SlabKind::ArchSpan)
                else {
                    continue;
                };
                found += 1;
                // The span alone: wholly above the plane, so no cross-section, but a shadow.
                let alone = MegastructureSegment { slabs: vec![*span] };
                assert!(alone.cross_section().is_none());
                let (vertices, triangles) = alone.mesh();
                let caster = ShadowCaster::of_mesh(&vertices, &triangles);
                let bottom = span
                    .corners()
                    .map(|corner| corner.z)
                    .into_iter()
                    .fold(f32::MAX, f32::min);
                assert!((6.0..=20.0).contains(&bottom), "clearance {bottom}");
                let star = Vec3::new(1.0, 0.0, 0.12_f32.tan()).normalize();
                let shadow = span.center.truncate()
                    - star.truncate().normalize() * span.center.z / 0.12_f32.tan();
                assert!(
                    caster.shades(shadow, star),
                    "the span's shadow lies where the star casts it"
                );
                // Under the span the plane is open, at least 18 m along the spar.
                let section = segment.cross_section().expect("the piers cross the plane");
                for x in [-9.0, 0.0, 9.0] {
                    assert!(
                        !section.contains(Vec2::new(x, 0.0)),
                        "blocked at {x} m under the arch"
                    );
                }
            }
        }
        assert!(found > 0);
    }

    #[test]
    fn the_footprint_covers_every_cross_section_and_arch() {
        for seed in SEEDS.take(4) {
            let placed = lay_out_spar(seed, &ArenaConfig::default());
            let footprint = MegastructureFootprint::of(&placed);
            for span in placed.iter().flat_map(PlacedSegment::world_overhangs) {
                let centre = span.iter().copied().sum::<Vec2>() / span.len() as f32;
                assert!(
                    !footprint.is_clear(centre, 0.5),
                    "nothing is placed under an arch"
                );
            }
            for part in placed.iter().flat_map(PlacedSegment::world_section) {
                let centre = part.iter().copied().sum::<Vec2>() / part.len() as f32;
                assert!(!footprint.is_clear(centre, 0.5));
                for point in part {
                    assert!(!footprint.is_clear(point, 0.1));
                }
            }
        }
    }
}
