//! The colour of a ship's livery: which one it is, as plain data. What it looks like is up to
//! whoever draws the ship; nothing in the sim goes by it, so it neither helps nor hurts to be
//! seen or to hide.
//!
//! Players pick theirs at the base station, and it comes into the match by ship name
//! ([`MatchSettings::ship_colors`]). AI ships are rivals like any other, so each gets one too,
//! dealt from the match seed.

use bevy::prelude::*;
use rand::seq::SliceRandom;
use serde::{Deserialize, Serialize};

use crate::ai::AiPilot;
use crate::guards::GuardShip;
use crate::match_loop::{MatchSettings, RunningMatch};
use crate::rng::SimRng;
use crate::ship::Ship;
use crate::{SimSet, is_authoritative};

/// The colour of a ship's livery, kept for the whole match. The Guards' ships ignore theirs.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize,
)]
#[reflect(Component)]
pub enum ShipColor {
    #[default]
    Cyan,
    Azure,
    Teal,
    Green,
    Lime,
    Yellow,
    Orange,
    Vermilion,
    Pink,
    Ivory,
}

impl ShipColor {
    /// In the order they are offered.
    pub const ALL: [ShipColor; 10] = [
        ShipColor::Cyan,
        ShipColor::Azure,
        ShipColor::Teal,
        ShipColor::Green,
        ShipColor::Lime,
        ShipColor::Yellow,
        ShipColor::Orange,
        ShipColor::Vermilion,
        ShipColor::Pink,
        ShipColor::Ivory,
    ];
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ShipColor>().add_systems(
        FixedUpdate,
        paint_ships.in_set(SimSet::Input).run_if(is_authoritative),
    );
}

/// New ships get their colour: from [`MatchSettings::ship_colors`], by name, and AI ships not
/// listed there one from the match seed. Others keep the one they were spawned with.
fn paint_ships(
    settings: Res<MatchSettings>,
    running: Option<Res<RunningMatch>>,
    new_ships: Query<(), Added<Ship>>,
    mut ships: Query<
        (Entity, &Name, &mut ShipColor, Has<AiPilot>),
        (With<Ship>, Without<GuardShip>),
    >,
) {
    if new_ships.is_empty() {
        return;
    }
    let mut players_colors = Vec::new();
    let mut new_ai_ships = Vec::new();
    for (ship, name, mut color, is_ai) in &mut ships {
        let listed = settings.ship_colors.get(name.as_str());
        if is_ai && listed.is_none() {
            if new_ships.contains(ship) {
                new_ai_ships.push((name.to_string(), ship));
            }
            continue;
        }
        if let Some(&listed) = listed {
            color.set_if_neq(listed);
        }
        players_colors.push(*color);
    }
    // By name, so the same seed paints the same ship the same.
    new_ai_ships.sort();
    let seed = running.map_or(0, |running| running.seed);
    let dealt = deal_colors(seed, new_ai_ships.len(), &players_colors);
    for ((_, ship), dealt) in new_ai_ships.into_iter().zip(dealt) {
        if let Ok((_, _, mut color, _)) = ships.get_mut(ship) {
            color.set_if_neq(dealt);
        }
    }
}

/// Colours for `count` AI ships, on an RNG of their own, so the rest of the world of a seed
/// doesn't depend on them. First those that no player has, and none twice before all are out.
fn deal_colors(seed: u64, count: usize, players_colors: &[ShipColor]) -> Vec<ShipColor> {
    let mut rng = SimRng::from_seed(seed ^ 0x11fe_4c01_0a5e_ed02);
    let mut deck = ShipColor::ALL.to_vec();
    deck.shuffle(&mut *rng);
    // Stable: still shuffled within each half.
    deck.sort_by_key(|color| players_colors.contains(color));
    deck.into_iter().cycle().take(count).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn ai_ships_get_colors_of_their_own_by_the_seed() {
        let players = [ShipColor::Cyan, ShipColor::Pink];
        for seed in 0..20 {
            let dealt = deal_colors(seed, 7, &players);
            assert_eq!(dealt, deal_colors(seed, 7, &players));
            let different: HashSet<ShipColor> = dealt.iter().copied().chain(players).collect();
            assert_eq!(different.len(), 9, "{dealt:?}");
        }
        assert!((1..20).any(|seed| deal_colors(seed, 3, &[]) != deal_colors(0, 3, &[])));
        let all_taken = deal_colors(1, 12, &ShipColor::ALL);
        assert_eq!(all_taken.len(), 12);
    }
}
