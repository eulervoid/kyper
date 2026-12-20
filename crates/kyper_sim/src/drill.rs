//! Drilling (`docs/PLAN.md` §6.2): a ship mines a vein with its own drill.
//!
//! A press of the drill button with the turret on a vein close by ([`drill_spot`]) anchors
//! the ship to the rock ([`crate::weld`]). It spins up, then drills a unit of crystal into
//! the hold every `unit_ticks` while the button is held, until the hold is full or the
//! vein runs dry. Letting go pulls the drill out, which takes a moment. Meanwhile the ship
//! can't move or turn: the turret, the shield and the items still work. Drilling is loud
//! ([`crate::noise`]) and exposes the ship, so it is the moment rivals and hazards come
//! for it. A beam that pulls the ship hard enough, or the rock breaking up, tears it off.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::asteroid::{Asteroid, AsteroidShape};
use crate::crystal::{CrystalDeposit, VeinAim, VeinRocks, VeinSpot, aim_at_vein};
use crate::hold::{Hold, HoldConfig};
use crate::input::{PreviousShipInput, ShipInput};
use crate::light::{Exposure, LightConfig};
use crate::ship::{Ship, ShipInactive, Turret};
use crate::ship_stats::ShipStats;
use crate::weld::{Weld, WeldJoint, WeldStrength, Welded, weld_holds};
use crate::{SimRole, SimSet, SimTick};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct DrillConfig {
    /// How far (m) past the hull the drill reaches along the turret.
    pub reach: f32,
    /// How close (m) to a vein point the drill must bite.
    pub vein_reach: f32,
    /// Fastest (m/s) a ship may move against the rock and still anchor.
    pub max_anchor_speed: f32,
    /// How long (ticks) the drill takes to bite before the first unit.
    pub spin_up_ticks: u32,
    /// A unit goes into the hold every this many ticks, the first this long after the
    /// spin-up.
    pub unit_ticks: u32,
    /// How long (ticks) pulling the drill out takes, still anchored.
    pub retract_ticks: u32,
    /// What pull tears the ship off its rock: a beam can, a hit can't.
    pub strength: WeldStrength,
}

impl Default for DrillConfig {
    fn default() -> Self {
        Self {
            reach: 3.0,
            vein_reach: 1.5,
            max_anchor_speed: 5.0,
            spin_up_ticks: 96,
            unit_ticks: 40,
            retract_ticks: 40,
            strength: WeldStrength {
                break_force: 400.0,
                break_ticks: 24,
            },
        }
    }
}

/// A ship's drill.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
pub enum Drill {
    #[default]
    Idle,
    /// Anchored to its rock by `weld` since `since_tick`, biting into it at `bite` (on its
    /// surface, in the rock's frame); drills from `since_tick + spin_up_ticks` on.
    /// `strain_ticks` counts the ticks in a row something pulled the ship harder than the
    /// weld holds.
    Drilling {
        weld: Weld,
        bite: Vec2,
        since_tick: u64,
        strain_ticks: u32,
    },
    /// Pulling the drill out of `bite`, still anchored until `until_tick`.
    Retracting {
        weld: Weld,
        bite: Vec2,
        until_tick: u64,
    },
}

impl Drill {
    /// Whether the ship is fixed to a rock, so it can't fly.
    pub fn is_anchored(&self) -> bool {
        match self {
            Drill::Idle => false,
            Drill::Drilling { .. } | Drill::Retracting { .. } => true,
        }
    }

    /// Whether the drill bites at `tick`: anchored and spun up.
    pub fn bites(&self, tick: u64, config: &DrillConfig) -> bool {
        match *self {
            Drill::Drilling { since_tick, .. } => tick >= since_tick + config.spin_up_ticks as u64,
            Drill::Idle | Drill::Retracting { .. } => false,
        }
    }

    /// The rock it is anchored to, and where on it the drill bites (in its frame).
    pub fn bite(&self) -> Option<(Entity, Vec2)> {
        match *self {
            Drill::Idle => None,
            Drill::Drilling { weld, bite, .. } | Drill::Retracting { weld, bite, .. } => {
                Some((weld.asteroid, bite))
            }
        }
    }
}

