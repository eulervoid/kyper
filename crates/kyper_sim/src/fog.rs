//! Fog clouds (PLAN §7.4): patches of fog in the plane, placed when a match starts and
//! always visible. They conceal what is in them or behind them (PLAN §7.3): the sim reads
//! their analytic shape, a few soft blobs, at a point ([`FogCloud::density_at`]) and along a
//! line of sight ([`FogCloud::density_along`]). The client draws them as a volume lit by the
//! light field and adds drifting detail of its own.

use std::f32::consts::TAU;
use std::ops::{Range, RangeInclusive};

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, ArenaPart};
use crate::asteroid::{AsteroidFieldConfig, AsteroidShape};
use crate::extraction_zone::ExtractionZone;
use crate::match_loop::MatchState;
use crate::megastructure::MegastructureFootprint;
use crate::mine::{Harm, hazard_spots};
use crate::rng::SimRng;

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct FogConfig {
    /// Clouds per match, at random between these. The first lies by a tall rock, so its
    /// shadow cuts through the fog; the others in open space.
    pub min_clouds: usize,
    pub max_clouds: usize,
    /// Cloud centres in open space lie at least this far (m) from each other and from the
    /// first cloud, so clouds stay apart.
    pub spacing: f32,
    /// Rocks at least this tall (m) are the ones the first cloud lies by.
    pub min_rock_height: f32,
}

impl Default for FogConfig {
    fn default() -> Self {
        Self {
            min_clouds: 2,
            max_clouds: 3,
            spacing: 100.0,
            min_rock_height: 4.0,
        }
    }
}

/// What a cloud looks like, picked from the seed: its blobs' layout, and (on the client)
/// how wispy its edge is.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FogKind {
    /// A big round cloud, thick in the middle, billowing at its edge: about 60–80 m across.
    Heap,
    /// A long bank along a gentle curve, thickest in the middle and tapering to its ends:
    /// about 85–130 m long and 30 m wide.
    Bank,
    /// A small, dense patch: about 30–40 m across.
    Patch,
    /// A wide, thin, wispy veil, a little stretched: about 75–105 m across.
    Veil,
    /// A ship's smoke ([`crate::smoke`]): a small, dense ball, about 20 m across, there
    /// for a few seconds. Never placed with the match.
    Smoke,
    /// Gas out of a rock ([`crate::gas`]): a puff a few metres across or a plume of up to about
    /// 25 m, which drifts, spreads and thins out within seconds. Never placed with the match.
    Gas,
}

impl FogKind {
    const ALL: [Self; 4] = [Self::Heap, Self::Bank, Self::Patch, Self::Veil];

    /// The blobs of a cloud of this kind around `center`, at full strength.
    pub(crate) fn blobs(self, rng: &mut SimRng, center: Vec2) -> Vec<FogBlob> {
        let heading = Vec2::from_angle(rng.random_range(0.0..TAU));
        match self {
            Self::Bank => {
                let count = rng.random_range(7..=FogCloud::MAX_BLOBS);
                let length = rng.random_range(80.0..110.0f32);
                // How far the middle bows out sideways from the line between the ends.
                let bow = rng.random_range(-15.0..15.0f32);
                (0..count)
                    .map(|index| {
                        // -1 at one end, 1 at the other.
                        let along = index as f32 / (count - 1) as f32 * 2.0 - 1.0;
                        let jitter =
                            Vec2::new(rng.random_range(-3.0..3.0), rng.random_range(-4.0..4.0));
                        let offset =
                            Vec2::new(along * length * 0.5, bow * (1.0 - along * along)) + jitter;
                        let taper = 1.0 - 0.45 * along.abs();
                        FogBlob {
                            center: center + heading.rotate(offset),
                            radius: rng.random_range(13.0..18.0) * taper,
                            density: rng.random_range(0.55..0.9) * (0.6 + 0.4 * taper),
                        }
                    })
                    .collect()
            }
            Self::Heap => clump(
                rng,
                center,
                heading,
                6..=9,
                14.0..22.0,
                22.0,
                0.7..1.0,
                0.65..1.0,
            ),
            Self::Patch => clump(
                rng,
                center,
                heading,
                3..=5,
                9.0..13.0,
                9.0,
                0.6..1.0,
                0.9..1.0,
            ),
            Self::Veil => clump(
                rng,
                center,
                heading,
                7..=10,
                17.0..25.0,
                34.0,
                0.4..0.7,
                0.3..0.5,
            ),
            Self::Smoke => clump(
                rng,
                center,
                heading,
                4..=5,
                6.0..9.0,
                6.0,
                0.8..1.0,
                0.9..1.0,
            ),
            // Reaching 1 m or so: a plume is as big as its gas makes it.
            Self::Gas => clump(
                rng,
                center,
                heading,
                4..=6,
                0.4..0.6,
                0.5,
                0.7..1.0,
                0.6..0.9,
            ),
        }
    }
}

