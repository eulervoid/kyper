//! Collector drones (PLAN §3.4): an item that a ship launches and that gathers the loose things
//! near it. It is a [`Tug`] whose home is the ship ([`TugKind::ShipCollector`]): it flies along,
//! fetches what fits in the hold, the most valuable first, and tows it to the ship, which stows
//! it without a press. While nothing in reach fits, it waits beside the ship.
//!
//! After a while, or when its ship uses the item again, it comes back, switches off and is an
//! ordinary pickup, as it is wherever its battery dies. Shot down, it is gone. A ship has one
//! out at a time.
//!
//! It leaves alone what its ship threw out ([`ThrownOut`]), what any beam holds, and canisters,
//! which are a depot's to fetch ([`crate::depot`]).

use avian2d::prelude::*;
use bevy::{ecs::system::SystemParam, prelude::*};

use crate::beam::TractorBeam;
use crate::health::Health;
use crate::hold::{Hold, HoldConfig};
use crate::input::{PreviousShipInput, ShipInput};
use crate::inventory::{despawn_stowed_pickups, stow, take_pickups};
use crate::item::{ItemKind, pressed_item};
use crate::light::{Exposure, LightConfig};
use crate::pickup::{Pickup, PickupConfig, PickupState, spawn_pickup};
use crate::price::sell_price;
use crate::ship::{Ship, ShipInactive, Turret};
use crate::ship_stats::ShipStats;
use crate::tug::{Tug, TugConfig, TugKind, TugTask, tug_bundle};
use crate::{SimRole, SimSet, SimTick, TICK_HZ, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ShipCollectorConfig {
    /// How fast (m/s) it leaves the ship, on top of the ship's own velocity.
    pub launch_speed: f32,
    /// It goes for loose things this close (m) to its ship.
    pub gather_range: f32,
    /// It gives up on one it hasn't caught yet once that is this far (m) from its ship.
    pub abandon_range: f32,
    /// How long (ticks) it gathers before it comes back.
    pub work_ticks: u32,
    /// How long (ticks) its battery then lasts for the way back.
    pub return_ticks: u32,
    /// Gap (m) between the ship's hull and where it waits.
    pub wait_gap: f32,
    /// How close (m) to the hull what it tows has to be to go into the hold, and it itself to
    /// switch off.
    pub delivery_gap: f32,
}

impl Default for ShipCollectorConfig {
    fn default() -> Self {
        Self {
            launch_speed: 6.0,
            gather_range: 40.0,
            abandon_range: 55.0,
            work_ticks: 90 * TICK_HZ as u32,
            return_ticks: 30 * TICK_HZ as u32,
            wait_gap: 1.5,
            delivery_gap: 3.0,
        }
    }
}

/// On a pickup that a ship threw out of its hold: that ship's collector drone leaves it there.
/// Only on the authority.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct ThrownOut {
    pub by: Entity,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ShipCollectorConfig>()
        .init_resource::<ShipCollectorConfig>()
        .add_systems(
            FixedUpdate,
            (
                launch_or_recall
                    .in_set(SimSet::Control)
                    .after(crate::sentry::set_sentries),
                (drop_hopeless_tasks, take_what_is_in_front)
                    .chain()
                    .in_set(SimSet::Hazards)
                    .after(crate::grappler::steer_grapplers)
                    .before(crate::tug::choose_loot),
                stow_deliveries
                    .in_set(SimSet::Gameplay)
                    .after(take_pickups)
                    .before(despawn_stowed_pickups),
                switch_off
                    .in_set(SimSet::Destruction)
                    .after(crate::explosion::apply_blasts)
                    .before(crate::ship_end::destroy_ships)
                    .before(crate::tug::destroy_tugs),
            )
                .run_if(is_authoritative),
        );
}

