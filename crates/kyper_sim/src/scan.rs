//! What a scanner bow does (`docs/PLAN.md` §12.7): with the turret on a ship in sight and in
//! range for a moment, it finds out the rarest thing aboard and roughly what the cargo is
//! worth. The pilot who was scanned learns that they were, but not by whom.
//!
//! Only the authority scans. On a network each player is sent the scans of their own ships and
//! nobody else's, so a report is as good a secret as the pilot keeps it.

use avian2d::prelude::*;
use bevy::ecs::entity::MapEntities;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::canister_mount::CanisterMounts;
use crate::fitting::{Bow, Fitting};
use crate::hold::{Hold, Thing};
use crate::light::Sight;
use crate::price::sell_price;
use crate::ship::{Ship, ShipInactive, Turret};
use crate::ship_stats::ShipStats;
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ScanConfig {
    /// How far (m) a scanner bow reaches, centre to centre: closer than a cannon, so whoever
    /// scans can be shot at.
    pub range: f32,
    /// How long (ticks) the turret has to stay on the ship.
    pub scan_ticks: u32,
    /// How far (m) past the ship's hull the turret may point.
    pub aim_margin: f32,
}

impl Default for ScanConfig {
    fn default() -> Self {
        Self {
            range: 45.0,
            scan_ticks: 96,
            aim_margin: 1.5,
        }
    }
}

/// What a ship's scanner bow is doing; without one it stays idle.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
pub enum CargoScan {
    #[default]
    Idle,
    /// The turret is on `target`, whose report is there at `done_tick`.
    Scanning { target: Entity, done_tick: u64 },
    /// What `target` had aboard when the scan was done. Kept while it stays in sight, until
    /// the turret goes to another ship.
    Done { target: Entity, report: CargoReport },
}

impl MapEntities for CargoScan {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match self {
            CargoScan::Scanning { target, .. } | CargoScan::Done { target, .. } => {
                *target = mapper.get_mapped(*target);
            }
            CargoScan::Idle => {}
        }
    }
}

/// What a scan tells of a ship's cargo: its hold and the canisters on its mounts. What is
/// fitted to it can be seen anyway.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CargoReport {
    Empty,
    /// The thing of the highest class, of several the most valuable, and what all of the cargo
    /// sells for, rounded ([`rough_credits`]).
    Carries {
        rarest: Thing,
        rough_worth: u64,
    },
}

impl CargoReport {
    pub fn of(hold: &Hold, mounts: &CanisterMounts) -> Self {
        let mut cargo = hold.gear();
        cargo.substances.add(mounts.substances());
        let worth = cargo
            .entries()
            .map(|(thing, count)| sell_price(thing) * u64::from(count))
            .sum();
        cargo
            .entries()
            .map(|(thing, _)| thing)
            .max_by_key(|&thing| (thing.rarity(), sell_price(thing)))
            .map_or(CargoReport::Empty, |rarest| CargoReport::Carries {
                rarest,
                rough_worth: rough_credits(worth),
            })
    }
}

/// `credits` to the nearest step a scan tells apart: 25 up to 200, 100 up to 1000, then 500.
fn rough_credits(credits: u64) -> u64 {
    let step = match credits {
        0..200 => 25,
        200..1000 => 100,
        1000.. => 500,
    };
    (credits + step / 2) / step * step
}

/// When a scan of this ship's cargo was last done; `None` if none was in this run.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[reflect(Component)]
pub struct LastScanned(pub Option<u64>);

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ScanConfig>()
        .register_type::<CargoScan>()
        .register_type::<LastScanned>()
        .init_resource::<ScanConfig>()
        .add_systems(
            FixedUpdate,
            scan_cargo
                .in_set(SimSet::Gameplay)
                .after(crate::light::update_sight)
                // Like sight, it follows the ships its probes track.
                .after(crate::probe::follow_tracks)
                .run_if(is_authoritative),
        );
}

