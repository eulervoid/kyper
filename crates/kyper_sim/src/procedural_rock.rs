//! Procedural asteroids (PLAN §6.1): the families of shape they come in, the plan each one
//! has seen from above, and the 3D mesh over it. All of it follows from the family, the seed
//! and the size, so server and clients build the same rock from an
//! [`AsteroidSource::Procedural`](crate::asteroid::AsteroidSource).

use std::f32::consts::{FRAC_PI_2, PI, TAU};

use ::noise::{Fbm, MultiFractal, NoiseFn, Perlin};
use bevy::prelude::*;
use rand::{Rng, RngExt, SeedableRng};
use rand_chacha::ChaCha8Rng;
use serde::{Deserialize, Serialize};

use crate::asteroid::AsteroidShape;
use crate::geometry::{convex_hull, is_convex, polygon_area, polygon_centroid, polygon_width};

/// The kinds of procedural rock, told apart by their silhouette and their top. It says
/// nothing about what a rock holds.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum RockFamily {
    /// Rounded, about as wide as long.
    Boulder,
    /// About three times as long as wide, tapering to one end, with a ridge along it.
    Splinter,
    /// A low plate with long straight edges and a flat top.
    Slab,
    /// Four or five corners, steep sides and a top of a few big faces.
    Block,
    /// Two round lobes grown together, with a notch on either side of the neck.
    Twin,
    /// A round rock with a bay in its side.
    Bitten,
}

impl RockFamily {
    pub const ALL: [RockFamily; 6] = [
        RockFamily::Boulder,
        RockFamily::Splinter,
        RockFamily::Slab,
        RockFamily::Block,
        RockFamily::Twin,
        RockFamily::Bitten,
    ];

    /// A family for a rock of the field: all are about as common.
    pub fn draw(rng: &mut impl Rng) -> Self {
        Self::ALL[rng.random_range(0..Self::ALL.len())]
    }

    fn surface(self) -> SurfaceStyle {
        match self {
            RockFamily::Boulder | RockFamily::Twin | RockFamily::Bitten => SurfaceStyle {
                rim: 1.0,
                lumps: 0.35,
                facet_blend: 0.35,
            },
            RockFamily::Splinter => SurfaceStyle {
                rim: 0.8,
                lumps: 0.12,
                facet_blend: 0.2,
            },
            RockFamily::Slab => SurfaceStyle {
                rim: 0.45,
                lumps: 0.08,
                facet_blend: 0.2,
            },
            RockFamily::Block => SurfaceStyle {
                rim: 0.6,
                lumps: 0.08,
                facet_blend: 0.35,
            },
        }
    }
}

/// How a family's top and bottom are shaped.
struct SurfaceStyle {
    /// How the rock narrows from its side to its top: 1 like a ball, less with steeper
    /// sides around a flatter top.
    rim: f32,
    /// How far the broad lumps swell and dent it, as a share of its height.
    lumps: f32,
    /// How far (as a share of the half height) facets round off into each other and into
    /// the cap: their meeting edges are bends rather than creases.
    facet_blend: f32,
}

/// Mean area of a boulder of radius 1. The other families are scaled to it, so a rock of a
/// given radius has about the same area (mass, health) whatever its family.
const AREA_PER_RADIUS_SQUARED: f32 = 1.95;
/// The farthest a rock reaches from its middle, per unit of radius. Splinters stop here,
/// a little short of a boulder's area, rather than grow into walls across the field.
const MAX_REACH: f32 = 1.4;
/// Height of a slab compared with that of another rock as wide.
const SLAB_HEIGHT_SHARE: f32 = 0.55;

/// A procedural rock seen from above, and how high it is.
pub(crate) struct RockPlan {
    /// Counter-clockwise, in source space (the centroid of its convex hull at the origin).
    /// May be concave, but all of it is in straight view of `heart`: its bays open
    /// outwards, so nothing gets caught in them and the mesh can be spanned from there.
    pub outline: Vec<Vec2>,
    heart: Vec2,
    /// Along the rock's length, unit length.
    axis: Vec2,
    pub height: f32,
    /// The dip between a twin's lobes.
    saddle: Option<Saddle>,
}

/// A dip in a rock's height across its axis, through its heart.
struct Saddle {
    /// How far (m) along the axis it reaches to either side.
    half_width: f32,
    /// Height at its bottom, as a share of the height without it.
    floor: f32,
}

/// A plan before it is scaled, turned and centred: long axis along X.
struct Sketch {
    outline: Vec<Vec2>,
    heart: Vec2,
}

