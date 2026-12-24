//! How a pilot finishes off a rival (PLAN §8): a heavy last hit is quicker, but blows up most
//! of what the rival carries, so for loot worth it the pilot brings it down with weak hits.

use bevy::prelude::*;

use super::jobs::spoils;
use super::{GoalWorld, Situation, caution, survive_secs};
use crate::TICK_HZ;
use crate::ai::Finish;
use crate::ai::combat::{careful_damage, careful_damage_rate};
use crate::ship_end::ShipEnd;
use crate::weapon::{HitSurface, WeaponKind};

/// How to finish `enemy` once its shield is down: carefully if the pilot has a weapon for it,
/// what that saves of the loot pays for the time it costs, and the pilot can afford to fight
/// for that long. The enemy's shield makes no difference to it.
pub(super) fn finish(situation: &Situation, world: &GoalWorld, enemy: Entity) -> Finish {
    careful_finish(situation, world, enemy)
        .map_or(Finish::Sure, |weapon| Finish::Careful { weapon })
}

/// What `enemy` is worth to the pilot (credits), finished off the way it would.
pub(super) fn kill_credits(situation: &Situation, world: &GoalWorld, enemy: Entity) -> f32 {
    let end = match finish(situation, world, enemy) {
        Finish::Careful { .. } => ShipEnd::Derelict,
        Finish::Sure => match situation.arsenal.against(HitSurface::Hull) {
            WeaponKind::MiningLaser | WeaponKind::Cannon | WeaponKind::IonCannon => {
                ShipEnd::Derelict
            }
            WeaponKind::ChargeCannon | WeaponKind::GrenadeLauncher => ShipEnd::Explosion,
        },
    };
    spoils(situation, world, enemy, end).map_or(0.0, |spoils| spoils.credits)
}

/// The weapon for a careful finish of `enemy`, if that is the better way.
fn careful_finish(situation: &Situation, world: &GoalWorld, enemy: Entity) -> Option<WeaponKind> {
    let config = &world.config;
    let (.., health, _) = world.ships.get(enemy).ok()?;
    let hull = health.current.max(0.0);
    let fitted = situation.sense.weapons.fitted();
    let equip_secs = |weapon| {
        if weapon == fitted {
            0.0
        } else {
            world.inventory_config.equip_ticks as f32 / TICK_HZ as f32
        }
    };
    let damage = careful_damage(&world.ship_end_config, config);
    let (weapon, careful_secs) = std::iter::once(fitted)
        .chain(situation.hold.weapons().iter().copied())
        .filter_map(|weapon| {
            let rate = careful_damage_rate(weapon, damage, &world.weapon_configs)?;
            Some((weapon, equip_secs(weapon) + hull / rate.max(1e-3)))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))?;
    let sure_weapon = situation.arsenal.against(HitSurface::Hull);
    let sure_rate = world
        .weapon_configs
        .sustained_damage_rate(sure_weapon, HitSurface::Hull);
    let sure_secs = equip_secs(sure_weapon) + hull / sure_rate.max(1e-3);

    let explosion = spoils(situation, world, enemy, ShipEnd::Explosion)?;
    let derelict = spoils(situation, world, enemy, ShipEnd::Derelict)?;
    let saved = (derelict.credits - explosion.credits) * situation.leanings.salvaging;
    let extra_secs = careful_secs - sure_secs + derelict.secs - explosion.secs;
    if saved <= 0.0 || saved < config.careful_kill_pay * extra_secs {
        return None;
    }
    // Everyone in reach may be shooting at it, not only the one it finishes.
    let enemies: Vec<_> = situation
        .sight
        .visible
        .iter()
        .filter_map(|&ship| world.ships.get(ship).ok())
        .filter(|(position, ..)| position.0.distance(situation.here) <= config.engage_range)
        .collect();
    let too_dangerous = careful_secs > sure_secs
        && survive_secs(situation, world, &enemies) < careful_secs * caution(situation, world);
    (!too_dangerous).then_some(weapon)
}
