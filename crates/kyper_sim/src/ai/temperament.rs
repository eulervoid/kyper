//! What sets one AI pilot apart from the next (PLAN §8): a temperament, which shifts the
//! weights all pilots decide by, and says how it treats rivals ([`Stance`]).

use bevy::prelude::*;
use rand::seq::SliceRandom;

use super::AiConfig;
use crate::rng::SimRng;

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Temperament {
    /// Leans no way: for a pilot put into the arena by hand. A match deals the others.
    #[default]
    Balanced,
    /// Runs a mining operation (rigs, a canister depot or a sentry) and leaves peaceful ships
    /// alone.
    Miner,
    /// Goes for wrecks and spills, and out of the way of fights.
    Scavenger,
    /// Looks for fights and raids transports.
    Hunter,
    /// Keeps to the dark and ambushes.
    Ghost,
}

/// How a pilot treats a rival that has done nothing to it. The Guards are everyone's enemies.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stance {
    /// As prey, or as a danger.
    Hostile,
    /// As a neighbour: only ships it saw harming it or what is its own are enemies.
    Peaceful,
}

/// How a temperament shifts the weights of [`AiConfig`]: each number multiplies what it
/// names, so 1 changes nothing.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Leanings {
    pub stance: Stance,
    /// What the jobs at a rock with substances pay (mining, setting a rig and tending it), and,
    /// above 1, how far off it goes for them.
    pub mining: f32,
    /// What wrecks and loose pickups pay, and, above 1, how far off it goes for them.
    pub salvaging: f32,
    /// What raids on rivals' transports and mining operations pay, and, above 1, how far off
    /// it goes for them.
    pub raiding: f32,
    /// The risk it sees in a job near an enemy.
    pub job_risk: f32,
    /// `flee_odds`: above 1 it flees sooner, below 1 it takes worse fights.
    pub flee_odds: f32,
    /// `engage_range`, for rivals only: how far off it picks a fight.
    pub engage_range: f32,
    /// `evacuate_fill`: below 1 it leaves with less.
    pub evacuate_fill: f32,
    /// How long it searches, stalks a rival and goes on with a fight that leads nowhere.
    pub patience: f32,
    /// `light_cost`: above 1 it makes longer detours through the dark.
    pub light_cost: f32,
    /// `ambush_range` and `rich_prey_range`.
    pub ambush_range: f32,
}

impl Leanings {
    pub const NONE: Self = Self {
        stance: Stance::Hostile,
        mining: 1.0,
        salvaging: 1.0,
        raiding: 1.0,
        job_risk: 1.0,
        flee_odds: 1.0,
        engage_range: 1.0,
        evacuate_fill: 1.0,
        patience: 1.0,
        light_cost: 1.0,
        ambush_range: 1.0,
    };

    /// `ticks` for a pilot of this patience.
    pub(super) fn patient_ticks(&self, ticks: u32) -> u64 {
        (ticks as f32 * self.patience) as u64
    }
}

impl AiConfig {
    pub fn leanings(&self, temperament: Temperament) -> &Leanings {
        match temperament {
            Temperament::Balanced => &Leanings::NONE,
            Temperament::Miner => &self.miner,
            Temperament::Scavenger => &self.scavenger,
            Temperament::Hunter => &self.hunter,
            Temperament::Ghost => &self.ghost,
        }
    }

    /// Temperaments for `count` pilots, dealt like cards: shuffled, and none comes twice
    /// before all of `temperaments` are out.
    pub(super) fn deal_temperaments(&self, count: usize, rng: &mut SimRng) -> Vec<Temperament> {
        let mut dealt = Vec::with_capacity(count);
        while dealt.len() < count {
            let mut deck = self.temperaments.clone();
            if deck.is_empty() {
                deck.push(Temperament::Balanced);
            }
            deck.shuffle(&mut **rng);
            dealt.extend(deck);
        }
        dealt.truncate(count);
        dealt
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_temperament_comes_twice_before_all_are_out() {
        let config = AiConfig::default();
        let deal = |seed, count| config.deal_temperaments(count, &mut SimRng::from_seed(seed));
        for seed in 0..20 {
            let dealt = deal(seed, 6);
            assert_eq!(dealt.len(), 6);
            let mut first_four = dealt[..4].to_vec();
            first_four.sort();
            assert_eq!(
                first_four,
                [
                    Temperament::Miner,
                    Temperament::Scavenger,
                    Temperament::Hunter,
                    Temperament::Ghost
                ]
            );
            assert_ne!(dealt[4], dealt[5]);
        }
        assert!((1..20).any(|seed| deal(seed, 4) != deal(0, 4)), "shuffled");
    }
}
