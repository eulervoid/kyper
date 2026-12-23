//! What a pilot makes of its own visibility (PLAN §7.3), and the dark places it knows to use:
//! to hide in, to fly through, to wait in for prey, to look for others in.
//!
//! It judges by what a player could know: the star's shadows, the fog, whether it just gave
//! itself away, and where the enemies are that it knows of. Never by what those really see
//! (their [`Sight`](crate::light::Sight)), so it can be wrong.

use avian2d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use super::AiConfig;
use crate::SimTick;
use crate::asteroid::{Asteroid, AsteroidShape};
use crate::concealment::{Optics, Surroundings};
use crate::fog::FogCloud;
use crate::light::LightConfig;
use crate::slice::CrossSection;

/// An enemy a pilot saw, lost or heard lately, so it takes care not to be noticed.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Suspicion {
    pub position: Vec2,
    pub until_tick: u64,
}

/// The way a pilot takes to `to`, planned until `until_tick`: by `via` if that keeps it out
/// of the light.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub(super) struct QuietWay {
    to: Vec2,
    pub via: Option<Vec2>,
    until_tick: u64,
}

impl QuietWay {
    /// Whether it still leads from `here` to `to`.
    pub fn holds(&self, here: Vec2, to: Vec2, tick: SimTick) -> bool {
        tick.0 < self.until_tick
            && self.to.distance(to) < 8.0
            && self.via.is_none_or(|via| via.distance(here) > 5.0)
    }
}

/// Concealment (0..1) from which a place counts as dark: a star shadow or thick fog.
const DARK: f32 = 0.7;
/// A pilot reckons that enemies see this many times as far as they do, to be sure.
const CAUTION: f32 = 1.2;
/// Every how many metres a pilot looks at how dark a way is.
const STEP: f32 = 4.0;
/// How far ahead (m) it plans its way through the dark.
const PLANNED: f32 = 80.0;
/// How long (ticks) it keeps to a way before it looks again.
const KEEP_WAY_TICKS: u64 = 64;

/// Where it is dark, and who could see a ship there.
#[derive(SystemParam)]
pub(super) struct HidingPlaces<'w, 's> {
    tick: Res<'w, SimTick>,
    config: Res<'w, AiConfig>,
    light_config: Res<'w, LightConfig>,
    surroundings: Surroundings<'w, 's>,
    spatial: SpatialQuery<'w, 's>,
    sections: Query<'w, 's, (), With<CrossSection>>,
    rocks: Query<'w, 's, (&'static Position, &'static AsteroidShape), With<Asteroid>>,
    fog_clouds: Query<'w, 's, &'static FogCloud>,
}

impl HidingPlaces<'_, '_> {
    /// The rocks big enough to hide behind (centre, radius).
    pub fn cover(&self) -> impl Iterator<Item = (Vec2, f32)> {
        self.rocks.iter().filter_map(|(position, shape)| {
            let radius = shape
                .vertices
                .iter()
                .map(|vertex| vertex.length())
                .fold(0.0, f32::max);
            (radius >= self.config.cover_radius).then_some((position.0, radius))
        })
    }

    /// How hidden (0..1) a quiet ship without lights is at `point`, wherever it is seen from.
    pub fn concealment_at(&self, point: Vec2) -> f32 {
        let cover = self
            .surroundings
            .cover(point, false, &SpatialQueryFilter::default());
        self.surroundings.config.concealment(&cover, 0.0)
    }

    pub fn is_dark(&self, point: Vec2) -> bool {
        self.concealment_at(point) >= DARK
    }

    /// Whether a ship at `observer` could see a pilot at `point` that shows no lights, and is
    /// `exposed` by something it did or not.
    pub fn could_see(&self, observer: Vec2, point: Vec2, exposed: bool) -> bool {
        let distance = observer.distance(point);
        // Everyone's eyes are as good as the pilot's own.
        let eyes = Optics {
            range: self.light_config.ship_sight_range * CAUTION,
        };
        if distance <= self.light_config.sensor_radius * CAUTION {
            return true;
        }
        if distance > eyes.range {
            return false;
        }
        let filter = SpatialQueryFilter::default();
        let cover = self.surroundings.cover(point, exposed, &filter);
        let concealment = self.surroundings.concealment(&cover, observer, point);
        distance <= eyes.reach(concealment) && !self.surroundings.blocked(observer, point, &filter)
    }

