//! Valuables (`docs/PLAN.md` §12.2): things that are good for nothing in a match, only worth
//! carrying out. Found in the hatches of wrecks, seldom ([`crate::salvage`]), and data cores also
//! aboard the Guards' ships ([`crate::guards::DataCoreOdds`]).

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::rarity::Rarity;

#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub enum Valuable {
    /// Something old from a crewed ship, worth a lot of credits.
    Relic,
    /// Holds a blueprint of this class. Never a common one: everybody knows those.
    DataCore(Rarity),
}

impl Valuable {
    /// All that can be found, the cheapest first.
    pub const ALL: [Valuable; 4] = [
        Valuable::DataCore(Rarity::Rare),
        Valuable::DataCore(Rarity::Exotic),
        Valuable::Relic,
        Valuable::DataCore(Rarity::Legendary),
    ];

    /// Credits one sells for at the base station: the one source of its value, which
    /// [`price`](crate::price::price) follows.
    pub fn credits(self) -> u32 {
        match self {
            Valuable::Relic => 500,
            // There is none; it would hold what everybody knows.
            Valuable::DataCore(Rarity::Common) => 0,
            Valuable::DataCore(Rarity::Rare) => 150,
            Valuable::DataCore(Rarity::Exotic) => 350,
            Valuable::DataCore(Rarity::Legendary) => 750,
        }
    }
}
