//! Drilling (`docs/PLAN.md` §6.2): a ship mines a vein with its own drill.
//!
//! With the tractor beam on a rock by its vein, a press of the drill button starts an
//! approach ([`drill_spot`]): the ship flies itself, slowly, to just off the spot the beam
//! holds, nose to the rock ([`approach_thrust`], through `fly_ships`), while the player's
//! thrust does nothing. There its clamp arms grip the rock, which welds the ship on
//! ([`crate::weld`]), the bit bites in and it drills a unit of crystal into the hold every
//! `unit_ticks`, until the hold is full or the vein runs dry. Another press aborts: at once
//! while it approaches, and while clamped the bit and arms pull back, which takes a moment.
//! Meanwhile the ship can't move or turn: the turret, the beam, the shield and the items
//! still work. Drilling is loud ([`crate::noise`]) and exposes the ship, so it is the
//! moment rivals and hazards come for it. A beam that pulls the ship hard enough, or the
//! rock breaking up, tears it off.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::asteroid::{Asteroid, AsteroidShape};
use crate::beam::{BeamConfig, TractorBeam};
use crate::crystal::CrystalDeposit;
use crate::geometry::nearest_surface;
use crate::hold::{Hold, HoldConfig};
use crate::input::{PreviousShipInput, ShipInput};
use crate::light::{Exposure, LightConfig};
use crate::ship::{Ship, ShipInactive};
use crate::ship_stats::ShipStats;
use crate::tally::Tally;
use crate::weld::{Weld, WeldJoint, WeldStrength, Welded, weld_holds};
use crate::{SimRole, SimSet, SimTick};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct DrillConfig {
    /// How close (m) to a vein point the beam must hold the rock.
    pub vein_reach: f32,
    /// How far (m) off the rock the nose stops, the gap the clamp arms span.
    pub clamp_gap: f32,
    /// Top speed (m/s) of the approach, against the rock.
    pub approach_speed: f32,
    /// How long (s) the approach takes to close a gap: the closer, the slower it creeps in.
    pub approach_settle_secs: f32,
    /// The arms grip once the ship is this close (m) to where it clamps, faces the rock
    /// within this angle (rad), and moves this slowly (m/s) against it.
    pub clamp_distance: f32,
    pub clamp_angle: f32,
    pub clamp_speed: f32,
    /// The approach gives up after this many ticks (blocked, or the rock got away).
    pub approach_ticks: u32,
    /// How long (ticks) the arms take to grip, before the bit bites in.
    pub clamp_ticks: u32,
    /// How long (ticks) the bit takes to bite in after the arms gripped, before the first
    /// unit.
    pub spin_up_ticks: u32,
    /// A unit goes into the hold every this many ticks, the first this long after the
    /// spin-up.
    pub unit_ticks: u32,
    /// Share of the reserve it uses up that ends up in the hold.
    pub efficiency: f32,
    /// How long (ticks) the bit and arms take to pull back, still clamped.
    pub release_ticks: u32,
    /// What pull tears the ship off its rock: a beam can, a hit can't.
    pub strength: WeldStrength,
}

impl Default for DrillConfig {
    fn default() -> Self {
        Self {
            vein_reach: 1.5,
            clamp_gap: 0.5,
            approach_speed: 5.0,
            approach_settle_secs: 0.8,
            clamp_distance: 0.2,
            clamp_angle: 0.08,
            clamp_speed: 0.6,
            approach_ticks: 64 * 12,
            clamp_ticks: 32,
            spin_up_ticks: 64,
            unit_ticks: 24,
            efficiency: 0.5,
            release_ticks: 48,
            strength: WeldStrength {
                break_force: 400.0,
                break_ticks: 24,
            },
        }
    }
}

impl DrillConfig {
    /// How far (m) from the rock's surface a clamped ship's centre sits: its nose plus the
    /// gap.
    pub fn standoff(&self, stats: &ShipStats) -> f32 {
        stats.bounds().max.y + self.clamp_gap
    }

    /// Ticks from the arms touching the rock to the bit biting.
    fn bite_delay(&self) -> u64 {
        (self.clamp_ticks + self.spin_up_ticks) as u64
    }
}

/// A ship's drill.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
pub enum Drill {
    #[default]
    Idle,
    /// Flying itself to the vein: to `standoff` off `spot` on `rock`'s surface along the
    /// outward `normal` there (both in the rock's frame), nose to it. Gives up at
    /// `until_tick`.
    Approaching {
        rock: Entity,
        spot: Vec2,
        normal: Vec2,
        until_tick: u64,
    },
    /// Clamped onto its rock by `weld` since `since_tick`, the bit biting into it at
    /// `bite` (on its surface, in the rock's frame). The arms grip for `clamp_ticks`, the
    /// bit bites in for `spin_up_ticks`, then it drills. `strain_ticks` counts the ticks
    /// in a row something pulled the ship harder than the weld holds.
    Drilling {
        weld: Weld,
        bite: Vec2,
        since_tick: u64,
        strain_ticks: u32,
    },
    /// Pulling the bit out of `bite` and the arms in, still clamped until `until_tick`.
    Releasing {
        weld: Weld,
        bite: Vec2,
        until_tick: u64,
    },
}

