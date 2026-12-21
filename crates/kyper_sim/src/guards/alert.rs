//! The Guards' alert (PLAN §9.4): how many of them are about, from the match clock.
//!
//! The stage is a function of [`RunningMatch`] and the tick, so every side works it out
//! for itself and nothing about it is replicated.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use super::GuardConfig;
use crate::match_loop::RunningMatch;

/// How alert the Guards are: the later in the match, the more of them come in.
#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum GuardAlert {
    /// Nobody has noticed us yet.
    Unaware,
    Patrol,
    Search,
    Lockdown,
}

impl GuardAlert {
    pub const ALL: [GuardAlert; 4] = [
        GuardAlert::Unaware,
        GuardAlert::Patrol,
        GuardAlert::Search,
        GuardAlert::Lockdown,
    ];

    /// The stage after this one, if any.
    pub fn next(self) -> Option<GuardAlert> {
        match self {
            GuardAlert::Unaware => Some(GuardAlert::Patrol),
            GuardAlert::Patrol => Some(GuardAlert::Search),
            GuardAlert::Search => Some(GuardAlert::Lockdown),
            GuardAlert::Lockdown => None,
        }
    }

    /// Share of the match (0..1) at which this stage starts.
    pub fn starts_at(self, config: &GuardConfig) -> f32 {
        match self {
            GuardAlert::Unaware => 0.0,
            GuardAlert::Patrol => config.patrol_from,
            GuardAlert::Search => config.search_from,
            GuardAlert::Lockdown => config.lockdown_from,
        }
    }

    /// The stage `share` (0..1) of the way into the match.
    pub fn at_share(share: f32, config: &GuardConfig) -> GuardAlert {
        GuardAlert::ALL
            .into_iter()
            .rev()
            .find(|stage| share >= stage.starts_at(config))
            .unwrap_or(GuardAlert::Unaware)
    }

    /// Most squads in the arena at once.
    pub fn squad_cap(self, config: &GuardConfig) -> usize {
        match self {
            GuardAlert::Unaware => 0,
            GuardAlert::Patrol => config.patrol_squads,
            GuardAlert::Search => config.search_squads,
            GuardAlert::Lockdown => config.lockdown_squads,
        }
    }

    /// Most GuardProbes in the arena at once.
    pub fn probe_cap(self, config: &GuardConfig) -> usize {
        match self {
            GuardAlert::Unaware | GuardAlert::Patrol => 0,
            GuardAlert::Search => config.search_probes,
            GuardAlert::Lockdown => config.lockdown_probes,
        }
    }

    /// Upper-case name for the HUD and logs.
    pub fn label(self) -> &'static str {
        match self {
            GuardAlert::Unaware => "UNAWARE",
            GuardAlert::Patrol => "PATROL",
            GuardAlert::Search => "SEARCH",
            GuardAlert::Lockdown => "LOCKDOWN",
        }
    }

    /// Parses a stage name, in any case (`KYPER_GUARD_ALERT`).
    pub fn parse(name: &str) -> Option<GuardAlert> {
        GuardAlert::ALL
            .into_iter()
            .find(|stage| stage.label().eq_ignore_ascii_case(name.trim()))
    }
}

/// How the Guards come into a match.
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum GuardSchedule {
    /// They never come (the headless tests' scenes, unless a test wants them).
    Absent,
    /// The alert rises with the match clock.
    #[default]
    Clock,
    /// One stage all match long, from the start (screenshots and tests).
    Fixed(GuardAlert),
}

impl GuardSchedule {
    /// `absent` (or `off`), `clock`, or a stage name for that stage all match long
    /// (`KYPER_GUARD_ALERT`).
    pub fn parse(name: &str) -> Option<GuardSchedule> {
        match name.trim().to_ascii_lowercase().as_str() {
            "absent" | "off" => Some(GuardSchedule::Absent),
            "clock" => Some(GuardSchedule::Clock),
            stage => GuardAlert::parse(stage).map(GuardSchedule::Fixed),
        }
    }
}

/// When the next stage starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NextGuardAlert {
    pub stage: GuardAlert,
    pub tick: u64,
}

