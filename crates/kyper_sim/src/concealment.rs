//! Concealment and detection (PLAN §7.3). Being hidden is a continuous value: darkness and
//! fog each hide part of what is left to see of a target, and actions that expose it take
//! a share off. An observer sees a target when its [`Optics`], at that distance, beat the
//! target's concealment against it ([`Optics::reach`]); `update_sight` applies the rule.

use std::ops::Range;

use avian2d::prelude::*;
use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use crate::SimTick;
use crate::fog::FogCloud;
use crate::light::{LightConfig, LightSource, blocked_by_cross_section, in_star_shadow};
use crate::slice::{CrossSection, ShadowCaster};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ConcealmentConfig {
    /// Share of a target that darkness hides when no light reaches it (0..1).
    pub darkness: f32,
    /// Optical depth of the fog around a target, per unit of density there.
    pub fog_around: f32,
    /// Optical depth of the fog between observer and target, per unit of density per metre.
    pub fog_between: f32,
    /// Share of its concealment an exposed target loses (0..1).
    pub exposure_reveal: f32,
    /// An observer keeps a target it saw last tick out to this share beyond its reach, so
    /// a target on the threshold doesn't flicker in and out of view.
    pub hysteresis: f32,
    /// Ships glimpse a target in line of sight out to this multiple of their reach for it:
    /// not seen, but drawn faintly on their player's screen ([`clarity`]).
    pub glimpse_band: f32,
}

impl Default for ConcealmentConfig {
    fn default() -> Self {
        Self {
            darkness: 0.85,
            fog_around: 1.2,
            fog_between: 0.25,
            exposure_reveal: 0.75,
            hysteresis: 0.1,
            glimpse_band: 1.5,
        }
    }
}

impl ConcealmentConfig {
    /// How hidden a target with `cover` is (0 = in plain view, 1 = invisible) from an
    /// observer that looks at it through `fog_between` of fog (density × m).
    pub fn concealment(&self, cover: &Cover, fog_between: f32) -> f32 {
        let unlit = self.darkness * (1.0 - cover.light);
        let fog_depth = self.fog_around * cover.fog + self.fog_between * fog_between;
        let concealment = 1.0 - (1.0 - unlit) * (-fog_depth).exp();
        if cover.exposed {
            concealment * (1.0 - self.exposure_reveal)
        } else {
            concealment
        }
    }
}

/// What an observer sees with (PLAN §7.3). Every observer kind sets it from its config
/// when it is added; an entity with `Sight` but no `Optics` sees nothing.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct Optics {
    /// How far (m) it sees a target in plain view; less concealed targets are seen
    /// proportionally closer.
    pub range: f32,
}

impl Optics {
    /// How far (m) this observer sees a target with `concealment`.
    pub fn reach(&self, concealment: f32) -> f32 {
        self.range * (1.0 - concealment)
    }

    /// The concealment a target needs to stay hidden from this observer at `distance`:
    /// the optics beat anything less.
    pub fn threshold(&self, distance: f32) -> f32 {
        (1.0 - distance / self.range).max(0.0)
    }
}

/// How clearly an observer makes out a target in line of sight at `distance` (PLAN §7.3),
/// from 0 to 1: 1 within its `reach` for the target, falling smoothly to 0 at `band` × the
/// reach (the glimpse band's edge).
pub fn clarity(reach: f32, band: f32, distance: f32) -> f32 {
    if distance <= reach {
        return 1.0;
    }
    let band_edge = reach * band;
    if distance >= band_edge {
        return 0.0;
    }
    let t = (distance - reach) / (band_edge - reach);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// What hides a target wherever it is seen from: how dark it is, the fog it sits in and
/// whether it gave itself away. The fog in between depends on the observer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Cover {
    /// How lit it is (0..1): 1 in starlight, otherwise the light sources that reach it.
    pub light: f32,
    /// How thick the fog around it is (0..1).
    pub fog: f32,
    /// Whether its own actions expose it ([`crate::light::Exposure`]).
    pub exposed: bool,
}

/// The light and fog of the world as concealment reads them.
#[derive(SystemParam)]
pub struct Surroundings<'w, 's> {
    tick: Res<'w, SimTick>,
    light_config: Res<'w, LightConfig>,
    pub config: Res<'w, ConcealmentConfig>,
    spatial: SpatialQuery<'w, 's>,
    sections: Query<'w, 's, (), With<CrossSection>>,
    casters: Query<'w, 's, (&'static Position, &'static Rotation, &'static ShadowCaster)>,
    light_sources: Query<'w, 's, (&'static Position, &'static LightSource)>,
    fog_clouds: Query<'w, 's, &'static FogCloud>,
}

impl Surroundings<'_, '_> {
    /// How lit `point` is (0..1): 1 in starlight, otherwise the brightness of the light
    /// sources that reach it unblocked, over [`LightSource::FULL_BRIGHTNESS`]. `filter`
    /// usually excludes the thing at `point`.
    pub fn light_at(&self, point: Vec2, filter: &SpatialQueryFilter) -> f32 {
        let star = self.light_config.star_vector(*self.tick);
        if !in_star_shadow(&self.casters, star, point) {
            return 1.0;
        }
        let mut brightness = 0.0;
        for (origin, light) in &self.light_sources {
            let reaching = light.brightness_at(origin.0, point);
            if reaching > LightSource::MIN_BRIGHTNESS && !self.blocked(origin.0, point, filter) {
                brightness += reaching;
                if brightness >= LightSource::FULL_BRIGHTNESS {
                    return 1.0;
                }
            }
        }
        brightness / LightSource::FULL_BRIGHTNESS
    }

