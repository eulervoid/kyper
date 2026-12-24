//! Tractor beam: a grappling rope between its holder and a point on another body.
//!
//! The holder is any body with a [`TractorBeam`]: ships, and grappler drones. It drives the
//! beam through [`BeamInput`]; ships derive theirs from their `ShipInput` and turret.
//!
//! Implemented as a one-sided (rope-like) spring instead of an Avian joint:
//! - The force is applied equally and oppositely to both bodies, so momentum does the rest:
//!   small objects get yanked to the holder, while the holder swings around big ones.
//! - Stiffness uses the pair's reduced mass, so the rope feels equally firm for any pairing.
//! - The force is capped, more for ships than for drones (`ship_max_force`,
//!   `drone_max_force`). Under more load the rope stretches, and past `break_stretch` it
//!   snaps.
//! - All state lives in one plain component, which makes it easy to replicate/predict.
//!
//! It latches onto dynamic bodies, and onto evac transports, which are kinematic: a rope to
//! a transport holds the holder to it, and in respawn matches loads the caller's crystals
//! into it (`crate::transport`).
//!
//! A ship taking a pickup on its beam into the hold pulls it in instead of roping it
//! ([`BeamPull::TakeIn`], driven by [`crate::inventory`]); from the press on, that needs
//! neither the beam button nor the take button. So does one docking with its transport, which
//! reels it in ([`BeamPull::Dock`], [`crate::docking`]).

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::{
    ecs::{
        entity::{EntityHashSet, MapEntities},
        query::QueryFilter,
    },
    prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::canister::Canister;
use crate::clamp::Clamp;
use crate::health::Health;
use crate::input::ShipInput;
use crate::pickup::PickupState;
use crate::ship::{Ship, ShipInactive, Turret};
use crate::transport::Transport;
use crate::weld::Welded;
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
    /// Maximum rope force (N) of a ship's beam: strong enough to carry what its engines
    /// pull while towing (`ShipConfig::towing_boost`).
    pub ship_max_force: f32,
    /// Maximum rope force (N) of a drone's beam (grapplers, scavengers).
    pub drone_max_force: f32,
    /// Stretch beyond the rope length at which the beam snaps (m).
    pub break_stretch: f32,
    /// How long (ticks) after release the holder is still credited for what its target hits.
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
            ship_max_force: 100_000.0,
            drone_max_force: 37_500.0,
            break_stretch: 8.0,
            throw_credit_ticks: 64 * 3,
        }
    }
}

impl BeamConfig {
    /// The most (N) the beam of a ship, or else a drone, pulls with.
    fn max_force(&self, is_ship: bool) -> f32 {
        if is_ship {
            self.ship_max_force
        } else {
            self.drone_max_force
        }
    }
}

/// What the holder wants from its beam this tick. Derived every tick before the beam
/// updates (ships from their input, drones from their behaviour), so it is not networked.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub enum BeamInput {
    #[default]
    Off,
    /// Fire along the world-space `direction`; `reel` is `+1` in, `-1` out.
    On { direction: Vec2, reel: f32 },
}

/// Beam state of its holder.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(BeamInput)]
pub enum TractorBeam {
    #[default]
    Idle,
    /// Firing, nothing caught yet: latches onto the first thing in the aim direction.
    Searching { direction: Vec2 },
    Attached {
        target: Entity,
        /// Anchor in the target's local space.
        local_anchor: Vec2,
        pull: BeamPull,
        /// Rope force from the last tick as a fraction of the holder's maximum
        /// (`BeamConfig::ship_max_force` or `drone_max_force`), for visuals.
        tension: f32,
    },
    /// The beam snapped or its target vanished. Waits for the input to go off.
    Broken,
}

/// How an attached beam pulls its target.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum BeamPull {
    /// A rope of this length (m), as long as the holder keeps the beam on.
    Rope { length: f32 },
    /// A ship takes the pickup it holds into its hold: it flies along the beam to the hull
    /// (`crate::inventory::take_pickups`), whether the beam stays on or not. The beam breaks
    /// if it isn't there by `until_tick`.
    TakeIn { until_tick: u64 },
    /// The transport it holds reels the ship in to dock (`crate::docking`), whether the beam
    /// stays on or not, until docking is over ([`TractorBeam::let_out`]).
    Dock,
}

impl BeamPull {
    /// Whether the beam stays on without the button.
    fn holds_by_itself(self) -> bool {
        match self {
            BeamPull::Rope { .. } => false,
            BeamPull::TakeIn { .. } | BeamPull::Dock => true,
        }
    }
}