impl RunningMatch {
    /// The Guards' alert at `tick`; `None` if they never come this match.
    pub fn guard_alert(&self, config: &GuardConfig, tick: u64) -> Option<GuardAlert> {
        match self.guards {
            GuardSchedule::Absent => None,
            GuardSchedule::Fixed(stage) => Some(stage),
            GuardSchedule::Clock => Some(GuardAlert::at_share(self.share_at(tick), config)),
        }
    }

    /// The stage after the one at `tick`, and when it starts; `None` in the last one, or if
    /// the alert doesn't change this match.
    pub fn next_guard_alert(&self, config: &GuardConfig, tick: u64) -> Option<NextGuardAlert> {
        match self.guards {
            GuardSchedule::Absent | GuardSchedule::Fixed(_) => None,
            GuardSchedule::Clock => {
                let stage = GuardAlert::at_share(self.share_at(tick), config).next()?;
                let into = (stage.starts_at(config) as f64 * self.length_ticks as f64).floor();
                // The first tick at which the stage is on, rounding as `share_at` does.
                let mut next = self.start_tick + into as u64;
                while GuardAlert::at_share(self.share_at(next), config) < stage {
                    next += 1;
                }
                Some(NextGuardAlert { stage, tick: next })
            }
        }
    }

    /// How far (0..1) into its set length the match is at `tick`.
    fn share_at(&self, tick: u64) -> f32 {
        let elapsed = tick.saturating_sub(self.start_tick) as f64;
        (elapsed / self.length_ticks.max(1) as f64) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(length_ticks: u64) -> RunningMatch {
        RunningMatch {
            seed: 0,
            end_tick: 100 + length_ticks,
            start_tick: 100,
            length_ticks,
            guards: GuardSchedule::Clock,
        }
    }

    #[test]
    fn stages_follow_the_clock_as_shares_of_the_match() {
        let config = GuardConfig::default();
        let short = running(1000);
        let at = |tick| short.guard_alert(&config, tick);
        assert_eq!(at(100), Some(GuardAlert::Unaware));
        assert_eq!(at(349), Some(GuardAlert::Unaware));
        assert_eq!(at(350), Some(GuardAlert::Patrol));
        assert_eq!(at(650), Some(GuardAlert::Search));
        assert_eq!(at(950), Some(GuardAlert::Lockdown));
        assert_eq!(at(5000), Some(GuardAlert::Lockdown));
        assert_eq!(
            short.next_guard_alert(&config, 100),
            Some(NextGuardAlert {
                stage: GuardAlert::Patrol,
                tick: 350
            })
        );
        assert_eq!(short.next_guard_alert(&config, 950), None);
        assert_eq!(
            short.next_guard_alert(&config, 400).map(|next| next.tick),
            Some(650)
        );
        // A longer match stretches the stages.
        assert_eq!(
            running(2000).guard_alert(&config, 600),
            Some(GuardAlert::Patrol)
        );
        assert_eq!(
            running(2000).guard_alert(&config, 599),
            Some(GuardAlert::Unaware)
        );
    }

    #[test]
    fn absent_and_fixed_schedules_ignore_the_clock() {
        let config = GuardConfig::default();
        let mut running = running(1000);
        running.guards = GuardSchedule::Absent;
        assert_eq!(running.guard_alert(&config, 950), None);
        running.guards = GuardSchedule::Fixed(GuardAlert::Lockdown);
        assert_eq!(
            running.guard_alert(&config, 100),
            Some(GuardAlert::Lockdown)
        );
        assert_eq!(running.next_guard_alert(&config, 100), None);
        assert_eq!(GuardAlert::parse("lockdown"), Some(GuardAlert::Lockdown));
        assert_eq!(
            GuardSchedule::parse("Lockdown"),
            Some(GuardSchedule::Fixed(GuardAlert::Lockdown))
        );
        assert_eq!(GuardSchedule::parse("off"), Some(GuardSchedule::Absent));
        assert_eq!(GuardSchedule::parse("soon"), None);
        assert_eq!(GuardAlert::squad_cap(GuardAlert::Unaware, &config), 0);
        assert_eq!(
            GuardAlert::Patrol.probe_cap(&config),
            0,
            "probes from Search on"
        );
    }
}