impl Drill {
    /// Whether the ship is fixed to a rock, so it can't fly.
    pub fn is_anchored(&self) -> bool {
        match self {
            Drill::Idle | Drill::Approaching { .. } => false,
            Drill::Drilling { .. } | Drill::Releasing { .. } => true,
        }
    }

    /// Whether the drill bites at `tick`: clamped and spun up.
    pub fn bites(&self, tick: u64, config: &DrillConfig) -> bool {
        self.stage(tick, config) == DrillStage::Drilling
    }

    /// What the drill does at `tick`, the phases of a clamped drill told apart.
    pub fn stage(&self, tick: u64, config: &DrillConfig) -> DrillStage {
        match *self {
            Drill::Idle => DrillStage::Idle,
            Drill::Approaching { .. } => DrillStage::Approaching,
            Drill::Drilling { since_tick, .. } => {
                let clamped_ticks = tick.saturating_sub(since_tick);
                if clamped_ticks < config.clamp_ticks as u64 {
                    DrillStage::Clamping
                } else if clamped_ticks < config.bite_delay() {
                    DrillStage::Biting
                } else {
                    DrillStage::Drilling
                }
            }
            Drill::Releasing { .. } => DrillStage::Releasing,
        }
    }

    /// The rock it approaches or is clamped to.
    pub fn rock(&self) -> Option<Entity> {
        match *self {
            Drill::Idle => None,
            Drill::Approaching { rock, .. } => Some(rock),
            Drill::Drilling { weld, .. } | Drill::Releasing { weld, .. } => Some(weld.asteroid),
        }
    }

    /// The rock it is clamped to, and where on it the bit bites (in its frame).
    pub fn bite(&self) -> Option<(Entity, Vec2)> {
        match *self {
            Drill::Idle | Drill::Approaching { .. } => None,
            Drill::Drilling { weld, bite, .. } | Drill::Releasing { weld, bite, .. } => {
                Some((weld.asteroid, bite))
            }
        }
    }
}

/// What a drill does, for HUDs and visuals ([`Drill::stage`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrillStage {
    Idle,
    /// Flying in to the vein.
    Approaching,
    /// The arms reach out and grip the rock.
    Clamping,
    /// The bit runs out and bites in.
    Biting,
    /// Drilling units into the hold.
    Drilling,
    /// The bit and arms pull back.
    Releasing,
}

impl Welded for Drill {
    fn weld(&self) -> Option<&Weld> {
        match self {
            Drill::Idle | Drill::Approaching { .. } => None,
            Drill::Drilling { weld, .. } | Drill::Releasing { weld, .. } => Some(weld),
        }
    }
}

impl MapEntities for Drill {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match self {
            Drill::Idle => {}
            Drill::Approaching { rock, .. } => *rock = mapper.get_mapped(*rock),
            Drill::Drilling { weld, .. } | Drill::Releasing { weld, .. } => {
                weld.map_entities(mapper)
            }
        }
    }
}

/// Why a press of the drill button starts nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DrillRefusal {
    /// The beam holds no rock.
    NoRockHeld,
    /// The beam holds a rock, but not by a vein (or the vein is dry).
    NoVeinHeld,
    /// No room in the hold for what it would drill.
    HoldFull,
}

/// Where on a rock a ship drills: a point on its surface and the outward normal there,
/// both in the rock's frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DrillSpot {
    pub rock: Entity,
    pub spot: Vec2,
    pub normal: Vec2,
}

/// The rocks a beam can hold by a vein: their outline and deposit, if any.
pub type DrillRocks<'w, 's> =
    Query<'w, 's, (&'static AsteroidShape, Option<&'static CrystalDeposit>), With<Asteroid>>;

