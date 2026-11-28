//! Tractor beam: a grappling rope between a ship and a point on another body.
//!
//! Implemented as a one-sided (rope-like) spring instead of an Avian joint:
//! - The force is applied equally and oppositely to both bodies, so momentum does the rest:
//!   small objects get yanked to the ship, while the ship swings around big ones.
//! - Stiffness uses the pair's reduced mass, so the rope feels equally firm for any pairing.
//! - The force is capped (`max_force`). Under more load the rope stretches, and past
//!   `break_stretch` it snaps.
//! - All state lives in one plain component, which makes it easy to replicate/predict.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::input::{PreviousShipInput, ShipInput};
use crate::ship::{Ship, ShipInactive, Turret};
use crate::{SimSet, SimTick};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct BeamConfig {
    /// Maximum distance at which the beam can latch on (m).
    pub range: f32,
    /// Shortest rope length when reeling in (m).
    pub min_length: f32,
    /// Reel speed (m/s).
    pub reel_speed: f32,
    /// Spring natural frequency (Hz). Higher = stiffer rope.
    pub frequency: f32,
    /// Damping ratio (1 = critically damped, < 1 = bouncy).
    pub damping_ratio: f32,
    /// Maximum rope force (N).
    pub max_force: f32,
    /// Stretch beyond the rope length at which the beam snaps (m).
    pub break_stretch: f32,
    /// How long (ticks) after release the ship is still credited for what its target hits.
    pub throw_credit_ticks: u32,
}

impl Default for BeamConfig {
    fn default() -> Self {
        Self {
            range: 40.0,
            min_length: 2.5,
            reel_speed: 10.0,
            frequency: 1.5,
            damping_ratio: 0.8,
            max_force: 150.0,
            break_stretch: 8.0,
            throw_credit_ticks: 64 * 3,
        }
    }
}

/// Beam state of a ship.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
pub enum TractorBeam {
    #[default]
    Idle,
    /// Button held, nothing caught yet: latches onto the first thing in the aim direction.
    Searching { direction: Vec2 },
    Attached {
        target: Entity,
        /// Anchor in the target's local space.
        local_anchor: Vec2,
        /// Current rope length (m).
        length: f32,
        /// Rope force from the last tick as a fraction of `max_force` (for visuals).
        tension: f32,
    },
    /// The beam snapped or its target vanished. Waits for the button to be released.
    Broken,
}

/// The ship that towed a body, until `until_tick`: while towed and for a few seconds after
/// release, the body's impacts are credited to that ship. Not networked: every instance
/// derives it from the (replicated) beam.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ThrownBy {
    pub ship: Entity,
    pub until_tick: u64,
}

impl ThrownBy {
    pub fn is_active(&self, tick: SimTick) -> bool {
        tick.0 < self.until_tick
    }
}

/// The beam target is an entity reference, which differs between server and client worlds.
impl MapEntities for TractorBeam {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        if let TractorBeam::Attached { target, .. } = self {
            *target = mapper.get_mapped(*target);
        }
    }
}

