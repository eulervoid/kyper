//! Clamping onto rocks (`docs/PLAN.md` §6.2): a ship holds on to a rock with its clamp arms,
//! to drill it ([`crate::drill`]) or to push it around.
//!
//! With the tractor beam on any rock, a press of the attach button starts an approach
//! ([`clamp_spot`]): the ship flies itself, slowly, to just off the spot the beam holds, nose
//! to the rock ([`approach_thrust`], through `fly_ships`), while the player's thrust does
//! nothing. There its clamp arms grip the rock, which welds the ship on ([`crate::weld`]).
//! A ship whose jets are broken can't: it takes sideways thrust to settle on the spot.
//! If the rock holds crystals and the hold has room for them, the drill starts by itself.
//!
//! Clamped on, the ship's engines push the rock, drilling or not (`fly_ships`), and the
//! turret, the beam, the shield and the items work. It stays on until another press, which
//! pulls the bit back and opens the arms; one during the approach aborts that at once. A
//! beam that pulls the ship hard enough, or the rock breaking up, tears it off; its own
//! engines don't.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::asteroid::Asteroid;
use crate::beam::{BeamConfig, TractorBeam, pull_on};
use crate::crystal::CrystalDeposit;
use crate::drill::{AfterRetracting, Drill, DrillConfig, can_drill, drill_unit};
use crate::geometry::{convex_hull, nearest_surface};
use crate::hold::{Hold, HoldConfig};
use crate::input::{PreviousShipInput, ShipInput};
use crate::light::{Exposure, LightConfig};
use crate::ship::{Ship, ShipInactive};
use crate::ship_stats::{ShipOutput, ShipStats};
use crate::slice::CrossSection;
use crate::tally::Tally;
use crate::weld::{Weld, WeldStrength, Welded, weld_holds};
use crate::{SimRole, SimSet, SimTick};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ClampConfig {
    /// How far (m) off the rock the nose stops, the gap the clamp arms span.
    pub gap: f32,
    /// Top speed (m/s) of the approach, against the rock.
    pub approach_speed: f32,
    /// How long (s) the approach takes to close a gap: the closer, the slower it creeps in.
    pub approach_settle_secs: f32,
    /// The arms grip once the ship is this close (m) to where it clamps, faces the rock
    /// within this angle (rad), and moves this slowly (m/s) against it.
    pub grip_distance: f32,
    pub grip_angle: f32,
    pub grip_speed: f32,
    /// The approach gives up after this many ticks (blocked, or the rock got away).
    pub approach_ticks: u32,
    /// How long (ticks) the arms take to grip.
    pub grip_ticks: u32,
    /// How long (ticks) the arms take to let go, still welded on.
    pub release_ticks: u32,
    /// What pull of others' beams tears the ship off its rock. Nothing else does: neither its
    /// own engines and beam, nor a hit, nor how fast the rock spins with it.
    pub strength: WeldStrength,
}

impl Default for ClampConfig {
    fn default() -> Self {
        Self {
            gap: 0.5,
            approach_speed: 5.0,
            approach_settle_secs: 0.8,
            grip_distance: 0.2,
            grip_angle: 0.08,
            grip_speed: 0.6,
            approach_ticks: 64 * 12,
            grip_ticks: 32,
            release_ticks: 24,
            // More than a drone's beam can pull (37.5 kN), less than a ship's does while it reels
            // in and thrusts away (up to 100 kN as the rope tightens, then about 45 kN).
            strength: WeldStrength {
                break_force: 40_000.0,
                break_ticks: 24,
            },
        }
    }
}

impl ClampConfig {
    /// How far (m) from the rock's surface a clamped ship's centre sits: its nose plus the
    /// gap.
    pub fn standoff(&self, stats: &ShipStats) -> f32 {
        stats.bounds().max.y + self.gap
    }
}

/// A ship's clamp arms, and what they hold on to.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
pub enum Clamp {
    /// Holding nothing: the ship flies free.
    #[default]
    Open,
    /// Flying itself to the rock: to `standoff` off `spot` on `rock`'s surface along the
    /// outward `normal` there (both in the rock's frame), nose to it. Gives up at
    /// `until_tick`.
    Approaching {
        rock: Entity,
        spot: Vec2,
        normal: Vec2,
        until_tick: u64,
    },
    /// Welded on, the arms closing on the rock until `until_tick`.
    Gripping { weld: Weld, until_tick: u64 },
    /// Holding on to its rock by `weld`, drilling it or not. `strain_ticks` counts the ticks
    /// in a row something pulled the ship harder than the weld holds.
    Clamped {
        weld: Weld,
        strain_ticks: u32,
        drill: Drill,
    },
    /// Opening the arms, still welded on until `until_tick`.
    Releasing { weld: Weld, until_tick: u64 },
}