/// Where a ship would drill if it pressed the drill button now, or why it can't: by the
/// vein the beam holds. The authority starts the approach by it; a client tells its
/// player why a press did nothing.
pub fn drill_spot(
    config: &DrillConfig,
    hold_config: &HoldConfig,
    rocks: &DrillRocks,
    beam: &TractorBeam,
    hold: &Hold,
) -> Result<DrillSpot, DrillRefusal> {
    let TractorBeam::Attached {
        target,
        local_anchor,
        ..
    } = *beam
    else {
        return Err(DrillRefusal::NoRockHeld);
    };
    let Ok((shape, deposit)) = rocks.get(target) else {
        return Err(DrillRefusal::NoRockHeld);
    };
    let near_vein = deposit
        .filter(|deposit| deposit.reserve > 0)
        .and_then(|deposit| deposit.nearest_vein_point(local_anchor))
        .is_some_and(|(_, distance)| distance <= config.vein_reach);
    let surface = nearest_surface(&shape.vertices, local_anchor);
    let Some((spot, normal)) = surface.filter(|_| near_vein) else {
        return Err(DrillRefusal::NoVeinHeld);
    };
    if hold.room_for_crystals(hold_config) == 0 {
        return Err(DrillRefusal::HoldFull);
    }
    Ok(DrillSpot {
        rock: target,
        spot,
        normal,
    })
}

/// Where an approaching ship clamps on: its centre (world space) and the way its nose
/// points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClampPose {
    pub position: Vec2,
    pub facing: Vec2,
}

impl ClampPose {
    /// The pose `standoff` off `spot` along `normal` (the rock's frame), facing the rock,
    /// for the rock at `rock`.
    pub fn new(spot: Vec2, normal: Vec2, standoff: f32, rock: Isometry2d) -> Self {
        let normal = rock.rotation * normal;
        Self {
            position: rock.transform_point(spot) + normal * standoff,
            facing: -normal,
        }
    }
}

/// The thrust (world space, length `<= 1`, a share of the forward thrust) that eases a
/// ship moving at `velocity` into `pose`, which moves at `pose_velocity`: no faster than
/// `approach_speed` against it, slower the closer it gets.
#[allow(clippy::too_many_arguments)]
pub(crate) fn approach_thrust(
    config: &DrillConfig,
    position: Vec2,
    velocity: Vec2,
    pose: ClampPose,
    pose_velocity: Vec2,
    mass: f32,
    full_thrust: f32,
) -> Vec2 {
    /// How fast (s) the thrust makes up a difference in velocity.
    const RESPONSE_SECS: f32 = 0.25;
    let closing = ((pose.position - position) / config.approach_settle_secs.max(1e-3))
        .clamp_length_max(config.approach_speed);
    let wanted_accel = (pose_velocity + closing - velocity) / RESPONSE_SECS;
    (wanted_accel * mass / full_thrust.max(1e-6)).clamp_length_max(1.0)
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<DrillConfig>()
        .register_type::<Drill>()
        .init_resource::<DrillConfig>()
        .add_systems(
            FixedUpdate,
            (press_drills, run_drills)
                .chain()
                .in_set(SimSet::Control)
                .after(crate::ship::rebuild_ships)
                .before(crate::ship::weigh_holds),
        );
}