impl RockPlan {
    pub fn new(family: RockFamily, seed: u64, radius: f32) -> Self {
        let mut rng = ChaCha8Rng::seed_from_u64(seed);
        let sketch = match family {
            RockFamily::Boulder => return Self::boulder(&mut rng, radius),
            RockFamily::Splinter => splinter_sketch(&mut rng),
            RockFamily::Slab => slab_sketch(&mut rng),
            RockFamily::Block => block_sketch(&mut rng),
            RockFamily::Twin => twin_sketch(&mut rng),
            RockFamily::Bitten => bitten_sketch(&mut rng),
        };
        let hull = convex_hull(&sketch.outline);
        let centroid = polygon_centroid(&hull);
        let reach = hull
            .iter()
            .map(|corner| corner.distance(centroid))
            .fold(0.0, f32::max);
        let scale = radius
            * (AREA_PER_RADIUS_SQUARED / polygon_area(&sketch.outline))
                .sqrt()
                .min(MAX_REACH / reach);
        let axis = Vec2::from_angle(rng.random_range(0.0..TAU));
        let placed = |point: Vec2| axis.rotate(point - centroid) * scale;

        let as_high_as_wide = AsteroidShape::height_for_width(polygon_width(&hull) * scale);
        Self {
            outline: sketch.outline.into_iter().map(placed).collect(),
            heart: placed(sketch.heart),
            axis,
            height: match family {
                RockFamily::Slab => as_high_as_wide * SLAB_HEIGHT_SHARE,
                RockFamily::Boulder
                | RockFamily::Splinter
                | RockFamily::Block
                | RockFamily::Twin
                | RockFamily::Bitten => as_high_as_wide,
            },
            saddle: (family == RockFamily::Twin).then_some(Saddle {
                half_width: 0.45 * scale,
                floor: 0.6,
            }),
        }
    }

    /// The hull of points around a circle with jittered radius.
    fn boulder(rng: &mut ChaCha8Rng, radius: f32) -> Self {
        let count = rng.random_range(7..14);
        let points: Vec<Vec2> = (0..count)
            .map(|index| {
                let angle = (index as f32 + rng.random_range(-0.35..0.35)) / count as f32 * TAU;
                let reach = radius * rng.random_range(0.65..1.0);
                Vec2::from_angle(angle) * reach
            })
            .collect();
        let hull = convex_hull(&points);
        let centroid = polygon_centroid(&hull);
        Self {
            outline: hull.into_iter().map(|point| point - centroid).collect(),
            heart: Vec2::ZERO,
            axis: Vec2::X,
            height: AsteroidShape::procedural_height(radius),
            saddle: None,
        }
    }

    /// How far the rock reaches from its heart along `direction` (unit).
    fn extent(&self, direction: Vec2) -> f32 {
        self.outline
            .iter()
            .map(|&corner| (corner - self.heart).dot(direction))
            .fold(0.0, f32::max)
    }

    /// Height at `offset` from the heart, as a share of what it would be without the saddle.
    fn height_share(&self, offset: Vec2) -> f32 {
        self.saddle.as_ref().map_or(1.0, |saddle| {
            let along = offset.dot(self.axis) / saddle.half_width;
            1.0 - (1.0 - saddle.floor) * (-along * along).exp()
        })
    }
}

/// Blunt at one end, tapering to a chisel tip at the other.
fn splinter_sketch(rng: &mut ChaCha8Rng) -> Sketch {
    let half_width = 1.0 / rng.random_range(2.7..3.4);
    let mut points = Vec::new();
    for side in [-1.0, 1.0] {
        points.extend([
            Vec2::new(-1.0, side * half_width * rng.random_range(0.25..0.6)),
            Vec2::new(
                rng.random_range(-0.8..-0.5),
                side * half_width * rng.random_range(0.85..1.0),
            ),
            Vec2::new(
                rng.random_range(0.0..0.4),
                side * half_width * rng.random_range(0.8..1.0),
            ),
            Vec2::new(
                rng.random_range(0.92..1.0),
                side * half_width * rng.random_range(0.2..0.4),
            ),
        ]);
    }
    convex_sketch(&points)
}