impl Clamp {
    /// Whether the ship is fixed to a rock, so its engines push both.
    pub fn is_welded(&self) -> bool {
        self.weld().is_some()
    }

    /// What its drill does: idle unless clamped on.
    pub fn drill(&self) -> Drill {
        match *self {
            Clamp::Clamped { drill, .. } => drill,
            Clamp::Open
            | Clamp::Approaching { .. }
            | Clamp::Gripping { .. }
            | Clamp::Releasing { .. } => Drill::Idle,
        }
    }

    /// The rock it approaches or is welded to.
    pub fn rock(&self) -> Option<Entity> {
        match *self {
            Clamp::Approaching { rock, .. } => Some(rock),
            Clamp::Open
            | Clamp::Gripping { .. }
            | Clamp::Clamped { .. }
            | Clamp::Releasing { .. } => self.weld().map(|weld| weld.asteroid),
        }
    }

    /// What the arms and the drill do at `tick`.
    pub fn stage(&self, tick: u64, config: &DrillConfig) -> ClampStage {
        match self {
            Clamp::Open => ClampStage::Open,
            Clamp::Approaching { .. } => ClampStage::Approaching,
            Clamp::Gripping { .. } => ClampStage::Gripping,
            Clamp::Clamped { drill, .. } => match drill {
                Drill::Idle => ClampStage::Clamped,
                Drill::Drilling { .. } if drill.bites(tick, config) => ClampStage::Drilling,
                Drill::Drilling { .. } => ClampStage::Biting,
                Drill::Retracting { .. } => ClampStage::Retracting,
            },
            Clamp::Releasing { .. } => ClampStage::Releasing,
        }
    }
}

/// What a ship's clamp arms and drill do, for HUDs ([`Clamp::stage`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClampStage {
    Open,
    /// Flying in to the rock.
    Approaching,
    /// The arms reach out and grip the rock.
    Gripping,
    /// Holding on, the drill idle.
    Clamped,
    /// Holding on, the bit runs out and bites in.
    Biting,
    /// Holding on and drilling units into the hold.
    Drilling,
    /// Holding on, the bit pulls back.
    Retracting,
    /// The arms let go.
    Releasing,
}

impl Welded for Clamp {
    fn weld(&self) -> Option<&Weld> {
        match self {
            Clamp::Open | Clamp::Approaching { .. } => None,
            Clamp::Gripping { weld, .. }
            | Clamp::Clamped { weld, .. }
            | Clamp::Releasing { weld, .. } => Some(weld),
        }
    }
}

impl MapEntities for Clamp {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match self {
            Clamp::Open => {}
            Clamp::Approaching { rock, .. } => *rock = mapper.get_mapped(*rock),
            Clamp::Gripping { weld, .. }
            | Clamp::Clamped { weld, .. }
            | Clamp::Releasing { weld, .. } => weld.map_entities(mapper),
        }
    }
}

/// Where on a rock a ship clamps on: a point on its surface and the outward normal there,
/// both in the rock's frame.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClampSpot {
    pub rock: Entity,
    pub spot: Vec2,
    pub normal: Vec2,
}

/// Why a press of the attach button starts no approach.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClampRefusal {
    /// Without its jets the ship can't push itself sideways onto a spot.
    JetsBroken,
    /// The beam holds no rock.
    NoRockOnBeam,
}

/// The rocks a ship can clamp onto: all of them.
pub type ClampRocks<'w, 's> = Query<'w, 's, &'static CrossSection, With<Asteroid>>;

/// Where a ship would clamp on if it pressed the attach button now: on the rock the beam
/// holds, where it holds it, or on the nearest shoulder of a bay it doesn't fit into.
/// Otherwise why it can't.
pub fn clamp_spot(
    config: &ClampConfig,
    rocks: &ClampRocks,
    beam: &TractorBeam,
    stats: &ShipStats,
    output: &ShipOutput,
) -> Result<ClampSpot, ClampRefusal> {
    if !output.can_strafe(&stats.whole) {
        return Err(ClampRefusal::JetsBroken);
    }
    spot_on_beam(config, rocks, beam, stats).ok_or(ClampRefusal::NoRockOnBeam)
}

/// Where a ship clamps onto the rock its beam holds, if it holds one.
fn spot_on_beam(
    config: &ClampConfig,
    rocks: &ClampRocks,
    beam: &TractorBeam,
    stats: &ShipStats,
) -> Option<ClampSpot> {
    let TractorBeam::Attached {
        target,
        local_anchor,
        ..
    } = *beam
    else {
        return None;
    };
    let rock = rocks.get(target).ok()?;
    let held = rock.nearest_surface(local_anchor)?;
    let standoff = config.standoff(stats);
    let (spot, normal) = if ship_fits(rock, held, standoff, stats) {
        held
    } else {
        let outline = convex_hull(&rock.parts().concat());
        let (mouth, outward) = nearest_surface(&outline, local_anchor)?;
        rock.nearest_surface(mouth + outward * standoff)?
    };
    Some(ClampSpot {
        rock: target,
        spot,
        normal,
    })
}

