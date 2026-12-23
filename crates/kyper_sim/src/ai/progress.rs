//! Whether a pilot gets anywhere with its goal. One that is stuck tries another way first,
//! then gives the goal up for a while and does something else.

use bevy::prelude::*;

use super::AiConfig;

/// How a pilot is getting on with the goal it has.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Progress {
    /// Where it was when it last got away from a spot, and when that was.
    spot: Vec2,
    spot_tick: u64,
    /// The nearest it has been to where it is going (m), and when it last got nearer.
    nearest: f32,
    nearest_tick: u64,
    /// Other ways it has tried.
    detours: u32,
    detour: Option<Detour>,
}

/// Another way: sideways off the course, until `until_tick`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
struct Detour {
    /// How far (rad) it turns off the course.
    turn: f32,
    until_tick: u64,
}

/// What to do about a pilot's progress.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Outcome {
    /// Fly on, turned off the wanted course by this angle (rad), 0 most of the time.
    FlyOn { turn: f32 },
    /// Other ways didn't help either.
    GiveUp,
}

/// It counts as away from a spot, or as nearer to its destination, after this far (m).
const HEADWAY: f32 = 3.0;

impl Progress {
    pub fn new(here: Vec2, tick: u64) -> Self {
        Self {
            spot: here,
            spot_tick: tick,
            nearest: f32::INFINITY,
            nearest_tick: tick,
            detours: 0,
            detour: None,
        }
    }

    /// The pilot at `here`, `remaining` (m) from the target of its errand, wants to fly at
    /// `wanted_speed` (m/s).
    pub(super) fn update(
        &mut self,
        config: &AiConfig,
        tick: u64,
        here: Vec2,
        remaining: Option<f32>,
        wanted_speed: f32,
    ) -> Outcome {
        // Without a fixed destination, only standing still counts.
        if remaining.is_none_or(|remaining| remaining < self.nearest - HEADWAY) {
            self.nearest = remaining.unwrap_or(f32::INFINITY);
            self.nearest_tick = tick;
        }
        // Holding still on purpose is no standstill.
        if here.distance(self.spot) > HEADWAY || wanted_speed < 2.0 {
            self.spot = here;
            self.spot_tick = tick;
        }
        if let Some(detour) = self.detour {
            if tick < detour.until_tick {
                return Outcome::FlyOn { turn: detour.turn };
            }
            self.detour = None;
            self.spot = here;
            self.spot_tick = tick;
        }
        if tick >= self.nearest_tick + config.give_up_ticks as u64 || self.detours > 3 {
            return Outcome::GiveUp;
        }
        if tick >= self.spot_tick + config.stuck_ticks as u64 {
            // Left, right, then back out to the left and to the right.
            let turn = [1.4, -1.4, 2.6, -2.6][self.detours as usize % 4];
            self.detours += 1;
            self.detour = Some(Detour {
                turn,
                until_tick: tick + config.detour_ticks as u64,
            });
            return Outcome::FlyOn { turn };
        }
        Outcome::FlyOn { turn: 0.0 }
    }
}

/// A goal's target a pilot gave up on, until `until_tick`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct GivenUp {
    pub target: Entity,
    pub until_tick: u64,
}

/// A stronger rival a pilot fled. Until `until_tick` it takes no job around `position`, where
/// it last saw the rival: there it would only have to flee again.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct FledRival {
    pub rival: Entity,
    pub position: Vec2,
    pub until_tick: u64,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Ticks until a pilot that moves at `velocity` (m/tick) towards something 100 m away
    /// first turns off its course, and until it gives up.
    fn play(velocity: f32) -> (Option<u64>, Option<u64>) {
        let config = AiConfig::default();
        let mut progress = Progress::new(Vec2::ZERO, 0);
        let mut turned = None;
        for tick in 1..64 * 30 {
            let here = Vec2::X * velocity * tick as f32;
            match progress.update(&config, tick, here, Some(100.0 - here.x), 8.0) {
                Outcome::FlyOn { turn: 0.0 } => {}
                Outcome::FlyOn { .. } => turned = turned.or(Some(tick)),
                Outcome::GiveUp => return (turned, Some(tick)),
            }
        }
        (turned, None)
    }

    #[test]
    fn a_stuck_pilot_turns_off_first_and_gives_up_later() {
        let config = AiConfig::default();
        assert_eq!(play(0.04), (None, None), "it gets on");
        let (turned, gave_up) = play(0.0);
        assert_eq!(turned, Some(config.stuck_ticks as u64));
        assert!(gave_up > turned && gave_up <= Some(config.give_up_ticks as u64));
    }
}