/// A plate a good half longer than wide, one or two of its corners broken off.
fn slab_sketch(rng: &mut ChaCha8Rng) -> Sketch {
    let half_width = 1.0 / rng.random_range(1.45..1.85);
    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
        .map(|(x, y)| Vec2::new(x * rng.random_range(0.78..1.0), y * half_width));
    let first_broken = rng.random_range(0..4);
    let broken = rng.random_range(1..=2);
    let mut points = Vec::new();
    for (index, &corner) in corners.iter().enumerate() {
        if (index + 4 - first_broken) % 4 < broken {
            for neighbour in [corners[(index + 3) % 4], corners[(index + 1) % 4]] {
                points.push(corner.lerp(neighbour, rng.random_range(0.15..0.4)));
            }
        } else {
            points.push(corner);
        }
    }
    convex_sketch(&points)
}

/// Four or five corners at about the same distance.
fn block_sketch(rng: &mut ChaCha8Rng) -> Sketch {
    let count = rng.random_range(4..=5);
    let points: Vec<Vec2> = (0..count)
        .map(|index| {
            let angle = (index as f32 + rng.random_range(-0.14..0.14)) / count as f32 * TAU;
            Vec2::from_angle(angle) * rng.random_range(0.88..1.0) * Vec2::new(1.1, 1.0)
        })
        .collect();
    convex_sketch(&points)
}

fn convex_sketch(points: &[Vec2]) -> Sketch {
    let outline = convex_hull(points);
    Sketch {
        heart: polygon_centroid(&outline),
        outline,
    }
}

/// Two overlapping circles, the smaller one on the right, that meet at the neck.
fn twin_sketch(rng: &mut ChaCha8Rng) -> Sketch {
    let small = rng.random_range(0.7..0.95);
    let neck = small * rng.random_range(0.5..0.62);
    let mut outline = Vec::new();
    // Each lobe counter-clockwise from one end of the neck to the other. `facing` is the
    // direction from its middle to the neck.
    for (lobe_radius, facing, side) in [(1.0f32, 0.0, 1.0), (small, PI, -1.0)] {
        let middle = Vec2::new(
            -side * (lobe_radius * lobe_radius - neck * neck).sqrt(),
            0.0,
        );
        let neck_angle = (neck / lobe_radius).asin();
        outline.push(Vec2::new(0.0, side * neck));
        let count = rng.random_range(6..=8);
        let span = TAU - 2.0 * neck_angle;
        for index in 0..count {
            let share = (index as f32 + 1.0 + rng.random_range(-0.2..0.2)) / (count + 1) as f32;
            let direction = Vec2::from_angle(facing + neck_angle + span * share);
            outline.push(middle + direction * lobe_radius * rng.random_range(0.93..1.0));
        }
    }
    Sketch {
        outline,
        heart: Vec2::ZERO,
    }
}

/// A round rock with a bay on the right: wide at the mouth, narrower at the bottom.
fn bitten_sketch(rng: &mut ChaCha8Rng) -> Sketch {
    /// The bay's outline from one side of its mouth to the other: how far across (-1..1),
    /// and how deep, as a share of its depth.
    const BAY: [(f32, f32); 7] = [
        (-1.0, 0.0),
        (-0.82, 0.72),
        (-0.45, 1.0),
        (0.0, 1.0),
        (0.45, 1.0),
        (0.82, 0.72),
        (1.0, 0.0),
    ];
    let count = rng.random_range(10..=13);
    let round: Vec<Vec2> = (0..count)
        .map(|index| {
            let angle = (index as f32 + rng.random_range(-0.25..0.25)) / count as f32 * TAU;
            Vec2::from_angle(angle) * rng.random_range(0.88..1.0)
        })
        .collect();
    let round = convex_hull(&round);
    // Away from the bay, so its walls are in straight view.
    let heart = Vec2::new(-0.25, 0.0);
    let half_mouth = rng.random_range(0.5..0.65);
    let depth = rng.random_range(0.48..0.6);
    let mut outline: Vec<Vec2> = BAY
        .iter()
        .map(|&(across, deep)| {
            let deep = deep * rng.random_range(0.92..1.0);
            let heading = Vec2::from_angle(across * half_mouth);
            heart + heading * reach_along(&round, heart, heading) * (1.0 - depth * deep)
        })
        .collect();
    let mut rest: Vec<(f32, Vec2)> = round
        .iter()
        .map(|&corner| ((corner - heart).to_angle().rem_euclid(TAU), corner))
        .filter(|(angle, _)| (half_mouth + 0.12..TAU - half_mouth - 0.12).contains(angle))
        .collect();
    rest.sort_by(|a, b| a.0.total_cmp(&b.0));
    outline.extend(rest.into_iter().map(|(_, corner)| corner));
    Sketch { outline, heart }
}

