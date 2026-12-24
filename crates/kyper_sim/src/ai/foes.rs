//! Whom a pilot takes for an enemy (PLAN §8). A hostile one: every ship. A peaceful one: the
//! Guards, and the ships it saw harming it or what is its own. It has to see the offender within
//! moments of the deed: one that shot it out of the dark and got away stays a stranger.

use bevy::prelude::*;

use super::{AiConfig, Stance};
use crate::SimTick;
use crate::canister::Custody;
use crate::grudge::Grudges;
use crate::light::Sight;

/// A ship the pilot saw doing it harm. It holds that against it until `until_tick`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Foe {
    ship: Entity,
    until_tick: u64,
}

/// Brings `foes` of the pilot named `pilot` up to date with what it sees. `name_of` a ship; its
/// memory is as long as its sentries' (`memory_ticks`).
pub(super) fn update_foes<'a>(
    foes: &mut Vec<Foe>,
    pilot: &Name,
    sight: &Sight,
    grudges: &Grudges,
    name_of: impl Fn(Entity) -> Option<&'a Name>,
    tick: SimTick,
    config: &AiConfig,
    memory_ticks: u32,
) {
    foes.retain(|foe| tick.0 < foe.until_tick);
    let just_now = tick.0.saturating_sub(config.reaction_ticks as u64);
    for &ship in &sight.visible {
        let caught =
            name_of(ship).is_some_and(|name| grudges.was_harmed_since(pilot, name, just_now));
        if caught {
            foes.retain(|foe| foe.ship != ship);
            foes.push(Foe {
                ship,
                until_tick: tick.0 + memory_ticks as u64,
            });
        }
    }
}

/// How a pilot tells an enemy from a neighbour.
#[derive(Clone, Copy)]
pub(super) struct Judgement<'a> {
    pub stance: Stance,
    pub foes: &'a [Foe],
}

impl Judgement<'_> {
    /// Whether the rival `ship` (no Guard) is an enemy.
    pub fn is_enemy(&self, ship: Entity) -> bool {
        match self.stance {
            Stance::Hostile => true,
            Stance::Peaceful => self.foes.iter().any(|foe| foe.ship == ship),
        }
    }

    /// Whether the pilot named `pilot` helps itself to a canister in this `custody`.
    pub fn may_take(&self, pilot: &Name, custody: &Custody) -> bool {
        match self.stance {
            Stance::Hostile => true,
            Stance::Peaceful => custody.owner().is_none_or(|owner| owner == pilot),
        }
    }
}
