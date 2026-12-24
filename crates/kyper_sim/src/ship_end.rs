//! How a destroyed ship ends (`docs/PLAN.md` §3.3): the hit that destroys it decides, by a
//! rule players can learn, not by a roll ([`ShipEndConfig::end`]).
//!
//! - An **explosion** or a hard hit blows it up. Each thing aboard survives with a chance and
//!   flies off as a pickup, and that share of its crystals in canisters; the rest is gone.
//! - Anything weaker leaves it a **derelict ship** ([`crate::salvage`]), which drifts on with
//!   everything it carried behind its hatches, and some of its plating and electronics.
//!
//! The canisters on its mounts hang outside and come off either way
//! ([`crate::canister_mount`]). A ship aboard its transport goes with the transport's
//! explosion ([`crate::transport::shoot_down_transports`]).

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::breakup::{Breakable, spawn_breakup};
use crate::canister::{CanisterConfig, canister_loads, spawn_thrown_canister};
use crate::crystal::Crystals;
use crate::fitting::Fitting;
use crate::guards::GuardShip;
use crate::health::{DamageKind, Destroyed, HitArea};
use crate::hold::{Hold, Thing};
use crate::item::ItemKind;
use crate::loadout::{Gear, Loadout};
use crate::part_damage::PartConditions;
use crate::pickup::{Pickup, PickupConfig, spawn_pickup};
use crate::rng::SimRng;
use crate::salvage::{
    Derelict, DerelictKind, HatchContents, SalvageConfig, ShipLeftAdrift, spawn_derelict_ship,
};
use crate::ship::{NextRuns, Ship, ShipInactive};
use crate::ship_stats::ModuleConfig;
use crate::weapon::Weapons;
use crate::{SimSet, SimTick, is_authoritative};

/// What becomes of a destroyed ship.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShipEnd {
    /// It blows up, and most of what it carried with it.
    Explosion,
    /// It drifts on, dead, with everything aboard.
    Derelict,
}

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ShipEndConfig {
    /// A single hit of this much damage blows up the ship it destroys.
    pub explosive_damage: f32,
    /// Each rocket and each mine in the hold lowers `explosive_damage` by this share of it,
    /// as they go off with the ship. With enough of them any hit does.
    pub rocket_share: f32,
    pub mine_share: f32,
    /// The chance (0..=1) of each thing aboard to survive an explosion, and the share of the
    /// crystals that does.
    pub survival_chance: f32,
    /// With more derelicts of destroyed ships than this in the arena, the oldest empty ones
    /// break up. Those with something left in them stay.
    pub most_derelicts: usize,
}

impl Default for ShipEndConfig {
    fn default() -> Self {
        Self {
            // Four cannon bolts. A charge cannon at 60 % of its charge, or a hard ram.
            explosive_damage: 40.0,
            // With four aboard a bolt (10) is enough.
            rocket_share: 0.2,
            mine_share: 0.2,
            survival_chance: 0.4,
            most_derelicts: 12,
        }
    }
}

impl ShipEndConfig {
    /// How a ship with `hold` ends that a hit of `damage` on `area` destroyed. The only place
    /// that decides it. An ion shot only shuts it down, whatever it carries.
    pub fn end(&self, damage: f32, kind: DamageKind, area: HitArea, hold: &Hold) -> ShipEnd {
        match (kind, area) {
            (DamageKind::Ion { .. }, _) => ShipEnd::Derelict,
            (DamageKind::Force | DamageKind::Collision { .. }, HitArea::Blast { .. }) => {
                ShipEnd::Explosion
            }
            (DamageKind::Force | DamageKind::Collision { .. }, HitArea::Point) => {
                if damage >= self.explosive_damage_of(hold) {
                    ShipEnd::Explosion
                } else {
                    ShipEnd::Derelict
                }
            }
        }
    }

    /// The damage of a single hit that blows up a ship with `hold`.
    fn explosive_damage_of(&self, hold: &Hold) -> f32 {
        let rockets = hold.count(ItemKind::Rocket) as f32;
        let mines = hold.count(ItemKind::Mine) as f32;
        let share = 1.0 - rockets * self.rocket_share - mines * self.mine_share;
        self.explosive_damage * share.max(0.0)
    }

    /// What of `gear` survives an explosion.
    fn survivors(&self, gear: &Gear, rng: &mut SimRng) -> Gear {
        let chance = self.survival_chance.clamp(0.0, 1.0);
        let mut left = Gear::default();
        for (thing, count) in gear.entries() {
            match thing {
                Thing::Crystal(kind) => {
                    // A share of a unit is a chance of a whole one.
                    let units = count as f32 * chance + rng.random_range(0.0..1.0);
                    left.crystals.add(Crystals::of(kind, units as u32));
                }
                Thing::Item(_)
                | Thing::Weapon(_)
                | Thing::Module(_)
                | Thing::DamagedPart(_)
                | Thing::Valuable(_)
                | Thing::Material(_) => {
                    for _ in 0..count {
                        if rng.random_bool(chance as f64) {
                            left.push(thing);
                        }
                    }
                }
            }
        }
        left
    }
}

