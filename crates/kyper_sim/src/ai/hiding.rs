//! What a pilot makes of its own visibility (PLAN §7.3), and the dark places it knows to use:
//! to hide in, to fly through, to wait in for prey, to look for others in.
//!
//! It judges by what a player could know: the star's shadows, the fog, whether it just gave
//! itself away, and where the enemies are that it knows of. Never by what those really see
//! (their [`Sight`](crate::light::Sight)), so it can be wrong.

use std::cell::LazyCell;

use avian2d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use super::AiConfig;
use crate::SimTick;
use crate::asteroid::{Asteroid, AsteroidShape};
use crate::concealment::{Cover, Optics, Surroundings};
use crate::fog::FogCloud;
use crate::light::LightConfig;
use crate::slice::CrossSection;

/// An enemy a pilot saw, lost or heard lately, so it takes care not to be noticed.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Suspicion {
    pub position: Vec2,
    pub until_tick: u64,
}

/// Drops the suspicions that ran out and adds the enemies `noticed` just now, each in place
/// of what it knew of an enemy about there.
pub(super) fn update_suspicions(
    suspicions: &mut Vec<Suspicion>,
    noticed: impl Iterator<Item = Vec2>,
    tick: SimTick,
    config: &AiConfig,
) {
    /// As far (m) as an enemy gets between two times a pilot notices it.
    const SAME_ENEMY: f32 = 25.0;
    suspicions.retain(|suspicion| tick.0 < suspicion.until_tick);
    for position in noticed {
        suspicions.retain(|known| known.position.distance(position) > SAME_ENEMY);
        suspicions.push(Suspicion {
            position,
            until_tick: tick.0 + config.suspicion_ticks as u64,
        });
    }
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
            let radius = shape.reach();
            (radius >= self.config.cover_radius).then_some((position.0, radius))
        })
    }

    /// What hides a ship without lights at `point`, `exposed` by something it did or not.
    fn cover_at(&self, point: Vec2, exposed: bool) -> Cover {
        self.surroundings
            .cover(point, exposed, &SpatialQueryFilter::default())
    }

    pub fn is_dark(&self, point: Vec2) -> bool {
        let cover = self.cover_at(point, false);
        self.surroundings.config.concealment(&cover, 0.0) >= DARK
    }

    /// Whether a ship at `observer` could see a pilot at `point` that shows no lights, and is
    /// `exposed` by something it did or not.
    pub fn could_see(&self, observer: Vec2, point: Vec2, exposed: bool) -> bool {
        self.could_see_through(observer, point, || self.cover_at(point, exposed))
    }

    /// Whether a ship at `observer` could see a pilot at `point` with `cover`, which is worked
    /// out only if the distance doesn't settle it.
    fn could_see_through(
        &self,
        observer: Vec2,
        point: Vec2,
        cover: impl FnOnce() -> Cover,
    ) -> bool {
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
        let concealment = self.surroundings.concealment(&cover(), observer, point);
        distance <= eyes.reach(concealment) && !self.blocked(observer, point)
    }

    /// Whether a ship at `observer` could see a quiet pilot anywhere on the straight way
    /// between two points.
    pub fn could_see_on_the_way(&self, observer: Vec2, from: Vec2, to: Vec2) -> bool {
        points_between(from, to).any(|point| self.could_see(observer, point, false))
    }

    /// Whether none of the enemies a pilot `minds` could see it at `point`.
    pub fn is_hidden_from_all(&self, minds: &[Suspicion], point: Vec2, exposed: bool) -> bool {
        let cover = LazyCell::new(|| self.cover_at(point, exposed));
        !minds
            .iter()
            .any(|suspicion| self.could_see_through(suspicion.position, point, || *cover))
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

    /// Where a ship lost at `lead`, flying at `heading`, may be hiding from a pilot at
    /// `here`: the likeliest place that isn't near one of those `searched`. Dark places and
    /// the far sides of rocks near the lead, those along its course and near the pilot first.
    pub fn next_place_to_search(
        &self,
        here: Vec2,
        lead: Vec2,
        heading: Vec2,
        searched: &[Vec2],
    ) -> Option<Vec2> {
        /// A look at one place takes in this much (m) around it.
        const LOOKED_AT: f32 = 10.0;
        /// How far ahead (s) of the lead it may have got, at its old speed.
        const LEAD_SECS: f32 = 1.5;
        let range = self.config.search_radius;
        let far_sides = self.cover().filter_map(|(rock, radius)| {
            let out = (rock - here).normalize_or_zero();
            let spot = rock + out * (radius + self.config.hide_standoff);
            (spot.distance(lead) <= range).then_some(spot)
        });
        let expected = lead + heading * LEAD_SECS;
        let cost = |spot: Vec2| spot.distance(expected) + 0.5 * spot.distance(here);
        self.dark_spots(lead, range)
            .into_iter()
            .chain(far_sides)
            .filter(|spot| {
                searched
                    .iter()
                    .all(|place| place.distance(*spot) > LOOKED_AT)
            })
            .min_by(|a, b| cost(*a).total_cmp(&cost(*b)))
    }

    /// Plans the way from `here` to `to`: by places to the side if the way through them is
    /// darker by enough to make up for its length. A lit metre counts as `light_cost` more
    /// metres, one that one of the `watchers` could see the pilot on, twice that on
    /// top. `last` is the way it took so far, which it keeps to unless another is clearly
    /// better.
    pub fn quiet_way(
        &self,
        here: Vec2,
        to: Vec2,
        watchers: &[Suspicion],
        light_cost: f32,
        last: Option<QuietWay>,
    ) -> QuietWay {
        let ahead = (to - here).clamp_length_max(PLANNED);
        let target = here + ahead;
        let side = ahead.perp();
        let direct = self
            .cost_below(f32::INFINITY, &[here, target], watchers, light_cost)
            .unwrap_or(f32::INFINITY);
        let kept = last.and_then(|way| way.via).filter(|via| {
            // Not one it passed.
            (*via - here).dot(ahead) > 0.0 && via.distance(here) > 5.0
        });
        // Alongside the direct way for a part of it, to follow a shadow or stay out of
        // someone's sight, or by one of the dark places about.
        let alongside = [(0.15, 0.5), (0.15, 0.85), (0.5, 0.85)]
            .into_iter()
            .flat_map(|(enter, leave)| {
                [0.12, -0.12, 0.25, -0.25].map(|across| {
                    let aside = here + side * across;
                    (aside + ahead * enter, aside + ahead * leave)
                })
            });
        let by_dark_spot = self
            .dark_spots(here.midpoint(target), ahead.length() * 0.5)
            .into_iter()
            .map(|spot| (spot, spot));
        let ways = kept
            .map(|via| ((via, via), 0.9))
            .into_iter()
            .chain(alongside.chain(by_dark_spot).map(|way| (way, 1.0)));
        let mut via = None;
        let mut least = direct * 0.97;
        for ((enter, leave), bias) in ways {
            // The detour alone may rule it out already.
            let length = here.distance(enter) + enter.distance(leave) + leave.distance(target);
            if length >= direct || length * bias >= least {
                continue;
            }
            let is_clear = self.is_clear(here, enter)
                && self.is_clear(enter, leave)
                && self.is_clear(leave, target);
            if !is_clear {
                continue;
            }
            let way = [here, enter, leave, target];
            if let Some(cost) = self.cost_below(least / bias, &way, watchers, light_cost) {
                via = Some(enter);
                least = cost * bias;
            }
        }
        QuietWay {
            to,
            via,
            until_tick: self.tick.0 + KEEP_WAY_TICKS,
        }
    }

    /// What the way along `stops` costs ([`Self::quiet_way`]), if that is less than `limit`. It
    /// looks no further along the way once it isn't.
    fn cost_below(
        &self,
        limit: f32,
        stops: &[Vec2],
        watchers: &[Suspicion],
        light_cost: f32,
    ) -> Option<f32> {
        let mut total = 0.0;
        for leg in stops.windows(2) {
            let (from, to) = (leg[0], leg[1]);
            let length = from.distance(to);
            if length == 0.0 {
                continue;
            }
            let points = points_between(from, to);
            let count = points.len() as f32;
            let mut light = 0.0;
            let mut cost = length;
            for point in points {
                let cover = self.cover_at(point, false);
                let watched = watchers
                    .iter()
                    .any(|watcher| self.could_see_through(watcher.position, point, || cover));
                light += 1.0 - self.surroundings.config.concealment(&cover, 0.0)
                    + if watched { 2.0 } else { 0.0 };
                cost = length * (1.0 + light_cost * light / count);
                if total + cost >= limit {
                    return None;
                }
            }
            total += cost;
        }
        Some(total)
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