    /// Whether a ship at `observer` could see a quiet pilot anywhere on the straight way
    /// between two points.
    pub fn could_see_on_the_way(&self, observer: Vec2, from: Vec2, to: Vec2) -> bool {
        points_between(from, to).any(|point| self.could_see(observer, point, false))
    }

    /// Whether something stands between two points.
    pub fn blocked(&self, from: Vec2, to: Vec2) -> bool {
        self.surroundings
            .blocked(from, to, &SpatialQueryFilter::default())
    }

    /// The dark places within `range` of `around`: in the rocks' shadows and in thick fog.
    pub fn dark_spots(&self, around: Vec2, range: f32) -> Vec<Vec2> {
        let shadow_direction = -self.light_config.star_direction(*self.tick);
        let shadows = self.cover().flat_map(|(rock, radius)| {
            // Right behind the rock, and farther down the shadow.
            [self.config.hide_standoff, self.config.hide_standoff + 8.0]
                .map(|standoff| rock + shadow_direction * (radius + standoff))
        });
        let fog = self
            .fog_clouds
            .iter()
            .flat_map(|cloud| cloud.blobs().iter().map(|blob| blob.center));
        shadows
            .chain(fog)
            .filter(|spot| spot.distance(around) <= range && self.is_dark(*spot))
            .collect()
    }

    /// Plans the way from `here` to `to`: by a place to the side if the way through it is
    /// darker by enough to make up for its length. A lit metre counts as `light_cost` more
    /// metres, one that an enemy at one of `watchers` could see the pilot on, twice that on
    /// top. `last` is the way it took so far, which it keeps to unless another is clearly
    /// better.
    pub fn quiet_way(
        &self,
        here: Vec2,
        to: Vec2,
        watchers: &[Vec2],
        light_cost: f32,
        last: Option<QuietWay>,
    ) -> QuietWay {
        let ahead = (to - here).clamp_length_max(PLANNED);
        let target = here + ahead;
        let side = ahead.perp();
        let cost = |from: Vec2, to: Vec2| {
            let points = points_between(from, to);
            let count = points.len();
            let light: f32 = points
                .map(|point| {
                    let watched = watchers
                        .iter()
                        .any(|&watcher| self.could_see(watcher, point, false));
                    1.0 - self.concealment_at(point) + if watched { 2.0 } else { 0.0 }
                })
                .sum();
            from.distance(to) * (1.0 + light_cost * light / count as f32)
        };
        let kept = last.and_then(|way| way.via).filter(|via| {
            // Not one it passed.
            (*via - here).dot(ahead) > 0.0 && via.distance(here) > 5.0
        });
        let others = [0.35, 0.65].into_iter().flat_map(|along| {
            [0.12, -0.12, 0.25, -0.25].map(|across| here + ahead * along + side * across)
        });
        let direct = cost(here, target);
        let via = kept
            .map(|via| (via, 0.9))
            .into_iter()
            .chain(others.map(|via| (via, 1.0)))
            // The detour alone may rule it out already.
            .filter(|(via, _)| here.distance(*via) + via.distance(target) < direct)
            .filter(|(via, _)| self.is_clear(here, *via) && self.is_clear(*via, target))
            .map(|(via, bias)| (via, (cost(here, via) + cost(via, target)) * bias))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .filter(|(_, cost)| *cost < direct * 0.95)
            .map(|(via, _)| via);
        QuietWay {
            to,
            via,
            until_tick: self.tick.0 + KEEP_WAY_TICKS,
        }
    }

    /// Whether a ship can fly straight from one point to the other.
    fn is_clear(&self, from: Vec2, to: Vec2) -> bool {
        let Ok(direction) = Dir2::new(to - from) else {
            return true;
        };
        self.spatial
            .cast_shape_predicate(
                &Collider::circle(2.0),
                from,
                0.0,
                direction,
                // It may start right next to the rock it worked at.
                &ShapeCastConfig {
                    ignore_origin_penetration: true,
                    ..ShapeCastConfig::from_max_distance(from.distance(to))
                },
                &SpatialQueryFilter::default(),
                &|body| self.sections.contains(body),
            )
            .is_none()
    }
}

/// Points on the straight way between two points, `STEP` apart or closer.
fn points_between(from: Vec2, to: Vec2) -> impl ExactSizeIterator<Item = Vec2> {
    let steps = (from.distance(to) / STEP).ceil().max(1.0) as usize;
    (1..steps + 1).map(move |step| from.lerp(to, step as f32 / steps as f32))
}
