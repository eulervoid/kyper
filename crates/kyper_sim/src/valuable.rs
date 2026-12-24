//! Valuables (`docs/PLAN.md` §12.2): things that are good for nothing in a match, only worth
//! carrying out. Found in the hatches of wrecks, seldom ([`crate::salvage`]).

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
}