impl TractorBeam {
    /// Anchor point in world space, if attached and the target still exists.
    pub fn anchor_world(&self, targets: &Query<(&Position, &Rotation)>) -> Option<Vec2> {
        let TractorBeam::Attached { target, local_anchor, .. } = *self else {
            return None;
        };
        let (pos, rot) = targets.get(target).ok()?;
        Some(pos.0 + *rot * local_anchor)
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<BeamConfig>()
        .register_type::<TractorBeam>()
        .init_resource::<BeamConfig>()
        .add_systems(
            FixedUpdate,
            (update_beam_state, apply_beam_forces, mark_thrown)
                .chain()
                .in_set(SimSet::Control)
                .after(crate::ship::turn_turrets),
        );
}

/// Button handling, latching, reeling and line-of-sight checks.
fn update_beam_state(
    config: Res<BeamConfig>,
    time: Res<Time>,
    spatial: SpatialQuery,
    mut ships: Query<
        (Entity, &ShipInput, &PreviousShipInput, &mut TractorBeam, &Position, &Turret, Has<ShipInactive>),
        With<Ship>,
    >,
    bodies: Query<(&RigidBody, &Position, &Rotation)>,
) {
    let dt = time.delta_secs();
    for (ship, input, prev, mut beam, ship_pos, turret, destroyed) in &mut ships {
        if destroyed || !input.beam {
            beam.set_if_neq(TractorBeam::Idle);
            continue;
        }
        // The beam emitter sits on the turret.
        let aim = turret.direction();
        let just_pressed = !prev.0.beam;
        let filter = SpatialQueryFilter::from_excluded_entities([ship]);

        // Latch onto the first dynamic body along the aim direction.
        let search = || {
            Dir2::new(aim)
                .ok()
                .and_then(|dir| {
                    let hit = spatial.cast_ray(ship_pos.0, dir, config.range, true, &filter)?;
                    let (body, pos, rot) = bodies.get(hit.entity).ok()?;
                    if !body.is_dynamic() {
                        return None;
                    }
                    let point = ship_pos.0 + *dir * hit.distance;
                    Some(TractorBeam::Attached {
                        target: hit.entity,
                        local_anchor: rot.inverse() * (point - pos.0),
                        length: hit.distance.max(config.min_length),
                        tension: 0.0,
                    })
                })
                .unwrap_or(TractorBeam::Searching { direction: aim })
        };

        let next = match *beam {
            TractorBeam::Idle if just_pressed => search(),
            TractorBeam::Searching { .. } => search(),
            TractorBeam::Attached { target, local_anchor, length, tension } => {
                match bodies.get(target) {
                    Err(_) => TractorBeam::Broken, // target destroyed
                    Ok((_, pos, rot)) => {
                        let anchor = pos.0 + *rot * local_anchor;
                        let to_anchor = anchor - ship_pos.0;
                        let distance = to_anchor.length();
                        // Line of sight: anything other than the target in between breaks the beam.
                        let blocked = Dir2::new(to_anchor).ok().and_then(|dir| {
                            spatial.cast_ray(ship_pos.0, dir, (distance - 0.05).max(0.0), true, &filter)
                        });
                        if blocked.is_some_and(|hit| hit.entity != target)
                            || distance > length + config.break_stretch
                        {
                            TractorBeam::Broken
                        } else {
                            let length = (length - input.reel * config.reel_speed * dt)
                                .clamp(config.min_length, config.range);
                            TractorBeam::Attached { target, local_anchor, length, tension }
                        }
                    }
                }
            }
            other => other,
        };
        beam.set_if_neq(next);
    }
}

/// Rope force between ship and anchor.
fn apply_beam_forces(
    config: Res<BeamConfig>,
    mut ships: Query<(Entity, &mut TractorBeam), With<Ship>>,
    mut bodies: Query<(Forces, &ComputedMass)>,
) {
    let omega = TAU * config.frequency;
    for (ship, mut beam) in &mut ships {
        let TractorBeam::Attached { target, local_anchor, length, ref mut tension } = *beam else {
            continue;
        };
        let Ok([(mut ship_forces, ship_mass), (mut target_forces, target_mass)]) =
            bodies.get_many_mut([ship, target])
        else {
            continue;
        };

        let ship_point = ship_forces.position();
        let anchor = target_forces.position() + target_forces.rotation() * local_anchor;
        let delta = anchor - ship_point;
        let distance = delta.length();
        let stretch = distance - length;
        if stretch <= 0.0 || distance < 1e-4 {
            *tension = 0.0; // slack rope
            continue;
        }
        let dir = delta / distance;

        // Relative velocity along the rope (positive = separating).
        let separating = (target_forces.velocity_at_point(anchor) - ship_forces.linear_velocity()).dot(dir);

        let (m1, m2) = (ship_mass.value(), target_mass.value());
        let reduced_mass = if m1.is_finite() && m2.is_finite() { m1 * m2 / (m1 + m2) } else { m1.min(m2) };
        let magnitude = (reduced_mass
            * (omega * omega * stretch + 2.0 * config.damping_ratio * omega * separating))
            .clamp(0.0, config.max_force);

        ship_forces.apply_force(dir * magnitude);
        target_forces.apply_force_at_point(-dir * magnitude, anchor);
        *tension = magnitude / config.max_force;
    }
}

/// Towed bodies remember their ship; the record expires `throw_credit_ticks` after release.
fn mark_thrown(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<BeamConfig>,
    ships: Query<(Entity, &TractorBeam), With<Ship>>,
    thrown: Query<(Entity, &ThrownBy)>,
) {
    for (entity, thrown_by) in &thrown {
        if !thrown_by.is_active(*tick) {
            commands.entity(entity).remove::<ThrownBy>();
        }
    }
    for (ship, beam) in &ships {
        if let TractorBeam::Attached { target, .. } = *beam {
            let until_tick = tick.0 + config.throw_credit_ticks as u64;
            commands.entity(target).try_insert(ThrownBy { ship, until_tick });
        }
    }
}