    /// How thick the fog is at `point` (0..1).
    pub fn fog_at(&self, point: Vec2) -> f32 {
        self.fog_clouds
            .iter()
            .map(|cloud| cloud.density_at(point))
            .sum::<f32>()
            .min(1.0)
    }

    /// The fog integrated along the line from `from` to `to` (density × m).
    pub fn fog_between(&self, from: Vec2, to: Vec2) -> f32 {
        self.fog_clouds
            .iter()
            .map(|cloud| cloud.density_along(from, to))
            .sum()
    }

    /// What hides a target at `point`, exposed or not, wherever it is seen from.
    pub fn cover(&self, point: Vec2, exposed: bool, filter: &SpatialQueryFilter) -> Cover {
        Cover {
            light: self.light_at(point, filter),
            fog: self.fog_at(point),
            exposed,
        }
    }

    /// How hidden a target with `cover` at `target` is from an observer at `observer`.
    pub fn concealment(&self, cover: &Cover, observer: Vec2, target: Vec2) -> f32 {
        self.config
            .concealment(cover, self.fog_between(observer, target))
    }

    /// Whether an observer at `observer` sees any of the light `light` at `origin` casts, the
    /// lamp itself in its line of sight or not: one of its lit spots within `range` (m) that
    /// nothing hides from either of them. The light is then to be seen, not its owner
    /// (PLAN §7.3).
    pub fn light_shows(
        &self,
        light: &LightSource,
        origin: Vec2,
        observer: Vec2,
        range: f32,
    ) -> bool {
        let filter = SpatialQueryFilter::default();
        light.lit_spots(origin).any(|spot| {
            observer.distance_squared(spot) <= range * range
                && !self.blocked(observer, spot, &filter)
                && !self.blocked(origin, spot, &filter)
        })
    }

    /// The parts of the tractor beam from `from` to `to` that an observer at `observer` has in
    /// view, as shares of the way: what a client draws of it. A beam shines by itself, so shadow and
    /// fog don't hide it, only cross-sections and the distance (`range`, m).
    pub fn beam_in_view(
        &self,
        from: Vec2,
        to: Vec2,
        observer: Vec2,
        range: f32,
    ) -> Vec<Range<f32>> {
        let filter = SpatialQueryFilter::default();
        let length = from.distance(to);
        // Its very end lies on the surface of what it holds and might count as hidden by it.
        let last = 1.0 - (BEAM_END_GAP / length.max(1e-3)).min(0.5);
        let shows = |share: f32| {
            let spot = from.lerp(to, share.min(last));
            observer.distance_squared(spot) <= range * range
                && !self.blocked(observer, spot, &filter)
        };
        let count = (length / BEAM_PART_SPACING).ceil().max(1.0) as usize;
        let mut parts: Vec<Range<f32>> = Vec::new();
        let mut before: Option<(f32, bool)> = None;
        for share in (0..=count).map(|index| index as f32 / count as f32) {
            let is_seen = shows(share);
            // Where it comes into view, or goes out of it, between the two spots.
            let edge = before.filter(|&(_, was_seen)| was_seen != is_seen).map(
                |(share_before, was_seen)| {
                    let (mut near, mut far) = (share_before, share);
                    for _ in 0..BEAM_EDGE_STEPS {
                        let middle = 0.5 * (near + far);
                        if shows(middle) == was_seen {
                            near = middle;
                        } else {
                            far = middle;
                        }
                    }
                    0.5 * (near + far)
                },
            );
            match parts.last_mut() {
                Some(part) if before.is_some_and(|(_, was_seen)| was_seen) => {
                    part.end = edge.unwrap_or(share);
                }
                Some(_) | None if is_seen => parts.push(edge.unwrap_or(share)..share),
                Some(_) | None => {}
            }
            before = Some((share, is_seen));
        }
        parts
    }

    /// Whether an observer at `observer` sees any of what shines from `from` to `to` (a flame or
    /// flash at a point, a shot's way, a laser or tractor beam) and lights what lies within `reach`
    /// (m) of it: a spot of it or one it lights within `range` (m) that nothing hides. It is then to be
    /// seen, not what gives it off (PLAN §7.3).
    pub fn glow_shows(&self, glow: Glow, observer: Vec2, range: f32) -> bool {
        let filter = SpatialQueryFilter::default();
        let seen = |spot: Vec2| {
            observer.distance_squared(spot) <= range * range
                && !self.blocked(observer, spot, &filter)
        };
        let Glow { from, to, reach } = glow;
        spots_along(from, to, reach.max(GLOW_SPOT_SPACING)).any(|source| {
            observer.distance(source) <= range + reach
                && (seen(source)
                    || reach > 0.0
                        && (0..GLOW_SPOTS).any(|index| {
                            let angle = std::f32::consts::TAU * index as f32 / GLOW_SPOTS as f32;
                            let spot =
                                source + Vec2::from_angle(angle) * reach * GLOW_SPOT_DISTANCE;
                            seen(spot) && !self.blocked(source, spot, &filter)
                        }))
        })
    }