/// A press of the drill button: starts an approach to the vein the beam holds, if it can
/// drill there; aborts an approach at once, and a clamped drill by pulling it out.
fn press_drills(
    tick: Res<SimTick>,
    config: Res<DrillConfig>,
    hold_config: Res<HoldConfig>,
    rocks: DrillRocks,
    mut ships: Query<
        (
            &mut Drill,
            &ShipInput,
            &PreviousShipInput,
            &TractorBeam,
            &Hold,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (mut drill, input, previous, beam, hold) in &mut ships {
        if !input.drill || previous.0.drill {
            continue;
        }
        let next = match *drill {
            Drill::Idle => {
                let Ok(spot) = drill_spot(&config, &hold_config, &rocks, beam, hold) else {
                    continue;
                };
                Drill::Approaching {
                    rock: spot.rock,
                    spot: spot.spot,
                    normal: spot.normal,
                    until_tick: tick.0 + config.approach_ticks as u64,
                }
            }
            Drill::Approaching { .. } => Drill::Idle,
            Drill::Drilling { weld, bite, .. } => Drill::Releasing {
                weld,
                bite,
                until_tick: tick.0 + config.release_ticks as u64,
            },
            Drill::Releasing { .. } => continue,
        };
        *drill = next;
    }
}

/// Runs each drill on: an approach clamps on once in place, or gives up; a clamped drill
/// puts a unit into the hold every `unit_ticks` once spun up (authoritative) and pulls out
/// when the hold is full or the vein dry; pulling out frees the ship after a moment. A weld
/// torn off or a lost rock ends it at once. Drilling exposes the ship.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn run_drills(
    tick: Res<SimTick>,
    role: Res<SimRole>,
    config: Res<DrillConfig>,
    hold_config: Res<HoldConfig>,
    beam_config: Res<BeamConfig>,
    light: Res<LightConfig>,
    joints: Query<&JointForces>,
    shapes: Query<&AsteroidShape, With<Asteroid>>,
    rock_motion: Query<(&Position, &Rotation, &LinearVelocity, &AngularVelocity), With<Asteroid>>,
    mut deposits: Query<&mut CrystalDeposit>,
    mut ships: Query<
        (
            &mut Drill,
            &Position,
            &Rotation,
            &LinearVelocity,
            &ShipStats,
            &mut Hold,
            &mut Tally,
            &mut Exposure,
            Option<&WeldJoint>,
            Has<ShipInactive>,
        ),
        With<Ship>,
    >,
) {
    for (
        mut drill,
        position,
        rotation,
        velocity,
        stats,
        mut hold,
        mut tally,
        mut exposure,
        joint,
        inactive,
    ) in &mut ships
    {
        if inactive {
            drill.set_if_neq(Drill::Idle);
            continue;
        }
        let standoff = config.standoff(stats);
        // A clamped ship may sit this far from the surface, give or take.
        let clamped_height = standoff + config.clamp_distance;
        let next = match *drill {
            Drill::Idle => continue,
            Drill::Approaching {
                rock,
                spot,
                normal,
                until_tick,
            } => {
                let Ok((rock_position, rock_rotation, rock_velocity, rock_spin)) =
                    rock_motion.get(rock)
                else {
                    drill.set_if_neq(Drill::Idle);
                    continue;
                };
                let rock_pose = Isometry2d::new(rock_position.0, Rot2::from(*rock_rotation));
                let pose = ClampPose::new(spot, normal, standoff, rock_pose);
                let pose_velocity =
                    rock_velocity.0 + rock_spin.0 * (pose.position - rock_position.0).perp();
                let heading = *rotation * Vec2::Y;
                let in_place = position.0.distance(pose.position) <= config.clamp_distance
                    && heading.angle_to(pose.facing).abs() <= config.clamp_angle
                    && (velocity.0 - pose_velocity).length() <= config.clamp_speed;
                let got_away = position.0.distance(pose.position) > beam_config.range;
                if in_place {
                    Drill::Drilling {
                        weld: Weld::new(
                            rock,
                            rock_pose,
                            Isometry2d::new(position.0, Rot2::from(*rotation)),
                        ),
                        bite: spot,
                        since_tick: tick.0,
                        strain_ticks: 0,
                    }
                } else if tick.0 >= until_tick || got_away {
                    Drill::Idle
                } else {
                    continue;
                }
            }
            Drill::Releasing {
                weld, until_tick, ..
            } => {
                let mut no_strain = 0;
                let held = weld_holds(
                    &weld,
                    &mut no_strain,
                    config.strength,
                    clamped_height,
                    joint,
                    &joints,
                    &shapes,
                );
                if !held || tick.0 >= until_tick {
                    Drill::Idle
                } else {
                    continue;
                }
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
                    clamped_height,
                    joint,
                    &joints,
                    &shapes,
                );
                exposure.until_tick = exposure
                    .until_tick
                    .max(tick.0 + light.exposure_ticks as u64);
                let drilled_ticks = tick.0.saturating_sub(since_tick);
                let unit_due = drilled_ticks > config.bite_delay()
                    && (drilled_ticks - config.bite_delay())
                        .is_multiple_of(config.unit_ticks.max(1) as u64);
                let ran_out = unit_due
                    && role.is_authoritative()
                    && !drill_unit(
                        &mut hold,
                        &mut tally,
                        &hold_config,
                        &mut deposits,
                        weld.asteroid,
                        config.efficiency,
                    );
                if !held {
                    Drill::Idle
                } else if ran_out {
                    Drill::Releasing {
                        weld,
                        bite,
                        until_tick: tick.0 + config.release_ticks as u64,
                    }
                } else {
                    Drill::Drilling {
                        weld,
                        bite,
                        since_tick,
                        strain_ticks,
                    }
                }
            }
        };
        drill.set_if_neq(next);
    }
}

/// Mines a unit of the rock's deposit into the hold at `efficiency`; returns whether drilling can go on
/// (there was a unit and room for it).
fn drill_unit(
    hold: &mut Hold,
    tally: &mut Tally,
    hold_config: &HoldConfig,
    deposits: &mut Query<&mut CrystalDeposit>,
    rock: Entity,
    efficiency: f32,
) -> bool {
    let Ok(mut deposit) = deposits.get_mut(rock) else {
        return false;
    };
    if deposit.reserve == 0 || hold.room_for_crystals(hold_config) == 0 {
        return false;
    }
    let unit = deposit.mine_unit(efficiency);
    tally.drilled.add(hold.add_crystals(unit, hold_config));
    deposit.reserve > 0 && hold.room_for_crystals(hold_config) > 0
}