/// A clump of blobs around `center`: the first, largest, on it, so the cloud has a core
/// there; the others scattered within `spread` (m), squashed across `heading` by `aspect`,
/// so the clump is a little stretched.
#[expect(clippy::too_many_arguments)]
fn clump(
    rng: &mut SimRng,
    center: Vec2,
    heading: Vec2,
    count: RangeInclusive<usize>,
    radius: Range<f32>,
    spread: f32,
    aspect: Range<f32>,
    density: Range<f32>,
) -> Vec<FogBlob> {
    let count = rng.random_range(count);
    let aspect = rng.random_range(aspect);
    (0..count)
        .map(|index| {
            let offset = if index == 0 {
                Vec2::ZERO
            } else {
                let unit = Vec2::from_angle(rng.random_range(0.0..TAU))
                    * rng.random_range(0.3..1.0f32).sqrt();
                heading.rotate(Vec2::new(unit.x, unit.y * aspect)) * spread
            };
            let radius = if index == 0 {
                radius.end
            } else {
                rng.random_range(radius.clone())
            };
            FogBlob {
                center: center + offset,
                radius,
                density: rng.random_range(density.clone()),
            }
        })
        .collect()
}

/// A cloud of fog: soft blobs that merge into one. One placed with the match never moves or
/// changes; smoke thickens and thins out, and gas drifts and spreads too.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct FogCloud {
    kind: FogKind,
    blobs: Vec<FogBlob>,
}

/// One blob of a [`FogCloud`]: thickest at its centre, thinning out to nothing at its radius.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct FogBlob {
    /// World position (m).
    pub center: Vec2,
    /// Where it thins out to nothing (m).
    pub radius: f32,
    /// How thick it is at its centre (0..1).
    pub density: f32,
}

impl FogBlob {
    /// How thick this blob is at `point` (0..`density`): `density · (1 − r²/R²)³`, a smooth
    /// bump, flat at the centre and thinning out slowly towards its radius, so blobs merge
    /// without creases and the cloud has no visible rim.
    pub fn density_at(&self, point: Vec2) -> f32 {
        let reach = (point.distance_squared(self.center) / (self.radius * self.radius)).min(1.0);
        self.density * (1.0 - reach).powi(3)
    }

    /// The density integrated along the segment from `from` to `to` (density × m), in
    /// closed form: a polynomial along any line through the blob. (The same in
    /// `light_field.wesl` on the client.)
    pub fn density_along(&self, from: Vec2, to: Vec2) -> f32 {
        let length = from.distance(to);
        if length < 1e-6 {
            return 0.0;
        }
        let direction = (to - from) / length;
        // Along the line, measured from the point nearest the centre.
        let nearest = (self.center - from).dot(direction);
        let miss_squared = (from + direction * nearest).distance_squared(self.center);
        let half_chord_squared = self.radius * self.radius - miss_squared;
        if half_chord_squared <= 0.0 {
            return 0.0;
        }
        let half_chord = half_chord_squared.sqrt();
        let start = (-nearest).clamp(-half_chord, half_chord);
        let end = (length - nearest).clamp(-half_chord, half_chord);
        // Along the line, 1 − r²/R² = (w² − x²)/R², with w the half chord; this is the
        // antiderivative of (w² − x²)³.
        let w2 = half_chord_squared;
        let antiderivative = |x: f32| {
            let x2 = x * x;
            x * (w2 * w2 * w2 - x2 * (w2 * w2 - x2 * (0.6 * w2 - x2 / 7.0)))
        };
        let r6 = self.radius.powi(6);
        self.density * (antiderivative(end) - antiderivative(start)) / r6
    }
}

impl FogCloud {
    /// Most blobs a cloud has: the client's fog material holds this many.
    pub const MAX_BLOBS: usize = 10;