fn scan_cargo(
    tick: Res<SimTick>,
    config: Res<ScanConfig>,
    mut scanners: Query<
        (
            &Fitting,
            &Position,
            &Turret,
            &Sight,
            &mut CargoScan,
            Has<ShipInactive>,
        ),
        With<Ship>,
    >,
    targets: Query<
        (&Position, &ShipStats, &Hold, &CanisterMounts),
        (With<Ship>, Without<ShipInactive>),
    >,
    mut last_scanned: Query<(&mut LastScanned, Has<ShipInactive>)>,
) {
    for (mut scanned, inactive) in &mut last_scanned {
        if inactive {
            scanned.set_if_neq(LastScanned(None));
        }
    }
    for (fitting, position, turret, sight, mut scan, inactive) in &mut scanners {
        let has_scanner = match fitting.spine().bow {
            Bow::Scanner => true,
            Bow::Basic | Bow::Ram | Bow::Salvage => false,
        };
        if !has_scanner || inactive {
            scan.set_if_neq(CargoScan::Idle);
            continue;
        }
        let in_sight = |ship: Entity| sight.visible.contains(&ship) && targets.contains(ship);
        // The ship the turret is on, the one closest to where it points.
        let direction = turret.direction();
        let aimed_at = sight
            .visible
            .iter()
            .filter_map(|&ship| {
                let (target, stats, ..) = targets.get(ship).ok()?;
                let offset = target.0 - position.0;
                let miss = direction.perp_dot(offset).abs();
                let is_on = offset.length() <= config.range
                    && direction.dot(offset) > 0.0
                    && miss <= stats.hull_reach() + config.aim_margin;
                is_on.then_some((ship, miss))
            })
            .min_by(|(_, a), (_, b)| a.total_cmp(b))
            .map(|(ship, _)| ship);
        let start = |target| CargoScan::Scanning {
            target,
            done_tick: tick.0 + config.scan_ticks as u64,
        };
        let next = match (*scan, aimed_at) {
            (CargoScan::Scanning { target, done_tick }, Some(ship)) if ship == target => {
                match targets.get(target) {
                    Ok((.., hold, mounts)) if tick.0 >= done_tick => {
                        if let Ok((mut scanned, _)) = last_scanned.get_mut(target) {
                            *scanned = LastScanned(Some(tick.0));
                        }
                        CargoScan::Done {
                            target,
                            report: CargoReport::of(hold, mounts),
                        }
                    }
                    _ => *scan,
                }
            }
            (CargoScan::Done { target, .. }, Some(ship)) if ship == target => *scan,
            (_, Some(ship)) => start(ship),
            (CargoScan::Done { target, .. }, None) if in_sight(target) => *scan,
            (_, None) => CargoScan::Idle,
        };
        scan.set_if_neq(next);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hold::HoldConfig;
    use crate::item::ItemKind;
    use crate::substance::{SubstanceKind, Substances};
    use crate::valuable::Valuable;

    #[test]
    fn a_report_names_the_rarest_thing_and_rounds_the_worth() {
        let config = HoldConfig::default();
        let mounts = CanisterMounts::default();
        let mut hold = Hold::with_capacity(1_000_000);
        assert_eq!(CargoReport::of(&hold, &mounts), CargoReport::Empty);
        hold.add_substances(Substances::of(SubstanceKind::Brack, 90), &config);
        // Exotic both, but the relic sells for more.
        hold.add_substances(Substances::of(SubstanceKind::Morvane, 1), &config);
        assert!(hold.add(Thing::Valuable(Valuable::Relic), &config));
        assert!(hold.add(Thing::Item(ItemKind::ShieldCharge), &config));
        let CargoReport::Carries {
            rarest,
            rough_worth,
        } = CargoReport::of(&hold, &mounts)
        else {
            panic!("there is cargo")
        };
        assert_eq!(rarest, Thing::Valuable(Valuable::Relic));
        assert_eq!(rough_worth % 100, 0, "rounded: {rough_worth}");
    }

    #[test]
    fn worth_is_told_in_rough_steps() {
        for (credits, rough) in [
            (0, 0),
            (12, 0),
            (13, 25),
            (199, 200),
            (249, 200),
            (960, 1000),
        ] {
            assert_eq!(rough_credits(credits), rough, "{credits}");
        }
        assert_eq!(rough_credits(2260), 2500);
    }
}