/// Using a collector drone launches one from the hold along the turret, or calls back the one
/// the ship has out.
fn launch_or_recall(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<ShipCollectorConfig>,
    tug_config: Res<TugConfig>,
    light: Res<LightConfig>,
    mut tugs: Query<&mut Tug>,
    mut ships: Query<
        (
            Entity,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &LinearVelocity,
            &Turret,
            &ShipStats,
            &mut Hold,
            &mut Exposure,
        ),
        (With<Ship>, Without<ShipInactive>, Without<Tug>),
    >,
) {
    for (ship, input, previous, position, velocity, turret, stats, mut hold, mut exposure) in
        &mut ships
    {
        if pressed_item(input, previous) != Some(ItemKind::CollectorDrone) {
            continue;
        }
        if let Some(mut out) = tugs.iter_mut().find(|tug| tug.is_collector_of(ship)) {
            if let TugKind::ShipCollector { return_tick } = out.kind
                && return_tick > tick.0
            {
                out.kind = TugKind::ShipCollector {
                    return_tick: tick.0,
                };
            }
            continue;
        }
        if !hold.remove_item(ItemKind::CollectorDrone) {
            continue;
        }
        let direction = turret.direction();
        let start = position.0 + direction * (stats.hull_reach() + tug_config.radius + 0.2);
        let kind = TugKind::ShipCollector {
            return_tick: tick.0 + u64::from(config.work_ticks),
        };
        commands.spawn((
            tug_bundle(&tug_config, kind, ship, start),
            LinearVelocity(velocity.0 + direction * config.launch_speed),
        ));
        exposure.until_tick = exposure
            .until_tick
            .max(tick.0 + u64::from(light.exposure_ticks));
    }
}

/// What the collector drones of ships may fetch.
#[derive(SystemParam)]
pub(crate) struct LooseThings<'w, 's> {
    config: Res<'w, ShipCollectorConfig>,
    hold_config: Res<'w, HoldConfig>,
    ships: Query<'w, 's, (&'static Position, &'static Hold), (With<Ship>, Without<ShipInactive>)>,
    pickups: Query<
        'w,
        's,
        (
            Entity,
            &'static Pickup,
            &'static PickupState,
            &'static Position,
            Option<&'static ThrownOut>,
        ),
    >,
}

impl LooseThings<'_, '_> {
    /// The one worth most (what of it fits in the hold) of those near `ship` that `is_free`; of
    /// several alike, the one nearest to `here`.
    pub fn best_for(
        &self,
        ship: Entity,
        here: Vec2,
        is_free: impl Fn(Entity) -> bool,
    ) -> Option<(Entity, Vec2)> {
        self.pickups
            .iter()
            .filter(|(entity, ..)| is_free(*entity))
            .filter_map(|(entity, .., position, _)| {
                Some((entity, position.0, self.worth(ship, entity)?))
            })
            .max_by(|a, b| {
                a.2.cmp(&b.2).then_with(|| {
                    b.1.distance_squared(here)
                        .total_cmp(&a.1.distance_squared(here))
                })
            })
            .map(|(entity, position, _)| (entity, position))
    }

    /// What of `pickup` fits in the hold of `ship` sells for; `None` if its drone is not to fetch
    /// it.
    fn worth(&self, ship: Entity, pickup: Entity) -> Option<u64> {
        let (ship_position, hold) = self.ships.get(ship).ok()?;
        let (_, pickup, state, position, thrown_out) = self.pickups.get(pickup).ok()?;
        let is_fetchable = *state == PickupState::Loose
            && position.distance(ship_position.0) <= self.config.gather_range
            && thrown_out.is_none_or(|thrown| thrown.by != ship);
        if !is_fetchable {
            return None;
        }
        let thing = pickup.thing();
        let units = hold.room_for(thing, &self.hold_config).min(pickup.units());
        (units > 0).then(|| sell_price(thing) * u64::from(units))
    }
}

/// A collector drone that has come up to its loot, but finds another thing it may fetch in front
/// of it, takes that one instead: in a heap, the best may lie behind all others.
fn take_what_is_in_front(
    tug_config: Res<TugConfig>,
    things: LooseThings,
    spatial: SpatialQuery,
    holders: Query<&TractorBeam>,
    mut tugs: Query<(Entity, &mut Tug, &Position), Without<Ship>>,
) {
    for (drone, mut tug, here) in &mut tugs {
        let (TugKind::ShipCollector { .. }, TugTask::Fetching { loot, until_tick }) =
            (tug.kind, tug.task)
        else {
            continue;
        };
        let Ok((.., position, _)) = things.pickups.get(loot) else {
            continue;
        };
        let offset = position.0 - here.0;
        let Some(ray) = Dir2::new(offset)
            .ok()
            .filter(|_| offset.length() <= tug_config.latch_range)
        else {
            continue;
        };
        let filter = SpatialQueryFilter::from_excluded_entities([drone]);
        let in_front = spatial
            .cast_ray(here.0, ray, offset.length(), true, &filter)
            .map(|hit| hit.entity)
            .filter(|&entity| entity != loot)
            .filter(|&entity| things.worth(tug.home, entity).is_some())
            .filter(|&entity| !holders.iter().any(|beam| beam.target() == Some(entity)));
        if let Some(loot) = in_front {
            tug.task = TugTask::Fetching { loot, until_tick };
        }
    }
}