    /// Whether a body's cross-section that `filter` lets through blocks the line from
    /// `from` to `to`.
    pub fn blocked(&self, from: Vec2, to: Vec2, filter: &SpatialQueryFilter) -> bool {
        blocked_by_cross_section(&self.spatial, &self.sections, from, to, filter)
    }
}

/// Longest distance (m) between the spots [`Surroundings::glow_shows`] checks along a glow that
/// lights less than that round it.
const GLOW_SPOT_SPACING: f32 = 2.0;

/// Spots at most `spacing` (m) apart, the first and the last half of that from the ends: a beam's
/// end lies on the surface of what it holds and might count as hidden by it.
fn spots_along(from: Vec2, to: Vec2, spacing: f32) -> impl Iterator<Item = Vec2> {
    let count = (from.distance(to) / spacing).ceil().max(1.0) as usize;
    (0..count).map(move |index| from.lerp(to, (index as f32 + 0.5) / count as f32))
}

/// How [`Surroundings::beam_in_view`] finds the parts: it checks spots at most this far (m)
/// apart, halves the way between two this often where the beam comes into view or goes out of it
/// (to 2 cm), and stops this far (m) short of the beam's end.
const BEAM_PART_SPACING: f32 = 1.0;
const BEAM_EDGE_STEPS: usize = 6;
const BEAM_END_GAP: f32 = 0.05;

/// Something that shines by itself for a moment, or as long as something acts: what
/// [`Surroundings::glow_shows`] looks for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Glow {
    pub from: Vec2,
    /// The same as `from` for a point.
    pub to: Vec2,
    /// How far (m) its light falls. 0 for what lights nothing but shows itself.
    pub reach: f32,
}

impl Glow {
    pub fn at(point: Vec2, reach: f32) -> Self {
        Self {
            from: point,
            to: point,
            reach,
        }
    }
}

/// How many spots round each of its own a [`Glow`] is taken to light, and how far out, as a share
/// of its reach: at the reach itself hardly any light is left.
const GLOW_SPOTS: usize = 6;
const GLOW_SPOT_DISTANCE: f32 = 0.6;

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ConcealmentConfig>()
        .register_type::<Optics>()
        .init_resource::<ConcealmentConfig>();
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cover(light: f32, fog: f32, exposed: bool) -> Cover {
        Cover {
            light,
            fog,
            exposed,
        }
    }

    #[test]
    fn darkness_and_fog_stack_and_exposure_gives_it_away() {
        let config = ConcealmentConfig::default();
        let open = config.concealment(&cover(1.0, 0.0, false), 0.0);
        let dark = config.concealment(&cover(0.0, 0.0, false), 0.0);
        let fog = config.concealment(&cover(1.0, 0.8, false), 4.0);
        let dark_fog = config.concealment(&cover(0.0, 0.8, false), 4.0);
        let firing_in_fog = config.concealment(&cover(1.0, 0.8, true), 4.0);
        assert_eq!(open, 0.0);
        assert!((dark - config.darkness).abs() < 1e-6);
        assert!(fog > dark, "a cloud's core hides more than a shadow");
        assert!(dark_fog > fog && dark_fog < 1.0);
        assert!(firing_in_fog < 0.3, "{firing_in_fog}");
    }

    #[test]
    fn optics_reach_falls_with_concealment() {
        let optics = Optics { range: 100.0 };
        assert_eq!(optics.reach(0.0), 100.0);
        assert!((optics.reach(0.85) - 15.0).abs() < 1e-4);
        assert_eq!(optics.reach(1.0), 0.0);
        // Hidden exactly when the concealment is above the threshold at that distance.
        assert!((optics.threshold(15.0) - 0.85).abs() < 1e-6);
        assert_eq!(optics.threshold(150.0), 0.0);
    }

    #[test]
    fn clarity_falls_smoothly_across_the_band() {
        assert_eq!(clarity(20.0, 1.5, 10.0), 1.0);
        assert_eq!(clarity(20.0, 1.5, 20.0), 1.0);
        assert!((clarity(20.0, 1.5, 25.0) - 0.5).abs() < 1e-6);
        assert_eq!(clarity(20.0, 1.5, 30.0), 0.0);
        assert_eq!(clarity(0.0, 1.5, 1.0), 0.0, "no reach, no band");
        assert_eq!(clarity(20.0, 1.0, 21.0), 0.0, "no band");
        let mut previous = 1.0;
        for step in 0..=100 {
            let now = clarity(20.0, 1.5, 20.0 + step as f32 * 0.1);
            assert!(
                now <= previous && previous - now < 0.03,
                "{previous} -> {now}"
            );
            previous = now;
        }
    }
}