/// Distance from `origin`, inside the convex `outline`, to it along `heading`.
fn reach_along(outline: &[Vec2], origin: Vec2, heading: Vec2) -> f32 {
    (0..outline.len())
        .filter_map(|index| {
            let start = outline[index] - origin;
            let edge = outline[(index + 1) % outline.len()] - outline[index];
            // The edge's line lies `start × edge` off the origin, met at `heading × edge`.
            let closing = heading.perp_dot(edge);
            (closing > 1e-9).then(|| start.perp_dot(edge) / closing)
        })
        .fold(f32::INFINITY, f32::min)
}

/// A closed outline as a function of how far round it one is (0..1).
struct Perimeter<'a> {
    outline: &'a [Vec2],
    /// How far round each corner is, and 1 at the end.
    corners: Vec<f32>,
}

impl<'a> Perimeter<'a> {
    fn new(outline: &'a [Vec2]) -> Self {
        let mut corners = vec![0.0];
        let mut length = 0.0;
        for index in 0..outline.len() {
            length += outline[index].distance(outline[(index + 1) % outline.len()]);
            corners.push(length);
        }
        for corner in &mut corners {
            *corner /= length;
        }
        Self { outline, corners }
    }

    fn length(&self) -> f32 {
        (0..self.outline.len())
            .map(|index| {
                self.outline[index].distance(self.outline[(index + 1) % self.outline.len()])
            })
            .sum()
    }

    fn at(&self, round: f32) -> Vec2 {
        let count = self.outline.len();
        let edge = (self.corners.partition_point(|&corner| corner <= round) - 1).min(count - 1);
        let (from, to) = (self.corners[edge], self.corners[edge + 1]);
        let along = (round - from) / (to - from).max(1e-9);
        self.outline[edge].lerp(self.outline[(edge + 1) % count], along)
    }
}

/// About how long (m) the edges of a procedural rock's triangles are: the icosahedron it
/// starts from is subdivided more the bigger the rock, so facets have straighter edges on
/// big rocks and small rocks stay cheap. Up to `ROCK_MAX_SUBDIVISIONS`.
const ROCK_EDGE_LENGTH: f32 = 0.8;
/// 10 (n + 1)² + 2 vertices, so about 1500 on the biggest rocks: their chips stay below
/// a millisecond to carve.
const ROCK_MAX_SUBDIVISIONS: usize = 11;
/// How close to a corner of the outline a vertex moves onto it, as a share of the distance
/// between vertices: not quite half, so no two neighbours do.
const CORNER_PULL: f32 = 0.45;
/// Latitude band (sine of the angle) around the equator that forms the rock's side: its
/// vertices sit on the outline, so the silhouette is the outline.
const ROCK_SIDE_BAND: f32 = 0.2;