    /// A cloud of up to [`Self::MAX_BLOBS`] blobs; any more are left out.
    pub fn new(kind: FogKind, mut blobs: Vec<FogBlob>) -> Self {
        blobs.truncate(Self::MAX_BLOBS);
        Self { kind, blobs }
    }

    pub fn kind(&self) -> FogKind {
        self.kind
    }

    pub fn blobs(&self) -> &[FogBlob] {
        &self.blobs
    }

    /// How thick the fog is at `point` (0..1): the blobs added up, eased into 1 (see
    /// [`saturate_density`]).
    pub fn density_at(&self, point: Vec2) -> f32 {
        saturate_density(self.blobs.iter().map(|blob| blob.density_at(point)).sum())
    }

    /// The density integrated along the segment from `from` to `to` (density × m): the
    /// blobs' integrals added up. Where blobs overlap, this can count more than the
    /// [`Self::density_at`] cap of 1 lets through; the blobs are thin enough that it rarely
    /// matters.
    pub fn density_along(&self, from: Vec2, to: Vec2) -> f32 {
        self.blobs
            .iter()
            .map(|blob| blob.density_along(from, to))
            .sum()
    }

    /// The smallest rectangle outside which the fog is 0.
    pub fn bounds(&self) -> Rect {
        self.blobs
            .iter()
            .map(|blob| Rect::from_center_half_size(blob.center, Vec2::splat(blob.radius)))
            .reduce(|bounds, blob| bounds.union(blob))
            .unwrap_or_default()
    }
}

/// Blob densities added up, eased into 1 instead of cut off there: unchanged up to
/// `1 − KNEE`, then a parabola that meets 1 flat at `1 + KNEE`. A hard cap left a crease
/// where the sum crossed 1, which showed as a ring inside dense clouds. (The same in
/// `fog_material.wesl` on the client.)
fn saturate_density(sum: f32) -> f32 {
    const KNEE: f32 = 0.5;
    let over = (sum - (1.0 - KNEE)).clamp(0.0, 2.0 * KNEE);
    sum.min(1.0 + KNEE) - over * over / (4.0 * KNEE)
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<FogConfig>()
        .register_type::<FogCloud>()
        .init_resource::<FogConfig>();
}