/// Who moved a body last, until `until_tick`: the holder of the beam that towed it (a ship or
/// a grappler), or the ship clamped onto it, which pushes it. Meanwhile and for a few seconds
/// after release, the body's impacts are credited to that holder. Not networked: every
/// instance derives it from the (replicated) beam and clamp.
#[derive(Component, Debug, Clone, Copy, PartialEq)]
pub struct ThrownBy {
    pub holder: Entity,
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
    /// What the beam holds, if anything.
    pub fn target(&self) -> Option<Entity> {
        match *self {
            TractorBeam::Attached { target, .. } => Some(target),
            TractorBeam::Idle | TractorBeam::Searching { .. } | TractorBeam::Broken => None,
        }
    }

    /// The pickup the beam is taking into its ship's hold, if any.
    pub fn taking_in(&self) -> Option<Entity> {
        match *self {
            TractorBeam::Attached {
                target,
                pull: BeamPull::TakeIn { .. },
                ..
            } => Some(target),
            TractorBeam::Attached {
                pull: BeamPull::Rope { .. } | BeamPull::Dock,
                ..
            }
            | TractorBeam::Idle
            | TractorBeam::Searching { .. }
            | TractorBeam::Broken => None,
        }
    }

    /// The transport that reels its ship in to dock, if any.
    pub fn docks_with(&self) -> Option<Entity> {
        match *self {
            TractorBeam::Attached {
                target,
                pull: BeamPull::Dock,
                ..
            } => Some(target),
            TractorBeam::Attached {
                pull: BeamPull::Rope { .. } | BeamPull::TakeIn { .. },
                ..
            }
            | TractorBeam::Idle
            | TractorBeam::Searching { .. }
            | TractorBeam::Broken => None,
        }
    }

    /// Docking is over: the beam is a rope again, `distance` (m) long, which holds on as long
    /// as the button is down.
    pub(crate) fn let_out(&mut self, distance: f32) {
        if let TractorBeam::Attached { pull, .. } = self {
            *pull = BeamPull::Rope { length: distance };
        }
    }