impl Welded for Drill {
    fn weld(&self) -> Option<&Weld> {
        match self {
            Drill::Idle => None,
            Drill::Drilling { weld, .. } | Drill::Retracting { weld, .. } => Some(weld),
        }
    }
}

impl MapEntities for Drill {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match self {
            Drill::Idle => {}
            Drill::Drilling { weld, .. } | Drill::Retracting { weld, .. } => {
                weld.map_entities(mapper)
            }
        }
    }
}

/// Why a press of the drill button anchors nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrillRefusal {
    /// No rock along the turret within the drill's reach.
    NoRockInReach,
    /// A rock, but no vein where the turret points.
    NoVeinInReach,
    /// Moving too fast against the rock to anchor.
    TooFast,
    /// No room in the hold for what it would drill.
    HoldFull,
}

/// Where a ship would drill if it pressed the drill button now, or why it can't. The
/// authority anchors by it; a client tells its player why a press did nothing.
#[allow(clippy::too_many_arguments)]
pub fn drill_spot(
    config: &DrillConfig,
    hold_config: &HoldConfig,
    spatial: &SpatialQuery,
    rocks: &VeinRocks,
    rock_velocity: impl Fn(Entity) -> Vec2,
    ship: Entity,
    position: Vec2,
    velocity: Vec2,
    turret: &Turret,
    stats: &ShipStats,
    hold: &Hold,
) -> Result<VeinSpot, DrillRefusal> {
    let range = stats.hull_reach() + config.reach;
    let spot = match aim_at_vein(
        spatial,
        rocks,
        position,
        turret.direction(),
        range,
        ship,
        config.vein_reach,
    ) {
        VeinAim::Vein(spot) => spot,
        VeinAim::BareRock => return Err(DrillRefusal::NoVeinInReach),
        VeinAim::NoRock => return Err(DrillRefusal::NoRockInReach),
    };
    if hold.room_for_crystals(hold_config) == 0 {
        return Err(DrillRefusal::HoldFull);
    }
    if (velocity - rock_velocity(spot.rock)).length() > config.max_anchor_speed {
        return Err(DrillRefusal::TooFast);
    }
    Ok(spot)
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<DrillConfig>()
        .register_type::<Drill>()
        .init_resource::<DrillConfig>()
        .add_systems(
            FixedUpdate,
            (anchor_drills, run_drills)
                .chain()
                .in_set(SimSet::Control)
                .after(crate::ship::rebuild_ships)
                .before(crate::ship::weigh_holds),
        );
}

