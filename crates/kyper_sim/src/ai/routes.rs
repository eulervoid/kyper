//! How long the way to a place is and how dangerous, to weigh goals by.

use bevy::ecs::system::SystemParam;
use bevy::prelude::*;

use super::AiConfig;
use super::sentries::KnownSentry;
use crate::SimTick;
use crate::arena::ArenaConfig;
use crate::megastructure::MegastructureOpenings;
use crate::sentry::SentryConfig;

/// The way to a place.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Route {
    /// m, through the megastructure's openings if it is in the way. Rocks don't count: the
    /// way round one is a few metres.
    pub length: f32,
    /// How much of it (m) lies in the reach of a sentry or an enemy the pilot knows of.
    pub danger: f32,
}

/// What makes a route dangerous, as far as the pilot knows.
#[derive(Clone, Copy)]
pub(super) struct KnownDangers<'a> {
    pub sentries: &'a [KnownSentry],
    /// Where enemies are, or where it last saw them. Each reaches `AiConfig::engage_range`.
    pub enemies: &'a [Vec2],
}

/// What routes are worked out from.
#[derive(SystemParam)]
pub(super) struct RouteMap<'w> {
    tick: Res<'w, SimTick>,
    config: Res<'w, AiConfig>,
    arena: Res<'w, ArenaConfig>,
    openings: Res<'w, MegastructureOpenings>,
    sentry_config: Res<'w, SentryConfig>,
}

impl RouteMap<'_> {
    /// Where a pilot at `from` heads first to get to `to`, if the megastructure is in the way.
    pub fn waypoint(&self, from: Vec2, to: Vec2) -> Option<Vec2> {
        self.openings.waypoint(
            from,
            to,
            self.config.megastructure_clearance,
            self.arena.radius,
        )
    }

    pub fn length(&self, from: Vec2, to: Vec2) -> f32 {
        let dangers = KnownDangers {
            sentries: &[],
            enemies: &[],
        };
        self.route(from, to, dangers).length
    }

    pub fn route(&self, from: Vec2, to: Vec2, dangers: KnownDangers) -> Route {
        // In front of an opening, behind it, there. One more in case it starts in the way.
        const MOST_LEGS: usize = 4;
        let mut route = Route {
            length: 0.0,
            danger: 0.0,
        };
        let mut here = from;
        for _ in 0..MOST_LEGS {
            let waypoint = self.waypoint(here, to);
            let leg_end = waypoint.unwrap_or(to);
            route.length += here.distance(leg_end);
            route.danger += self.danger_between(here, leg_end, dangers);
            here = leg_end;
            if waypoint.is_none() {
                return route;
            }
        }
        // Still not there: the rest as the crow flies.
        route.length += here.distance(to);
        route.danger += self.danger_between(here, to, dangers);
        route
    }

    /// How much (m) of the straight line between two points lies in danger, to `STEP`.
    fn danger_between(&self, from: Vec2, to: Vec2, dangers: KnownDangers) -> f32 {
        const STEP: f32 = 5.0;
        if dangers.sentries.is_empty() && dangers.enemies.is_empty() {
            return 0.0;
        }
        let length = from.distance(to);
        let steps = (length / STEP).ceil().max(1.0) as usize;
        let in_danger = (0..steps)
            .map(|step| from.lerp(to, (step as f32 + 0.5) / steps as f32))
            .filter(|&point| {
                dangers
                    .enemies
                    .iter()
                    .any(|enemy| enemy.distance(point) <= self.config.engage_range)
                    || dangers
                        .sentries
                        .iter()
                        .any(|sentry| sentry.reaches(&self.sentry_config, *self.tick, point, 0.0))
            })
            .count();
        length * in_danger as f32 / steps as f32
    }
}

#[cfg(test)]
mod tests {
    use bevy::ecs::system::RunSystemOnce;

    use super::*;

    fn route(enemies: &[Vec2], to: Vec2) -> Route {
        let mut world = World::new();
        world.init_resource::<SimTick>();
        world.init_resource::<AiConfig>();
        world.init_resource::<ArenaConfig>();
        world.init_resource::<MegastructureOpenings>();
        world.init_resource::<SentryConfig>();
        let enemies = enemies.to_vec();
        world
            .run_system_once(move |map: RouteMap| {
                let dangers = KnownDangers {
                    sentries: &[],
                    enemies: &enemies,
                };
                map.route(Vec2::ZERO, to, dangers)
            })
            .unwrap()
    }

    #[test]
    fn a_route_past_an_enemy_is_as_dangerous_as_the_part_in_its_reach_is_long() {
        let to = Vec2::new(200.0, 0.0);
        let quiet = route(&[], to);
        assert_eq!((quiet.length, quiet.danger), (200.0, 0.0));
        let watched = route(&[Vec2::new(100.0, 0.0)], to);
        assert_eq!(watched.length, 200.0);
        let in_reach = 2.0 * AiConfig::default().engage_range;
        assert!((watched.danger - in_reach).abs() <= 10.0, "{watched:?}");
        assert_eq!(route(&[Vec2::new(100.0, 80.0)], to).danger, 0.0);
    }
}
