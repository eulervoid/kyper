//! Drilling (`docs/PLAN.md` §6.2): a ship clamped onto a rock ([`crate::clamp`]) mines it with
//! its own drill.
//!
//! Once the arms grip a rock with crystals left and the hold has room, the bit runs out and
//! bites in, then drills a unit of crystal into the hold every `unit_ticks`, until the hold is
//! full or the rock runs dry. Then the bit pulls back and the ship stays clamped on.
//! Drilling is loud ([`crate::noise`]) and exposes the ship, so it is the moment rivals and
//! hazards come for it.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::crystal::CrystalDeposit;
use crate::hold::{Hold, HoldConfig};
use crate::tally::Tally;

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct DrillConfig {
    /// How long (ticks) the bit takes to run out and bite in, before the first unit.
    pub spin_up_ticks: u32,
    /// A unit goes into the hold every this many ticks, the first this long after the
    /// spin-up.
    pub unit_ticks: u32,
    /// Share of the reserve it uses up that ends up in the hold.
    pub efficiency: f32,
    /// How long (ticks) the bit takes to pull back.
    pub retract_ticks: u32,
}

impl Default for DrillConfig {
    fn default() -> Self {
        Self {
            spin_up_ticks: 64,
            unit_ticks: 24,
            efficiency: 0.5,
            retract_ticks: 24,
        }
    }
}

/// What the drill of a clamped ship does.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Drill {
    /// The bit is in the nose: the ship is just clamped on.
    Idle,
    /// The bit runs out since `since_tick`, bites in for `spin_up_ticks`, then drills.
    Drilling { since_tick: u64 },
    /// The bit pulls back until `until_tick`.
    Retracting {
        until_tick: u64,
        then: AfterRetracting,
    },
}

/// What a clamped ship does once its bit is back in the nose.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AfterRetracting {
    /// The rock ran dry or the hold is full: the pilot decides when to let go.
    StayClamped,
    /// The pilot pressed the button.
    LetGo,
}

impl Drill {
    /// Whether it drills at `tick`: running and spun up. That is when it is loud and gives
    /// the ship away.
    pub fn bites(&self, tick: u64, config: &DrillConfig) -> bool {
        match *self {
            Drill::Drilling { since_tick } => {
                tick.saturating_sub(since_tick) >= config.spin_up_ticks as u64
            }
            Drill::Idle | Drill::Retracting { .. } => false,
        }
    }

    /// Whether a drill running since `since_tick` has drilled out another unit at `tick`.
    pub(crate) fn unit_is_due(since_tick: u64, tick: u64, config: &DrillConfig) -> bool {
        let drilled_ticks = tick.saturating_sub(since_tick + config.spin_up_ticks as u64);
        drilled_ticks > 0 && drilled_ticks.is_multiple_of(config.unit_ticks.max(1) as u64)
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<DrillConfig>()
        .init_resource::<DrillConfig>();
}

/// Whether a drill has anything to do: crystals left in the rock, and room for them.
pub(crate) fn can_drill(
    deposit: Option<&CrystalDeposit>,
    hold: &Hold,
    hold_config: &HoldConfig,
) -> bool {
    deposit.is_some_and(|deposit| deposit.reserve > 0) && hold.room_for_crystals(hold_config) > 0
}

/// Mines a unit of `deposit` into the hold at `efficiency`, if there is one and room for it.
pub(crate) fn drill_unit(
    deposit: &mut CrystalDeposit,
    hold: &mut Hold,
    tally: &mut Tally,
    hold_config: &HoldConfig,
    efficiency: f32,
) {
    if can_drill(Some(deposit), hold, hold_config) {
        let unit = deposit.mine_unit(efficiency);
        tally.drilled.add(hold.add_crystals(unit, hold_config));
    }
}