/// The rock over its [`RockPlan`]: an icosphere stretched to the outline sideways and to
/// the rock's height vertically, swollen by a few broad lumps and sliced by facets. A band
/// around its equator lies on the outline, with a vertex on each corner, so seen from above
/// its silhouette is the outline; the lumps and facets above and below only ever dent
/// inwards. Its vertices are spread evenly along the outline rather than by angle, so a
/// splinter's long sides and a bay's walls get their share.
///
/// The star sits only 7° above the plane, so every bump on a rock's top throws a shadow
/// several times its height: the shape keeps to a few broad swells and flat facets, and
/// the client draws the finer detail, which throws none.
pub(crate) fn procedural_rock(
    family: RockFamily,
    seed: u64,
    radius: f32,
) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let plan = RockPlan::new(family, seed, radius);
    let perimeter = Perimeter::new(&plan.outline);
    let style = family.surface();
    let half_height = plan.height * 0.5;
    let lumps = Fbm::<Perlin>::new(seed as u32).set_octaves(2);
    let mut rng = ChaCha8Rng::seed_from_u64(seed ^ FACET_SEED);
    let caps = [
        Cap::new(&mut rng, family, &plan),
        Cap::new(&mut rng, family, &plan),
    ];
    let blend = style.facet_blend * half_height;
    // An icosahedron has five edges round its equator, each split into `subdivisions + 1`.
    // Bays have many corners, each of which needs a vertex, on small rocks too.
    let is_concave = !is_convex(&plan.outline);
    let least = if is_concave { 6 } else { 4 };
    let subdivisions = ((perimeter.length() * 0.22 / ROCK_EDGE_LENGTH).ceil() as usize)
        .clamp(least, ROCK_MAX_SUBDIVISIONS + 1)
        - 1;
    let (directions, triangles) = unit_icosphere(subdivisions);
    // How far round the outline each vertex is. One close to a corner moves onto it, at
    // every height, so corners run up the rock's side instead of sticking out of it.
    let spacing = 1.0 / (5 * (subdivisions + 1)) as f32;
    let round_of = |direction: Vec3| {
        let round = direction.truncate().to_angle().rem_euclid(TAU) / TAU;
        perimeter
            .corners
            .iter()
            .copied()
            .find(|corner| (round - corner).abs() < CORNER_PULL * spacing)
            .unwrap_or(round)
    };

    let mut positions: Vec<Vec3> = directions
        .iter()
        .map(|&direction| {
            let latitude = direction.z.abs();
            // Full width throughout the side band, then narrowing like a sphere from its
            // equator, so the side turns into the top without a ledge.
            let band_angle = ROCK_SIDE_BAND.asin();
            let angle_above_band =
                (latitude.asin() - band_angle).max(0.0) / (FRAC_PI_2 - band_angle) * FRAC_PI_2;
            let width = angle_above_band.cos().max(0.0).powf(style.rim);
            // Lumps and facets fade in away from the side band, which stays on the outline.
            let lumpiness = smoothstep(ROCK_SIDE_BAND, ROCK_SIDE_BAND + 0.35, latitude);
            let to_outline = perimeter.at(round_of(direction)) - plan.heart;
            let heading = to_outline.normalize_or_zero() * (1.0 - latitude * latitude).sqrt();
            let lump = lumps.get((heading.extend(direction.z) * 0.9).as_dvec3().to_array()) as f32;
            let dent = 1.0 - 0.12 * lumpiness * (lump * 0.5 + 0.5);
            let inwards = width * dent;
            let offset = to_outline * inwards;
            let swollen = latitude * half_height * (1.0 + style.lumps * lumpiness * lump);
            // Never below the top of the side band: a facet that dipped lower would leave a rim
            // standing around the rock. Hardly rising, so it stays in the shadow of the rest.
            let least = latitude.min(ROCK_SIDE_BAND) + 0.1 * (latitude - ROCK_SIDE_BAND).max(0.0);
            let cap = &caps[usize::from(direction.z < 0.0)];
            let bow = FACET_BOW * half_height * inwards * inwards;
            let faceted = smooth_min(cap.height_at(offset, blend) - bow, swollen, blend);
            let height = -smooth_min(
                -(swollen + (faceted - swollen) * lumpiness),
                -least * half_height,
                0.2 * lumpiness * half_height,
            );
            (plan.heart + offset).extend((height * plan.height_share(offset)).copysign(direction.z))
        })
        .collect();

    // The vertex on the side band nearest each corner moves onto it, so the silhouette's
    // corners are sharp instead of cut off between two vertices.
    let mut on_side: Vec<(usize, f32)> = directions
        .iter()
        .enumerate()
        .filter(|(_, direction)| direction.z.abs() <= ROCK_SIDE_BAND)
        .map(|(index, &direction)| (index, round_of(direction)))
        .collect();
    for (&corner, &corner_round) in plan.outline.iter().zip(&perimeter.corners) {
        let distance = |round: f32| {
            let apart = (round - corner_round).abs();
            apart.min(1.0 - apart)
        };
        let nearest = (0..on_side.len())
            .min_by(|&a, &b| distance(on_side[a].1).total_cmp(&distance(on_side[b].1)));
        if let Some(nearest) = nearest {
            let (index, _) = on_side.swap_remove(nearest);
            positions[index] = corner.extend(positions[index].z);
        }
    }
    (positions, triangles)
}

/// Salts a rock's seed for its facets, so they don't follow its outline's random numbers.
const FACET_SEED: u64 = 0x5eed_fac7;

/// How much a facet bows out, as a share of the half height at the rock's outline: enough
/// that its shading varies across it (a dead flat face in shadow reads as flat shading),
/// too little to throw shadows of its own.
const FACET_BOW: f32 = 0.25;

/// The faces cut into a rock's top or bottom, like the cleavage faces of a broken stone:
/// gently bowed planes whose heights the cap may not rise above.
struct Cap {
    facets: Vec<Facet>,
}

/// A plane over the rock's top: `level` high over its heart, falling by `slope` per metre
/// (a gradient in the plane).
struct Facet {
    level: f32,
    slope: Vec2,
}