/// Whether a ship clamped onto `rock` at a spot and outward normal of its surface is clear
/// of the rock all round.
fn ship_fits(
    rock: &CrossSection,
    (spot, normal): (Vec2, Vec2),
    standoff: f32,
    stats: &ShipStats,
) -> bool {
    let bounds = stats.bounds();
    let pose = ClampPose::new(spot, normal, standoff, Isometry2d::IDENTITY);
    // The ship's +Y points at the rock.
    let hull = [
        bounds.min,
        Vec2::new(bounds.max.x, bounds.min.y),
        bounds.max,
        Vec2::new(bounds.min.x, bounds.max.y),
    ]
    .map(|corner| pose.position + pose.facing * corner.y - pose.facing.perp() * corner.x);
    !rock.surface_crosses(&hull)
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
    config: &ClampConfig,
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
    app.register_type::<ClampConfig>()
        .register_type::<Clamp>()
        .init_resource::<ClampConfig>()
        .add_systems(
            FixedUpdate,
            (press_clamps, run_clamps)
                .chain()
                .in_set(SimSet::Control)
                .after(crate::ship::rebuild_ships)
                .before(crate::ship::weigh_holds),
        );
}

/// A press of the attach button: starts an approach to the rock the beam holds, aborts one at
/// once, and lets go of the rock a ship is clamped to, the bit first.
pub(crate) fn press_clamps(
    tick: Res<SimTick>,
    config: Res<ClampConfig>,
    drill_config: Res<DrillConfig>,
    rocks: ClampRocks,
    mut ships: Query<
        (
            &mut Clamp,
            &ShipInput,
            &PreviousShipInput,
            &TractorBeam,
            &ShipStats,
            &ShipOutput,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (mut clamp, input, previous, beam, stats, output) in &mut ships {
        if !input.attach || previous.0.attach {
            continue;
        }
        let release = |weld| Clamp::Releasing {
            weld,
            until_tick: tick.0 + config.release_ticks as u64,
        };
        let next = match *clamp {
            Clamp::Open => {
                let Ok(spot) = clamp_spot(&config, &rocks, beam, stats, output) else {
                    continue;
                };
                Clamp::Approaching {
                    rock: spot.rock,
                    spot: spot.spot,
                    normal: spot.normal,
                    until_tick: tick.0 + config.approach_ticks as u64,
                }
            }
            Clamp::Approaching { .. } => Clamp::Open,
            Clamp::Gripping { weld, .. } => release(weld),
            Clamp::Clamped {
                weld,
                strain_ticks,
                drill,
            } => {
                let retracted_at = match drill {
                    Drill::Idle => None,
                    Drill::Drilling { .. } => Some(tick.0 + drill_config.retract_ticks as u64),
                    Drill::Retracting { until_tick, .. } => Some(until_tick),
                };
                match retracted_at {
                    None => release(weld),
                    Some(until_tick) => Clamp::Clamped {
                        weld,
                        strain_ticks,
                        drill: Drill::Retracting {
                            until_tick,
                            then: AfterRetracting::LetGo,
                        },
                    },
                }
            }
            Clamp::Releasing { .. } => continue,
        };
        clamp.set_if_neq(next);
    }
}

/// Runs each clamp on: an approach grips once in place, or gives up, at
/// once if the jets break; the arms close, and the
/// drill starts if it has something to drill; it puts a unit into the hold every `unit_ticks`
/// once spun up (authoritative) and pulls back when the hold is full or the rock dry. A weld
/// torn off or a lost rock frees the ship at once. Drilling exposes it.
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn run_clamps(
    tick: Res<SimTick>,
    role: Res<SimRole>,
    config: Res<ClampConfig>,
    drill_config: Res<DrillConfig>,
    hold_config: Res<HoldConfig>,
    beam_config: Res<BeamConfig>,
    light: Res<LightConfig>,
    beams: Query<(&TractorBeam, Has<Ship>)>,
    sections: Query<&CrossSection, With<Asteroid>>,
    rock_motion: Query<(&Position, &Rotation, &LinearVelocity, &AngularVelocity), With<Asteroid>>,
    mut deposits: Query<&mut CrystalDeposit>,
    mut ships: Query<
        (
            Entity,
            &mut Clamp,
            &Position,
            &Rotation,
            &LinearVelocity,
            (&ShipStats, &ShipOutput),
            &mut Hold,
            &mut Tally,
            &mut Exposure,
            Has<ShipInactive>,
        ),
        With<Ship>,
    >,
) {
    for (
        ship,
        mut clamp,
        position,
        rotation,
        velocity,
        (stats, output),
        mut hold,
        mut tally,
        mut exposure,
        inactive,
    ) in &mut ships
    {
        if inactive {
            clamp.set_if_neq(Clamp::Open);
            continue;
        }
        let standoff = config.standoff(stats);
        let holds = |weld: &Weld, strain_ticks: &mut u32| {
            weld_holds(
                weld,
                strain_ticks,
                config.strength,
                // A clamped ship may sit this far from the surface, give or take.
                standoff + config.grip_distance,
                pull_on(ship, &beams, &beam_config),
                &sections,
            )
        };
        let next = match *clamp {
            Clamp::Open => continue,
            Clamp::Approaching {
                rock,
                spot,
                normal,
                until_tick,
            } => {
                let Ok((rock_position, rock_rotation, rock_velocity, rock_spin)) =
                    rock_motion.get(rock)
                else {
                    clamp.set_if_neq(Clamp::Open);
                    continue;
                };
                let rock_pose = Isometry2d::new(rock_position.0, Rot2::from(*rock_rotation));
                let pose = ClampPose::new(spot, normal, standoff, rock_pose);
                let pose_velocity =
                    rock_velocity.0 + rock_spin.0 * (pose.position - rock_position.0).perp();
                let heading = *rotation * Vec2::Y;
                let in_place = position.0.distance(pose.position) <= config.grip_distance
                    && heading.angle_to(pose.facing).abs() <= config.grip_angle
                    && (velocity.0 - pose_velocity).length() <= config.grip_speed;
                let got_away = position.0.distance(pose.position) > beam_config.range;
                if in_place {
                    Clamp::Gripping {
                        weld: Weld::new(
                            rock,
                            rock_pose,
                            Isometry2d::new(position.0, Rot2::from(*rotation)),
                        ),
                        until_tick: tick.0 + config.grip_ticks as u64,
                    }
                } else if tick.0 >= until_tick || got_away || !output.can_strafe(&stats.whole) {
                    Clamp::Open
                } else {
                    continue;
                }
            }
            Clamp::Gripping { weld, until_tick } => {
                if !holds(&weld, &mut 0) {
                    Clamp::Open
                } else if tick.0 >= until_tick {
                    let deposit = deposits.get(weld.asteroid).ok();
                    Clamp::Clamped {
                        weld,
                        strain_ticks: 0,
                        drill: if can_drill(deposit, &hold, &hold_config) {
                            Drill::Drilling { since_tick: tick.0 }
                        } else {
                            Drill::Idle
                        },
                    }
                } else {
                    continue;
                }
            }
            Clamp::Clamped {
                weld,
                mut strain_ticks,
                drill,
            } => {
                if drill.bites(tick.0, &drill_config) {
                    exposure.until_tick = exposure
                        .until_tick
                        .max(tick.0 + light.exposure_ticks as u64);
                }
                if !holds(&weld, &mut strain_ticks) {
                    Clamp::Open
                } else {
                    match drill {
                        Drill::Retracting {
                            until_tick,
                            then: AfterRetracting::LetGo,
                        } if tick.0 >= until_tick => Clamp::Releasing {
                            weld,
                            until_tick: tick.0 + config.release_ticks as u64,
                        },
                        Drill::Retracting {
                            until_tick,
                            then: AfterRetracting::StayClamped,
                        } if tick.0 >= until_tick => Clamp::Clamped {
                            weld,
                            strain_ticks,
                            drill: Drill::Idle,
                        },
                        Drill::Drilling { since_tick }
                            if role.is_authoritative()
                                && Drill::unit_is_due(since_tick, tick.0, &drill_config) =>
                        {
                            let mut deposit = deposits.get_mut(weld.asteroid).ok();
                            if let Some(deposit) = &mut deposit {
                                drill_unit(
                                    deposit,
                                    &mut hold,
                                    &mut tally,
                                    &hold_config,
                                    drill_config.efficiency,
                                );
                            }
                            let goes_on = can_drill(deposit.as_deref(), &hold, &hold_config);
                            Clamp::Clamped {
                                weld,
                                strain_ticks,
                                drill: if goes_on {
                                    drill
                                } else {
                                    Drill::Retracting {
                                        until_tick: tick.0 + drill_config.retract_ticks as u64,
                                        then: AfterRetracting::StayClamped,
                                    }
                                },
                            }
                        }
                        Drill::Idle | Drill::Drilling { .. } | Drill::Retracting { .. } => {
                            Clamp::Clamped {
                                weld,
                                strain_ticks,
                                drill,
                            }
                        }
                    }
                }
            }
            Clamp::Releasing { weld, until_tick } => {
                if !holds(&weld, &mut 0) || tick.0 >= until_tick {
                    Clamp::Open
                } else {
                    continue;
                }
            }
        };
        clamp.set_if_neq(next);
    }
}
