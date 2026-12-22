//! What a pilot uses from its hold, whatever its goal (PLAN §8, §3.4).

use bevy::prelude::*;

use super::{AiConfig, AiGoal, AiPilot};
use crate::health::{Health, Shield};
use crate::hold::Hold;
use crate::input::ShipInput;
use crate::item::{ItemKind, ItemUse};
use crate::light::Sight;
use crate::ship::ShipInactive;

/// Use a shield charge as soon as the shield breaks, and a repair kit once the hull is
/// low; fleeing from a threat in sight, drop smoke, or else a mine. Runs after
/// `fly_to_goals`, which releases the button every tick.
pub(crate) fn use_items(
    config: Res<AiConfig>,
    mut pilots: Query<
        (
            &AiPilot,
            &mut ShipInput,
            &ItemUse,
            &Hold,
            &Shield,
            &Health,
            &Sight,
        ),
        Without<ShipInactive>,
    >,
) {
    for (pilot, mut input, item_use, hold, shield, health, sight) in &mut pilots {
        let carried = |kind: ItemKind| hold.count(kind) > 0;
        let repair = match item_use {
            ItemUse::Using { .. } => None,
            ItemUse::Idle => [
                (ItemKind::ShieldCharge, shield.is_broken()),
                (ItemKind::RepairKit, health.fraction() < config.repair_below),
            ]
            .into_iter()
            .find(|&(kind, needed)| needed && carried(kind))
            .map(|(kind, _)| kind),
        };
        let chased = if let AiGoal::Flee { threat, .. } = pilot.goal {
            sight.visible.contains(&threat)
        } else {
            false
        };
        let cover = [ItemKind::Smoke, ItemKind::Mine]
            .into_iter()
            .find(|&kind| chased && carried(kind));
        let wanted = repair.or(cover);
        if input.use_item != wanted {
            input.use_item = wanted;
        }
    }
}