/// A collector drone turns away from what it hasn't caught yet when it is due back or its ship
/// has left that behind, and lets go of what no longer fits in the hold.
fn drop_hopeless_tasks(
    tick: Res<SimTick>,
    things: LooseThings,
    mut tugs: Query<&mut Tug, Without<Ship>>,
) {
    for mut tug in &mut tugs {
        let TugKind::ShipCollector { return_tick } = tug.kind else {
            continue;
        };
        let Some(loot) = tug.task.loot() else {
            continue;
        };
        let keeps_on = match (things.ships.get(tug.home), things.pickups.get(loot)) {
            (Ok((ship, hold)), Ok((_, pickup, _, position, _))) => {
                let is_worth_the_way = match tug.task {
                    TugTask::Fetching { .. } => {
                        tick.0 < return_tick
                            && position.distance(ship.0) <= things.config.abandon_range
                    }
                    TugTask::Towing { .. } | TugTask::Waiting => true,
                };
                is_worth_the_way && pickup.fits(hold, &things.hold_config)
            }
            // The ship or the loot is gone.
            _ => false,
        };
        if !keeps_on {
            tug.task = TugTask::Waiting;
        }
    }
}

/// What a collector drone has towed up to its ship goes into the hold, of a chunk of a substance as
/// many units as fit.
fn stow_deliveries(
    role: Res<SimRole>,
    config: Res<ShipCollectorConfig>,
    hold_config: Res<HoldConfig>,
    mut tugs: Query<(&mut Tug, &TractorBeam), Without<Ship>>,
    mut ships: Query<
        (&Position, &ShipStats, Option<&mut Hold>),
        (With<Ship>, Without<ShipInactive>),
    >,
    mut pickups: Query<(&mut Pickup, &mut PickupState, &Position)>,
) {
    for (mut tug, beam) in &mut tugs {
        let (TugKind::ShipCollector { .. }, Some(load)) = (tug.kind, tug.task.load()) else {
            continue;
        };
        if beam.target() != Some(load) {
            continue;
        }
        let (Ok((ship, stats, mut hold)), Ok((mut pickup, mut state, position))) =
            (ships.get_mut(tug.home), pickups.get_mut(load))
        else {
            continue;
        };
        if *state == PickupState::Loose
            && position.distance(ship.0) <= stats.hull_reach() + config.delivery_gap
        {
            stow(
                &mut pickup,
                &mut state,
                hold.as_deref_mut(),
                &hold_config,
                &role,
            );
            tug.task = TugTask::Waiting;
        }
    }
}

/// A collector drone that is due back switches off beside its ship, or where it is when its
/// battery dies: it is a pickup from then on.
fn switch_off(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<ShipCollectorConfig>,
    pickup_config: Res<PickupConfig>,
    tugs: Query<(Entity, &Tug, &Health, &Position, &LinearVelocity)>,
    ships: Query<(&Position, &LinearVelocity, &ShipStats), (With<Ship>, Without<ShipInactive>)>,
) {
    for (entity, tug, health, here, velocity) in &tugs {
        let TugKind::ShipCollector { return_tick } = tug.kind else {
            continue;
        };
        // `destroy_tugs` sees to one that was shot down.
        if tick.0 < return_tick || health.current <= 0.0 {
            continue;
        }
        let beside_ship = ships
            .get(tug.home)
            .ok()
            .filter(|(ship, _, stats)| {
                tug.task == TugTask::Waiting
                    && ship.distance(here.0) <= stats.hull_reach() + config.delivery_gap
            })
            .map(|(_, ship_velocity, _)| ship_velocity.0);
        let is_flat = tick.0 >= return_tick + u64::from(config.return_ticks);
        let Some(velocity) = beside_ship.or(is_flat.then_some(velocity.0)) else {
            continue;
        };
        commands.entity(entity).despawn();
        let pickup = Pickup::Item(ItemKind::CollectorDrone);
        spawn_pickup(&mut commands, &pickup_config, pickup, here.0, velocity);
    }
}