/// A press of the drill button anchors the ship where it points, if it can drill there.
#[allow(clippy::type_complexity)]
fn anchor_drills(
    tick: Res<SimTick>,
    config: Res<DrillConfig>,
    hold_config: Res<HoldConfig>,
    spatial: SpatialQuery,
    rocks: VeinRocks,
    velocities: Query<&LinearVelocity>,
    mut ships: Query<
        (
            Entity,
            &mut Drill,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &Rotation,
            &LinearVelocity,
            &Turret,
            &ShipStats,
            &Hold,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (ship, mut drill, input, previous, position, rotation, velocity, turret, stats, hold) in
        &mut ships
    {
        if !input.drill || previous.0.drill || drill.is_anchored() {
            continue;
        }
        let Ok(spot) = drill_spot(
            &config,
            &hold_config,
            &spatial,
            &rocks,
            |rock| {
                velocities
                    .get(rock)
                    .map_or(Vec2::ZERO, |velocity| velocity.0)
            },
            ship,
            position.0,
            velocity.0,
            turret,
            stats,
            hold,
        ) else {
            continue;
        };
        let Ok((rock_position, rock_rotation, _)) = rocks.get(spot.rock) else {
            continue;
        };
        *drill = Drill::Drilling {
            weld: Weld::new(
                spot.rock,
                Isometry2d::new(rock_position.0, Rot2::from(*rock_rotation)),
                Isometry2d::new(position.0, Rot2::from(*rotation)),
            ),
            bite: rock_rotation.inverse() * (spot.surface - rock_position.0),
            since_tick: tick.0,
            strain_ticks: 0,
        };
    }
}

/// Drills while the button is held: a unit into the hold every `unit_ticks` once spun up
/// (authoritative), until the hold is full or the vein dry. Letting go, or running out,
/// pulls the drill out; a weld torn off or a lost rock ends it at once. Drilling exposes
/// the ship.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn run_drills(
    tick: Res<SimTick>,
    role: Res<SimRole>,
    config: Res<DrillConfig>,
    hold_config: Res<HoldConfig>,
    light: Res<LightConfig>,
    joints: Query<&JointForces>,
    rocks: Query<&AsteroidShape, With<Asteroid>>,
    mut deposits: Query<&mut CrystalDeposit>,
    mut ships: Query<
        (
            &mut Drill,
            &ShipInput,
            &ShipStats,
            &mut Hold,
            &mut Exposure,
            Option<&WeldJoint>,
            Has<ShipInactive>,
        ),
        With<Ship>,
    >,
) {
    for (mut drill, input, stats, mut hold, mut exposure, joint, inactive) in &mut ships {
        if inactive {
            drill.set_if_neq(Drill::Idle);
            continue;
        }
        let anchor_distance = stats.hull_reach() + config.reach;
        let next = match *drill {
            Drill::Idle => continue,
            Drill::Retracting {
                weld, until_tick, ..
            } => {
                let mut no_strain = 0;
                let held = weld_holds(
                    &weld,
                    &mut no_strain,
                    config.strength,
                    anchor_distance,
                    joint,
                    &joints,
                    &rocks,
                );
                (!held || tick.0 >= until_tick).then_some(Drill::Idle)
            }
            Drill::Drilling {
                weld,
                bite,
                since_tick,
                mut strain_ticks,
            } => {
                let held = weld_holds(
                    &weld,
                    &mut strain_ticks,
                    config.strength,
                    anchor_distance,
                    joint,
                    &joints,
                    &rocks,
                );
                exposure.until_tick = exposure
                    .until_tick
                    .max(tick.0 + light.exposure_ticks as u64);
                let retract = Drill::Retracting {
                    weld,
                    bite,
                    until_tick: tick.0 + config.retract_ticks as u64,
                };
                if !held {
                    Some(Drill::Idle)
                } else if !input.drill {
                    Some(retract)
                } else {
                    let drilled_ticks = tick.0.saturating_sub(since_tick);
                    let unit_due = drilled_ticks > config.spin_up_ticks as u64
                        && (drilled_ticks - config.spin_up_ticks as u64)
                            .is_multiple_of(config.unit_ticks.max(1) as u64);
                    let ran_out = unit_due
                        && role.is_authoritative()
                        && !drill_unit(&mut hold, &hold_config, &mut deposits, weld.asteroid);
                    if ran_out {
                        Some(retract)
                    } else {
                        Some(Drill::Drilling {
                            weld,
                            bite,
                            since_tick,
                            strain_ticks,
                        })
                    }
                }
            }
        };
        if let Some(next) = next {
            drill.set_if_neq(next);
        }
    }
}

/// Moves a unit from the rock's deposit into the hold; returns whether drilling can go on
/// (there was a unit and room for it).
fn drill_unit(
    hold: &mut Hold,
    hold_config: &HoldConfig,
    deposits: &mut Query<&mut CrystalDeposit>,
    rock: Entity,
) -> bool {
    let Ok(mut deposit) = deposits.get_mut(rock) else {
        return false;
    };
    if deposit.reserve == 0 || hold.room_for_crystals(hold_config) == 0 {
        return false;
    }
    let unit = deposit.extract(1);
    hold.add_crystals(unit, hold_config);
    deposit.reserve > 0 && hold.room_for_crystals(hold_config) > 0
}