/// The match's fog clouds: the first by a tall rock outside the spawn area, the others at
/// spots clear of rocks, each of a kind picked at random. Authoritative; runs when a match
/// starts, after the asteroid field.
pub(crate) fn place_fog(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<FogConfig>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    asteroids: Query<(&Position, &AsteroidShape)>,
    footprint: Res<MegastructureFootprint>,
    zones: Query<&ExtractionZone>,
) {
    let count = rng.random_range(config.min_clouds..=config.max_clouds.max(config.min_clouds));
    if count == 0 {
        return;
    }
    let mut centers = Vec::new();
    let mut tall_rocks: Vec<(Vec2, f32)> = asteroids
        .iter()
        .filter(|(position, shape)| {
            shape.height >= config.min_rock_height
                && position.0.length() > field.spawn_clearance + CORE_RADIUS
        })
        .map(|(position, shape)| {
            let radius = shape.reach();
            (position.0, radius)
        })
        .collect();
    // A query's order differs between runs (see `SimRng`); sorted, the pick repeats with the seed.
    tall_rocks.sort_by(|(a, _), (b, _)| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    if !tall_rocks.is_empty() {
        let (rock, radius) = tall_rocks[rng.random_range(0..tall_rocks.len())];
        // Beside the rock, so part of the cloud lies in its shadow and part in the open.
        let beside = rock + Vec2::from_angle(rng.random_range(0.0..TAU)) * radius;
        centers.push(arena.nearest_inside(ArenaPart::Field, beside, 0.0));
    }
    let open = hazard_spots(
        &mut rng,
        &arena,
        ArenaPart::Field,
        &field,
        &asteroids,
        &footprint,
        &zones,
        Harm::Harmless,
        &centers,
        count - centers.len(),
        CORE_RADIUS,
        config.spacing,
    );
    centers.extend(open);
    for center in centers {
        let kind = FogKind::ALL[rng.random_range(0..FogKind::ALL.len())];
        let blobs = kind.blobs(&mut rng, center);
        commands.spawn((Name::new("FogCloud"), FogCloud::new(kind, blobs)));
    }
}

/// Clouds in open space have no rock within this far (m) of their centre.
const CORE_RADIUS: f32 = 10.0;

#[cfg(test)]
mod tests {
    use super::*;

    fn cloud() -> FogCloud {
        FogCloud::new(
            FogKind::Heap,
            vec![
                FogBlob {
                    center: Vec2::ZERO,
                    radius: 10.0,
                    density: 0.8,
                },
                FogBlob {
                    center: Vec2::new(8.0, 0.0),
                    radius: 6.0,
                    density: 0.6,
                },
            ],
        )
    }

    #[test]
    fn density_is_thickest_in_the_core_and_zero_outside() {
        let cloud = cloud();
        // Past 0.5, the sum eases into 1: 0.8 reads as 0.755.
        assert!((cloud.density_at(Vec2::ZERO) - 0.755).abs() < 1e-5);
        assert!(cloud.density_at(Vec2::new(5.0, 0.0)) > cloud.density_at(Vec2::new(0.0, 5.0)));
        assert_eq!(cloud.density_at(Vec2::new(0.0, 10.0)), 0.0);
        assert_eq!(cloud.density_at(Vec2::new(30.0, 30.0)), 0.0);
        // Where blobs overlap, they add up, but never past 1.
        assert!(cloud.density_at(Vec2::new(6.0, 0.0)) <= 1.0);
        assert_eq!(saturate_density(0.3), 0.3);
        assert_eq!(saturate_density(1.5), 1.0);
        assert_eq!(saturate_density(4.0), 1.0);
    }

    #[test]
    fn density_along_matches_a_numeric_integral() {
        let cloud = cloud();
        let lines = [
            (Vec2::new(-20.0, 0.0), Vec2::new(20.0, 0.0)),
            (Vec2::new(-3.0, -15.0), Vec2::new(5.0, 2.0)),
            (Vec2::new(2.0, 1.0), Vec2::new(9.0, 3.0)),
            (Vec2::new(0.0, 12.0), Vec2::new(20.0, 12.0)),
        ];
        for (from, to) in lines {
            let steps = 20_000;
            let step = from.distance(to) / steps as f32;
            let numeric: f32 = (0..steps)
                .map(|index| {
                    let point = from.lerp(to, (index as f32 + 0.5) / steps as f32);
                    cloud
                        .blobs()
                        .iter()
                        .map(|blob| blob.density_at(point))
                        .sum::<f32>()
                        * step
                })
                .sum();
            let exact = cloud.density_along(from, to);
            assert!(
                (exact - numeric).abs() < 1e-3,
                "{from} → {to}: {exact} vs {numeric}"
            );
            // The same both ways.
            assert!((cloud.density_along(to, from) - exact).abs() < 1e-3);
        }
        // Straight through a lone blob: 32/35 × density × radius.
        let blob = cloud.blobs()[0];
        let through = blob.density_along(Vec2::new(-20.0, 0.0), Vec2::new(20.0, 0.0));
        assert!((through - 32.0 / 35.0 * 0.8 * 10.0).abs() < 1e-3);
        assert_eq!(cloud.density_along(Vec2::ZERO, Vec2::ZERO), 0.0);
    }

    #[test]
    fn bounds_cover_every_blob() {
        let bounds = cloud().bounds();
        assert_eq!(bounds.min, Vec2::new(-10.0, -10.0));
        assert_eq!(bounds.max, Vec2::new(14.0, 10.0));
    }

    #[test]
    fn every_kind_has_at_most_max_blobs_and_reaches_its_size() {
        let mut rng = SimRng::from_seed(7);
        for _ in 0..50 {
            for kind in FogKind::ALL
                .into_iter()
                .chain([FogKind::Smoke, FogKind::Gas])
            {
                let blobs = kind.blobs(&mut rng, Vec2::ZERO);
                assert!((1..=FogCloud::MAX_BLOBS).contains(&blobs.len()), "{kind:?}");
                let span = FogCloud::new(kind, blobs).bounds().size().max_element();
                let expected = match kind {
                    FogKind::Patch => 25.0..45.0,
                    FogKind::Heap => 55.0..90.0,
                    // Bounds are along the axes: a cloud stretched across them spans less.
                    FogKind::Bank => 60.0..135.0,
                    FogKind::Veil => 55.0..115.0,
                    FogKind::Smoke => 14.0..32.0,
                    FogKind::Gas => 1.2..2.3,
                };
                assert!(expected.contains(&span), "{kind:?} spans {span}");
            }
        }
    }
}