/// On the derelict of a destroyed ship: when it was brought down. One whose player left has
/// none.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct BroughtDown {
    pub at_tick: u64,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ShipEnd>()
        .register_type::<ShipEndConfig>()
        .register_type::<BroughtDown>()
        .init_resource::<ShipEndConfig>()
        .add_systems(
            FixedUpdate,
            (
                destroy_ships
                    .in_set(SimSet::Destruction)
                    .after(crate::transport::shoot_down_transports)
                    // Its own modules are lost while the loadout still lists them.
                    .before(crate::loadout::lose_loadouts_of_destroyed_ships)
                    .before(crate::ship::respawn_ships),
                break_up_empty_derelicts
                    .in_set(SimSet::Destruction)
                    .after(crate::ship::respawn_ships),
            )
                // Death is the server's call. A predicted death can't be rolled back: the
                // server never had that `ShipInactive`, so there is no confirmed state to
                // restore.
                .run_if(is_authoritative),
        );
}

/// A destroyed ship is out of play, and leaves behind what its [`ShipEnd`] spares of its hold,
/// its fitted weapon and its own modules, but neither the free ship's modules nor its cannon
/// ([`Loadout::strip`]). The modules are in the condition the fight left them in, and broken
/// ones are gone: whole ones would be worth more than what was destroyed, and a friend picking
/// them up would repair a ship for nothing.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn destroy_ships(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    tick: Res<SimTick>,
    config: Res<ShipEndConfig>,
    next_runs: NextRuns,
    pickup_config: Res<PickupConfig>,
    canister_config: Res<CanisterConfig>,
    salvage_config: Res<SalvageConfig>,
    modules: Res<ModuleConfig>,
    mut destroyed: MessageReader<Destroyed>,
    mut ships: Query<
        (
            &Fitting,
            &Position,
            &Rotation,
            &mut LinearVelocity,
            &mut AngularVelocity,
            &mut Hold,
            &mut Weapons,
            &Loadout,
            &PartConditions,
            Has<GuardShip>,
        ),
        With<Ship>,
    >,
) {
    for event in destroyed.read() {
        let Ok((
            fitting,
            position,
            rotation,
            mut velocity,
            mut spin,
            mut hold,
            mut weapons,
            loadout,
            conditions,
            is_guard,
        )) = ships.get_mut(event.entity)
        else {
            continue;
        };
        let end = config.end(event.damage, event.kind, event.area, &hold);
        let gear = loadout.strip(&mut hold, &mut weapons, conditions);
        match end {
            ShipEnd::Explosion => {
                let survivors = config.survivors(&gear, &mut rng);
                scatter(
                    &mut commands,
                    &mut rng,
                    &pickup_config,
                    &canister_config,
                    survivors,
                    position.0,
                    velocity.0,
                );
            }
            ShipEnd::Derelict => {
                let fitting = fitting.clone();
                let kind = match is_guard {
                    true => DerelictKind::GuardShip(fitting),
                    false => DerelictKind::Ship(fitting),
                };
                let ship = ShipLeftAdrift {
                    kind,
                    gear,
                    conditions: conditions.clone(),
                    position: *position,
                    rotation: *rotation,
                    velocity: *velocity,
                    spin: *spin,
                };
                spawn_derelict_ship(&mut commands, &mut rng, &salvage_config, &modules, ship)
                    .insert(BroughtDown { at_tick: tick.0 });
            }
        }
        velocity.0 = Vec2::ZERO;
        spin.0 = 0.0;
        commands
            .entity(event.entity)
            .insert(ShipInactive::Destroyed {
                at: position.0,
                end,
                respawn_tick: next_runs.respawn_tick(event.entity),
            });
    }
}

/// `gear` flies off a ship that blew up at `origin`, moving at `velocity`: crystals in
/// canisters, as many as they fill, not as a cloud of single ones, and everything else as
/// pickups.
fn scatter(
    commands: &mut Commands,
    rng: &mut SimRng,
    pickup_config: &PickupConfig,
    canister_config: &CanisterConfig,
    mut gear: Gear,
    origin: Vec2,
    velocity: Vec2,
) {
    // Each flies off its own way, a little out from the middle.
    let fly_off = |rng: &mut SimRng, reach: f32| {
        let heading = Vec2::from_angle(rng.random_range(0.0..TAU));
        let speed = pickup_config.drop_speed * rng.random_range(0.5..1.0);
        (
            origin + heading * reach * rng.random_range(0.5..1.0),
            velocity + heading * speed,
        )
    };
    for load in canister_loads(std::mem::take(&mut gear.crystals), canister_config) {
        let (spot, motion) = fly_off(rng, canister_config.half_size.length());
        let rotation = Rot2::radians(rng.random_range(0.0..TAU));
        spawn_thrown_canister(commands, canister_config, load, spot, rotation, motion);
    }
    for thing in gear.things() {
        let (spot, motion) = fly_off(rng, 0.4);
        spawn_pickup(commands, pickup_config, Pickup::from(thing), spot, motion);
    }
}