    /// Where the beam of a holder at `holder` ends: at its anchor, or at the end of its
    /// `range` (m) while it searches. `None` while there is no beam, or its target is gone.
    pub fn end(
        &self,
        holder: Vec2,
        range: f32,
        targets: &Query<(&Position, &Rotation)>,
    ) -> Option<Vec2> {
        match *self {
            TractorBeam::Searching { direction } => {
                Some(holder + direction.normalize_or_zero() * range)
            }
            TractorBeam::Attached {
                target,
                local_anchor,
                ..
            } => {
                let (position, rotation) = targets.get(target).ok()?;
                Some(position.0 + *rotation * local_anchor)
            }
            TractorBeam::Idle | TractorBeam::Broken => None,
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<BeamConfig>()
        .register_type::<BeamInput>()
        .register_type::<TractorBeam>()
        .init_resource::<BeamConfig>()
        .add_systems(
            FixedUpdate,
            (
                drive_ship_beams,
                update_beam_state,
                apply_beam_forces,
                mark_thrown,
            )
                .chain()
                .in_set(SimSet::Beams),
        );
}

/// Ships fire their beam from the turret while the button is held and they are active.
fn drive_ship_beams(
    mut ships: Query<(&ShipInput, &Turret, &mut BeamInput, Has<ShipInactive>), With<Ship>>,
) {
    for (input, turret, mut beam_input, inactive) in &mut ships {
        let wanted = if input.beam && !inactive {
            BeamInput::On {
                direction: turret.direction(),
                reel: input.reel,
            }
        } else {
            BeamInput::Off
        };
        beam_input.set_if_neq(wanted);
    }
}

/// Firing, latching, reeling and line-of-sight checks.
///
/// A body whose health is gone, or a pickup stowed in a hold, counts as gone: the beam
/// neither latches onto it nor sees it in the way, and lets go of it. On the authoritative
/// side it is despawned in the same tick anyway; a client keeps a rock its prediction destroyed until the server's pieces arrive
/// (breaks are the server's), and its beam lets go of it on the same tick as the server's.
///
/// Taking a pickup in goes on without the input, until the ship dies, something gets in the
/// way or it takes too long; the pickup then drops to the reel speed, so it doesn't shoot on.
/// Any other beam's rope on that pickup breaks, or it would hold it back.
///
/// Docking goes on without the input too, until something gets in the way.
///
/// Loose cargo (pickups and canisters) doesn't cut a beam that is on: what a ship throws out to
/// make room for the pickup its beam holds may drift in between, and a transport draws canisters
/// in past the ship that docks.
pub(crate) fn update_beam_state(
    config: Res<BeamConfig>,
    time: Res<Time>,
    tick: Res<SimTick>,
    spatial: SpatialQuery,
    mut holders: Query<(
        Entity,
        &BeamInput,
        &mut TractorBeam,
        &Position,
        Has<ShipInactive>,
        &CollisionLayers,
    )>,
    layers: Query<&CollisionLayers>,
    bodies: Query<(&RigidBody, &Position, &Rotation, Has<Transport>)>,
    health: Query<&Health>,
    pickup_states: Query<&PickupState>,
    canisters: Query<(), With<Canister>>,
    mut velocities: Query<&mut LinearVelocity>,
) {
    let dt = time.delta_secs();
    let intact = |entity: Entity| {
        health
            .get(entity)
            .ok()
            .is_none_or(|health| health.current > 0.0)
            && !pickup_states
                .get(entity)
                .is_ok_and(|state| *state == PickupState::Stowed)
    };
    let taken_in: EntityHashSet = holders
        .iter()
        .filter_map(|(_, _, beam, ..)| beam.taking_in())
        .collect();
    for (holder, input, mut beam, holder_pos, inactive, holder_layers) in &mut holders {
        let taking_in = beam.taking_in();
        let holds_by_itself = matches!(
            *beam,
            TractorBeam::Attached { pull, .. } if pull.holds_by_itself()
        );
        let (aim, reel) = match *input {
            BeamInput::On { direction, reel } => (direction, reel),
            BeamInput::Off if holds_by_itself && !inactive => (Vec2::ZERO, 0.0),
            BeamInput::Off => {
                beam.set_if_neq(TractorBeam::Idle);
                if let Some(pickup) = taking_in {
                    slow_down_beside(&mut velocities, pickup, holder, config.reel_speed);
                }
                continue;
            }
        };
        let filter = SpatialQueryFilter::from_excluded_entities([holder]);

        // Latch onto the first dynamic body, transport or canister (a moored one is kinematic
        // until it comes off its depot) along the aim direction.
        let search = || {
            Dir2::new(aim)
                .ok()
                .and_then(|dir| {
                    let hit = spatial.cast_ray_predicate(
                        holder_pos.0,
                        dir,
                        config.range,
                        true,
                        &filter,
                        &intact,
                    )?;
                    let (body, pos, rot, is_transport) = bodies.get(hit.entity).ok()?;
                    if !body.is_dynamic() && !is_transport && !canisters.contains(hit.entity) {
                        return None;
                    }
                    let point = holder_pos.0 + *dir * hit.distance;
                    Some(TractorBeam::Attached {
                        target: hit.entity,
                        local_anchor: rot.inverse() * (point - pos.0),
                        pull: BeamPull::Rope {
                            length: hit.distance.max(config.min_length),
                        },
                        tension: 0.0,
                    })
                })
                .unwrap_or(TractorBeam::Searching { direction: aim })
        };

        let next = match *beam {
            TractorBeam::Idle => search(),
            TractorBeam::Searching { .. } => search(),
            TractorBeam::Attached {
                target,
                local_anchor,
                pull,
                tension,
            } => {
                match bodies.get(target).ok().filter(|_| intact(target)) {
                    None => TractorBeam::Broken, // target destroyed
                    Some((_, pos, rot, _)) => {
                        let anchor = pos.0 + *rot * local_anchor;
                        let to_anchor = anchor - holder_pos.0;
                        let distance = to_anchor.length();
                        // Line of sight: anything other than the target in between breaks the
                        // beam, but for loose cargo and what the holder doesn't collide with either.
                        let passes_by = |entity: Entity| {
                            layers
                                .get(entity)
                                .is_ok_and(|layers| !holder_layers.interacts_with(*layers))
                        };
                        let blocked = Dir2::new(to_anchor).ok().and_then(|dir| {
                            spatial.cast_ray_predicate(
                                holder_pos.0,
                                dir,
                                (distance - 0.05).max(0.0),
                                true,
                                &filter,
                                &|entity| {
                                    intact(entity)
                                        && !passes_by(entity)
                                        && !pickup_states.contains(entity)
                                        && !canisters.contains(entity)
                                },
                            )
                        });
                        let next_pull = match pull {
                            _ if blocked.is_some_and(|hit| hit.entity != target) => None,
                            BeamPull::Rope { .. } if taken_in.contains(&target) => None,
                            BeamPull::Rope { length } => {
                                (distance <= length + config.break_stretch).then(|| {
                                    let reeled = length - reel * config.reel_speed * dt;
                                    BeamPull::Rope {
                                        length: reeled.clamp(config.min_length, config.range),
                                    }
                                })
                            }
                            BeamPull::Dock => {
                                (distance <= config.range + config.break_stretch).then_some(pull)
                            }
                            BeamPull::TakeIn { until_tick } => {
                                (tick.0 < until_tick).then_some(pull)
                            }
                        };
                        next_pull.map_or(TractorBeam::Broken, |pull| TractorBeam::Attached {
                            target,
                            local_anchor,
                            pull,
                            tension,
                        })
                    }
                }
            }
            TractorBeam::Broken => TractorBeam::Broken,
        };
        if let Some(pickup) = taking_in.filter(|_| next.taking_in().is_none()) {
            slow_down_beside(&mut velocities, pickup, holder, config.reel_speed);
        }
        beam.set_if_neq(next);
    }
}

/// Leaves `body` no faster than `max_speed` (m/s) relative to `holder`. Does nothing if
/// either is gone.
pub(crate) fn slow_down_beside(
    velocities: &mut Query<&mut LinearVelocity, impl QueryFilter>,
    body: Entity,
    holder: Entity,
    max_speed: f32,
) {
    if let Ok([mut velocity, holder_velocity]) = velocities.get_many_mut([body, holder]) {
        let relative = velocity.0 - holder_velocity.0;
        velocity.0 = holder_velocity.0 + relative.clamp_length_max(max_speed);
    }
}

/// Rope force between holder and anchor.
pub(crate) fn apply_beam_forces(
    config: Res<BeamConfig>,
    mut holders: Query<(Entity, &mut TractorBeam, Has<Ship>)>,
    mut bodies: Query<(Forces, &ComputedMass)>,
) {
    let omega = TAU * config.frequency;
    for (holder, mut beam, is_ship) in &mut holders {
        let max_force = config.max_force(is_ship);
        let TractorBeam::Attached {
            target,
            local_anchor,
            pull,
            ref mut tension,
        } = *beam
        else {
            continue;
        };
        let length = match pull {
            BeamPull::Rope { length } => length,
            BeamPull::TakeIn { .. } => {
                *tension = 0.0;
                continue;
            }
            // `docking::reel_in_ships` pulls, harder and more precisely than a rope.
            BeamPull::Dock => continue,
        };
        let Ok(
            [
                (mut holder_forces, holder_mass),
                (mut target_forces, target_mass),
            ],
        ) = bodies.get_many_mut([holder, target])
        else {
            continue;
        };

        let holder_point = holder_forces.position();
        let anchor = target_forces.position() + target_forces.rotation() * local_anchor;
        let delta = anchor - holder_point;
        let distance = delta.length();
        let stretch = distance - length;
        if stretch <= 0.0 || distance < 1e-4 {
            *tension = 0.0; // slack rope
            continue;
        }
        let dir = delta / distance;

        // Relative velocity along the rope (positive = separating).
        let separating =
            (target_forces.velocity_at_point(anchor) - holder_forces.linear_velocity()).dot(dir);

        let (m1, m2) = (holder_mass.value(), target_mass.value());
        let reduced_mass = if m1.is_finite() && m2.is_finite() {
            m1 * m2 / (m1 + m2)
        } else {
            m1.min(m2)
        };
        let magnitude = (reduced_mass
            * (omega * omega * stretch + 2.0 * config.damping_ratio * omega * separating))
            .clamp(0.0, max_force);

        holder_forces.apply_force(dir * magnitude);
        target_forces.apply_force_at_point(-dir * magnitude, anchor);
        *tension = magnitude / max_force;
    }
}

/// How hard (N) beams pulled `body` in the last tick, all together. The pull of the beam it
/// holds itself isn't among them.
pub(crate) fn pull_on(
    body: Entity,
    holders: &Query<(&TractorBeam, Has<Ship>)>,
    config: &BeamConfig,
) -> f32 {
    holders
        .iter()
        .filter_map(|(beam, is_ship)| match *beam {
            TractorBeam::Attached {
                target, tension, ..
            } if target == body => Some(tension * config.max_force(is_ship)),
            TractorBeam::Attached { .. }
            | TractorBeam::Idle
            | TractorBeam::Searching { .. }
            | TractorBeam::Broken => None,
        })
        .sum()
}

/// Bodies towed, or with a ship clamped on, remember their holder; the record expires
/// `throw_credit_ticks` after release. Of the two, the beam counts: its holder is the one a
/// towed rock may run into.
pub(crate) fn mark_thrown(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<BeamConfig>,
    clamps: Query<(Entity, &Clamp)>,
    holders: Query<(Entity, &TractorBeam)>,
    thrown: Query<(Entity, &ThrownBy)>,
) {
    for (entity, thrown_by) in &thrown {
        if !thrown_by.is_active(*tick) {
            commands.entity(entity).remove::<ThrownBy>();
        }
    }
    let until_tick = tick.0 + config.throw_credit_ticks as u64;
    let pushed = clamps
        .iter()
        .filter_map(|(ship, clamp)| Some((ship, clamp.weld()?.base)));
    let towed = holders.iter().filter_map(|(holder, beam)| match *beam {
        TractorBeam::Attached { target, .. } => Some((holder, target)),
        TractorBeam::Idle | TractorBeam::Searching { .. } | TractorBeam::Broken => None,
    });
    for (holder, target) in pushed.chain(towed) {
        commands
            .entity(target)
            .try_insert(ThrownBy { holder, until_tick });
    }
}