impl Cap {
    fn new(rng: &mut ChaCha8Rng, family: RockFamily, plan: &RockPlan) -> Self {
        let half_height = plan.height * 0.5;
        // From `level` over the heart down to `edge` at the outline, `angle` from the axis.
        let facet = |angle: f32, level: f32, edge: f32| {
            let direction = Vec2::from_angle(angle).rotate(plan.axis);
            Facet {
                level: half_height * level,
                slope: direction * half_height * (level - edge) / plan.extent(direction).max(1e-6),
            }
        };
        let any_angle = 0.0..TAU;
        let facets = match family {
            // Four to seven tilted faces around the cap, each falling towards one side, and
            // sometimes a flat table over the middle.
            RockFamily::Boulder | RockFamily::Twin | RockFamily::Bitten => {
                let count = rng.random_range(4..=7);
                let turn = rng.random_range(any_angle.clone());
                let mut facets: Vec<Facet> = (0..count)
                    .map(|index| {
                        let angle = turn
                            + (index as f32 + rng.random_range(-0.3..0.3)) / count as f32 * TAU;
                        facet(
                            angle,
                            rng.random_range(0.85..1.1),
                            rng.random_range(-0.1..0.5),
                        )
                    })
                    .collect();
                if rng.random_bool(0.5) {
                    let level = rng.random_range(0.7..0.9);
                    facets.push(facet(rng.random_range(any_angle), level, level - 0.08));
                }
                facets
            }
            // A roof: two long faces that meet in a ridge, and one falling to either end.
            RockFamily::Splinter => [
                (FRAC_PI_2, -0.1..0.15),
                (-FRAC_PI_2, -0.1..0.15),
                (0.0, 0.1..0.35),
                (PI, 0.3..0.6),
            ]
            .into_iter()
            .map(|(angle, edge)| {
                facet(
                    angle + rng.random_range(-0.12..0.12),
                    rng.random_range(0.9..1.1),
                    rng.random_range(edge),
                )
            })
            .collect(),
            // One table, a little tilted.
            RockFamily::Slab => {
                let level = rng.random_range(0.75..0.85);
                vec![facet(rng.random_range(any_angle), level, level - 0.15)]
            }
            // One big tilted face, and two that break off towards the other side.
            RockFamily::Block => {
                let turn = rng.random_range(any_angle);
                vec![
                    facet(turn, 0.85, rng.random_range(0.35..0.6)),
                    facet(
                        turn + rng.random_range(1.8..2.6),
                        1.0,
                        rng.random_range(0.2..0.5),
                    ),
                    facet(
                        turn - rng.random_range(1.8..2.6),
                        1.05,
                        rng.random_range(0.2..0.5),
                    ),
                ]
            }
        };
        Self { facets }
    }

    /// The highest the cap may rise at `offset` from the heart, the facets blended into
    /// each other over about `blend`.
    fn height_at(&self, offset: Vec2, blend: f32) -> f32 {
        self.facets
            .iter()
            .map(|facet| facet.level - facet.slope.dot(offset))
            .fold(f32::INFINITY, |lowest, height| {
                smooth_min(lowest, height, blend)
            })
    }
}

/// Vertices on the unit sphere, poles on ±Z, and outward-facing triangles of a subdivided
/// icosahedron (the same one as Bevy's `Sphere::mesh().ico()`).
fn unit_icosphere(subdivisions: usize) -> (Vec<Vec3>, Vec<[u32; 3]>) {
    let sphere = hexasphere::shapes::IcoSphere::new(subdivisions, |_| ());
    // Hexasphere's poles are on ±Y; turning a quarter about X puts them on ±Z and keeps
    // the winding.
    let directions = sphere
        .raw_points()
        .iter()
        .map(|point| Vec3::new(point.x, -point.z, point.y).normalize())
        .collect();
    let mut indices = Vec::with_capacity(sphere.indices_per_main_triangle() * 20);
    for main_triangle in 0..20 {
        sphere.get_indices(main_triangle, &mut indices);
    }
    let triangles = indices.as_chunks::<3>().0.to_vec();
    (directions, triangles)
}

/// The lower of `a` and `b`, rounded off where they are within `blend` of each other (the
/// polynomial smooth minimum); never above either.
fn smooth_min(a: f32, b: f32, blend: f32) -> f32 {
    if blend <= 0.0 || !a.is_finite() || !b.is_finite() {
        return a.min(b);
    }
    let overlap = (blend - (a - b).abs()).max(0.0) / blend;
    a.min(b) - overlap * overlap * blend * 0.25
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