/// Keeps the arena clear in long matches ([`ShipEndConfig::most_derelicts`]).
fn break_up_empty_derelicts(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<ShipEndConfig>,
    derelicts: Query<
        (
            Entity,
            &BroughtDown,
            &HatchContents,
            &Position,
            &LinearVelocity,
            &Collider,
        ),
        With<Derelict>,
    >,
) {
    let surplus = derelicts.iter().len().saturating_sub(config.most_derelicts);
    if surplus == 0 {
        return;
    }
    let mut empty: Vec<_> = derelicts
        .iter()
        .filter(|(_, _, contents, ..)| !contents.may_hold_loot())
        .collect();
    empty.sort_by_key(|&(entity, brought_down, ..)| (brought_down.at_tick, entity));
    for (entity, _, _, position, velocity, collider) in empty.into_iter().take(surplus) {
        // At a density of 1, the mass is the area.
        let area = collider.mass(1.0);
        spawn_breakup(
            &mut commands,
            *tick,
            Breakable::DerelictShip,
            position.0,
            velocity.0,
            area,
        );
        commands.entity(entity).despawn();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hold::HoldConfig;

    fn hold_with(items: &[ItemKind]) -> Hold {
        let mut hold = Hold::with_capacity(1_000_000);
        for &item in items {
            assert!(hold.add(Thing::Item(item), &HoldConfig::default()));
        }
        hold
    }

    #[test]
    fn blasts_and_hard_hits_blow_a_ship_up() {
        let config = ShipEndConfig::default();
        let hold = hold_with(&[]);
        let blast = HitArea::Blast {
            centre: Vec2::ZERO,
            radius: 5.0,
        };
        assert_eq!(
            config.end(1.0, DamageKind::Force, blast, &hold),
            ShipEnd::Explosion
        );
        assert_eq!(
            config.end(40.0, DamageKind::Force, HitArea::Point, &hold),
            ShipEnd::Explosion
        );
        assert_eq!(
            config.end(39.0, DamageKind::Force, HitArea::Point, &hold),
            ShipEnd::Derelict
        );
    }

    #[test]
    fn rockets_and_mines_aboard_lower_the_limit() {
        use ItemKind::{EmpMine, EmpRocket, Mine, Rocket};
        let config = ShipEndConfig::default();
        let end = |damage, items: &[_]| {
            config.end(damage, DamageKind::Force, HitArea::Point, &hold_with(items))
        };
        assert_eq!(end(32.0, &[Rocket]), ShipEnd::Explosion);
        assert_eq!(end(31.0, &[Rocket]), ShipEnd::Derelict);
        assert_eq!(end(24.0, &[Rocket, Mine]), ShipEnd::Explosion);
        assert_eq!(end(10.0, &[Rocket, Rocket, Mine]), ShipEnd::Derelict);
        assert_eq!(end(10.0, &[Rocket, Rocket, Mine, Mine]), ShipEnd::Explosion);
        assert_eq!(end(0.3, &[Mine; 8]), ShipEnd::Explosion);
        // An EMP does no damage.
        assert_eq!(end(39.0, &[EmpRocket, EmpMine]), ShipEnd::Derelict);
    }

    /// Whatever is aboard, and however hard it hits.
    #[test]
    fn an_ion_shot_never_blows_a_ship_up() {
        let config = ShipEndConfig::default();
        let ion = DamageKind::Ion { hull_damage: 2.0 };
        let hold = hold_with(&[ItemKind::Rocket; 8]);
        for damage in [2.0, 100.0] {
            let end = config.end(damage, ion, HitArea::Point, &hold);
            assert_eq!(end, ShipEnd::Derelict);
        }
    }

    /// Four in ten things and crystals, none of them made up.
    #[test]
    fn a_share_of_what_was_aboard_survives_an_explosion() {
        let config = ShipEndConfig::default();
        let mut rng = SimRng::from_seed(5);
        let gear = Gear {
            items: vec![ItemKind::Flare; 1000],
            crystals: Crystals::of(crate::crystal::CrystalKind::Rare, 101),
            ..default()
        };
        let left = config.survivors(&gear, &mut rng);
        assert!((350..450).contains(&left.items.len()), "{left:?}");
        assert!((40..=41).contains(&left.crystals.units()), "{left:?}");
        assert!(left.weapons.is_empty() && left.modules.is_empty());
        for (survival_chance, expected) in [(0.0, Gear::default()), (1.0, gear.clone())] {
            let config = ShipEndConfig {
                survival_chance,
                ..default()
            };
            assert_eq!(config.survivors(&gear, &mut rng), expected);
        }
    }
}
