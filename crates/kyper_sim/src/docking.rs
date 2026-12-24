//! Docking (`docs/PLAN.md` §6.5): how a caller gets aboard its evac transport in permadeath
//! matches.
//!
//! With the tractor beam on the rear end of its waiting transport ([`dock_spot`]), a press of
//! the attach button starts it ([`TransportState::Docking`]). The transport stands still and
//! its winch reels the ship in along the beam, whichever way the ship points and whether its
//! engines work or not, until it is lined up behind the berth, nose to the stern
//! ([`DockingStage::ReelingIn`]). There the transport's arms close on it
//! ([`DockingStage::Gripping`]). Up to then the ship can let go, and so does anything that
//! breaks the beam: the transport waits on, or leaves if its time ran out meanwhile.
//!
//! Once the arms have gripped, there is no way back: the ship is aboard
//! ([`ShipInactive::Aboard`]) with its cargo. The arms pull it into the berth
//! ([`TransportState::Berthing`]) and only then does the transport fly off, the ship in its
//! arms ([`carry_callers`]). From the grip on, the transport's collider covers the ship too,
//! so a shot at the one hits the other.
//!
//! Everything but boarding is predicted: the state is part of the [`Transport`], and the
//! caller's beam is on [`BeamPull::Dock`] as long as it is reeled in or gripped.

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::beam::{BeamConfig, BeamPull, TractorBeam};
use crate::canister_mount::CanisterMounts;
use crate::clamp::Clamp;
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::ship::{Ship, ShipInactive};
use crate::ship_stats::ShipStats;
use crate::transport::{Course, Transport, TransportConfig, TransportState};
use crate::{SimSet, SimTick};

/// How a transport takes its caller in. Part of the [`TransportConfig`].
#[derive(Reflect, Debug, Clone)]
pub struct DockingConfig {
    /// The last this many metres of the hull are its rear end, which the beam has to hold.
    pub stern_length: f32,
    /// How far (m) behind the stern the ship's nose is as the arms grip it.
    pub grip_gap: f32,
    /// How far (m) in from the stern its nose ends up in the berth.
    pub berth_depth: f32,
    /// Top speed (m/s) of the winch, and how long (s) it takes to close a gap: the closer,
    /// the slower it goes.
    pub reel_speed: f32,
    pub settle_secs: f32,
    /// The hardest (m/s²) the winch pulls.
    pub reel_acceleration: f32,
    /// How fast (rad/s) it turns the ship at most, and how hard (rad/s²).
    pub turn_rate: f32,
    pub turn_acceleration: f32,
    /// The arms close once the ship is this close (m) to its place, points along the
    /// transport within this angle (rad), and moves no faster than this (m/s).
    pub grip_distance: f32,
    pub grip_angle: f32,
    pub grip_speed: f32,
    /// Closing arms open again if the ship is dragged this far (m) from its place.
    pub slip_distance: f32,
    /// Reeling in gives up after this many ticks (blocked, or somebody holds the ship back).
    pub reel_ticks: u32,
    /// How long (ticks) the arms take to close on the ship, and to pull it into the berth.
    pub grip_ticks: u32,
    pub berth_ticks: u32,
}

impl Default for DockingConfig {
    fn default() -> Self {
        Self {
            stern_length: 1.5,
            grip_gap: 1.2,
            berth_depth: 2.2,
            reel_speed: 9.0,
            settle_secs: 0.5,
            reel_acceleration: 18.0,
            turn_rate: 3.0,
            turn_acceleration: 14.0,
            grip_distance: 0.25,
            grip_angle: 0.08,
            grip_speed: 0.6,
            slip_distance: 1.0,
            reel_ticks: 64 * 10,
            grip_ticks: 52,
            berth_ticks: 90,
        }
    }
}

/// How far a transport has got hold of its caller, which can still let go.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DockingStage {
    /// The winch reels it in along the beam. Gives up at `until_tick`.
    ReelingIn { until_tick: u64 },
    /// It is in place and the arms close on it until `until_tick`.
    Gripping { until_tick: u64 },
}

/// Why a press of the attach button starts no docking.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DockRefusal {
    /// The beam holds no transport.
    NoTransportOnBeam,
    /// Somebody else called it.
    NotTheCaller,
    /// It doesn't wait for its caller to dock: it takes crystals over the beam (respawn
    /// matches), already docks with it, or is leaving.
    NotWaiting,
    /// The beam holds it, but not by its rear end.
    NotTheStern,
}

/// The transport `ship` docks with if it presses the attach button now, otherwise why it
/// can't: the one that waits for it, if its beam holds that by the rear end.
pub fn dock_spot<'a>(
    config: &TransportConfig,
    ship: Entity,
    beam: &TractorBeam,
    transport_of: impl FnOnce(Entity) -> Option<&'a Transport>,
) -> Result<Entity, DockRefusal> {
    let TractorBeam::Attached {
        target,
        local_anchor,
        ..
    } = *beam
    else {
        return Err(DockRefusal::NoTransportOnBeam);
    };
    let transport = transport_of(target).ok_or(DockRefusal::NoTransportOnBeam)?;
    if transport.caller != ship {
        return Err(DockRefusal::NotTheCaller);
    }
    let TransportState::Waiting { .. } = transport.state else {
        return Err(DockRefusal::NotWaiting);
    };
    if !config.is_on_stern(local_anchor) {
        return Err(DockRefusal::NotTheStern);
    }
    Ok(target)
}

impl TransportConfig {
    /// Whether `local`, a point of the hull in the transport's frame, is on its rear end.
    pub fn is_on_stern(&self, local: Vec2) -> bool {
        local.y <= -self.half_size.y + self.docking.stern_length
    }

    /// The middle of the stern in the transport's frame, where the winch is.
    pub fn winch(&self) -> Vec2 {
        Vec2::NEG_Y * self.half_size.y
    }

    /// Where the centre of a ship is in the transport's frame as the arms grip it. It points
    /// the same way as the transport, as in the berth.
    pub fn grip_place(&self, ship: &ShipStats) -> Vec2 {
        self.place_behind_stern(ship, self.docking.grip_gap)
    }

    /// Where the centre of a ship is in the berth, in the transport's frame.
    pub fn berth_place(&self, ship: &ShipStats) -> Vec2 {
        self.place_behind_stern(ship, -self.docking.berth_depth)
    }

    /// Centred behind the stern, the nose `gap` (m) off it.
    fn place_behind_stern(&self, ship: &ShipStats, gap: f32) -> Vec2 {
        let bounds = ship.bounds();
        Vec2::new(-bounds.center().x, -self.half_size.y - gap - bounds.max.y)
    }

    /// Where a ship in the arms of a transport in `state` is at `tick`, in its frame: on its
    /// way from where they gripped it into the berth, starting and stopping gently. `None`
    /// while no ship is in them.
    pub fn place_in_arms(
        &self,
        state: TransportState,
        ship: &ShipStats,
        tick: f32,
    ) -> Option<Vec2> {
        let share = match state {
            TransportState::Berthing { until_tick } => {
                let left = until_tick as f32 - tick;
                1.0 - (left / self.docking.berth_ticks.max(1) as f32).clamp(0.0, 1.0)
            }
            TransportState::Departing { .. } => 1.0,
            TransportState::WarpingIn { .. }
            | TransportState::Aborted { .. }
            | TransportState::Waiting { .. }
            | TransportState::Docking { .. }
            | TransportState::Loading { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => return None,
        };
        let share = share.smoothstep(0.0, 1.0);
        Some(self.grip_place(ship).lerp(self.berth_place(ship), share))
    }

    /// Where the winch pulls a ship at `here` next, on its way to `place` (both in the
    /// transport's frame): straight there from behind; from beside the hull, back past the
    /// stern first, so it doesn't scrape round the corner.
    fn way_into_place(&self, here: Vec2, place: Vec2, ship: &ShipStats) -> Vec2 {
        /// How much (m) further back the way leads per metre off the middle, and at most.
        const FUNNEL_SLOPE: f32 = 0.6;
        const FUNNEL_DEPTH: f32 = 3.0;
        const CLEARANCE: f32 = 0.5;
        let aside = here.x - place.x;
        let funnel = ((aside.abs() - 0.3).max(0.0) * FUNNEL_SLOPE).min(FUNNEL_DEPTH);
        let far_enough_back = place.y - funnel;
        // 0 behind the funnel's edge, 1 well ahead of it.
        let ahead = ((here.y - far_enough_back) / 2.0).clamp(0.0, 1.0);
        let clear_of_flank = self.half_size.x + ship.hull_reach() + CLEARANCE;
        let beside = if here.y > -self.half_size.y - ship.hull_reach() {
            aside.signum() * aside.abs().max(clear_of_flank)
        } else {
            aside
        };
        Vec2::new(place.x + beside * ahead, far_enough_back)
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<DockingStage>()
        .add_systems(
            FixedUpdate,
            press_docking
                .in_set(SimSet::Control)
                .after(crate::ship::rebuild_ships)
                .before(crate::clamp::press_clamps),
        )
        .add_systems(
            FixedUpdate,
            reel_in_ships
                .in_set(SimSet::Beams)
                .after(crate::beam::apply_beam_forces)
                .before(crate::beam::mark_thrown),
        );
}

/// A press of the attach button starts docking with the transport the beam holds by its rear
/// end. One that lets go breaks it off, as long as the arms haven't gripped.
fn press_docking(
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    mut ships: Query<
        (
            Entity,
            &ShipInput,
            &PreviousShipInput,
            &mut TractorBeam,
            &Clamp,
            &Position,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    mut transports: Query<(&mut Transport, &Position, &Rotation), Without<Ship>>,
) {
    for (ship, input, previous, mut beam, clamp, position) in &mut ships {
        let attaches = input.attach && !previous.0.attach;
        let lets_go = input.let_go && !previous.0.let_go;
        if let Some(target) = beam.docks_with() {
            if lets_go
                && let Ok((mut transport, transport_position, rotation)) =
                    transports.get_mut(target)
                && let TransportState::Docking { departs_tick, .. } = transport.state
            {
                transport.state = TransportState::Waiting { departs_tick };
                let winch = transport_position.0 + *rotation * config.winch();
                beam.let_out(winch.distance(position.0));
            }
            continue;
        }
        if !attaches || *clamp != Clamp::Open {
            continue;
        }
        let transport_of = |entity| transports.get(entity).ok().map(|(transport, ..)| transport);
        let Ok(target) = dock_spot(&config, ship, &beam, transport_of) else {
            continue;
        };
        if let Ok((mut transport, ..)) = transports.get_mut(target)
            && let TransportState::Waiting { departs_tick } = transport.state
        {
            transport.state = TransportState::Docking {
                departs_tick,
                stage: DockingStage::ReelingIn {
                    until_tick: tick.0 + config.docking.reel_ticks as u64,
                },
            };
            *beam = TractorBeam::Attached {
                target,
                local_anchor: config.winch(),
                pull: BeamPull::Dock,
                tension: 0.0,
            };
        }
    }
}

/// The winch pulls a ship on [`BeamPull::Dock`] to its place behind the berth, turns it to
/// point along the transport, and holds it there while the arms close.
fn reel_in_ships(
    config: Res<TransportConfig>,
    beam_config: Res<BeamConfig>,
    transports: Query<
        (&Position, &Rotation, &LinearVelocity, &AngularVelocity),
        (With<Transport>, Without<Ship>),
    >,
    mut ships: Query<
        (&mut TractorBeam, &ShipStats, &ComputedMass, Forces),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    /// How fast (s) the winch makes up a difference in velocity, and in spin.
    const RESPONSE_SECS: f32 = 0.15;
    /// How long (s) it takes to turn the ship the rest of the way.
    const TURN_SETTLE_SECS: f32 = 0.3;
    let docking = &config.docking;
    for (mut beam, stats, mass, mut forces) in &mut ships {
        let Some(Ok((position, rotation, velocity, spin))) =
            beam.docks_with().map(|target| transports.get(target))
        else {
            continue;
        };
        let here = rotation.inverse() * (forces.position() - position.0);
        let next = config.way_into_place(here, config.grip_place(stats), stats);
        let to_next = *rotation * (next - here);
        let closing =
            (to_next / docking.settle_secs.max(1e-3)).clamp_length_max(docking.reel_speed);
        // Of the place, which turns with the transport.
        let place_velocity = velocity.0 + spin.0 * (forces.position() - position.0).perp();
        let pull = ((place_velocity + closing - forces.linear_velocity()) / RESPONSE_SECS)
            .clamp_length_max(docking.reel_acceleration);
        forces.apply_linear_acceleration(pull);

        let error = (forces.rotation() * Vec2::Y).angle_to(*rotation * Vec2::Y);
        let turn = (error / TURN_SETTLE_SECS).clamp(-docking.turn_rate, docking.turn_rate);
        let twist = ((spin.0 + turn - forces.angular_velocity()) / RESPONSE_SECS)
            .clamp(-docking.turn_acceleration, docking.turn_acceleration);
        forces.apply_angular_acceleration(twist);

        if let TractorBeam::Attached { tension, .. } = &mut *beam {
            let force = pull.length() * mass.value();
            *tension = (force / beam_config.ship_max_force.max(1e-6)).min(1.0);
        }
    }
}

/// Runs docking on: the arms close once the ship is in place, and open again if it is dragged
/// out; it is over without the beam, or when reeling in takes too long. Once the arms have
/// gripped, the ship goes aboard (see [`board`]), which is the authority's call: until its
/// word arrives, a client holds the ship where it is. In the berth, the transport departs.
pub(crate) fn run_docking(
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    role: Res<crate::SimRole>,
    mut transports: Query<
        (
            Entity,
            &mut Transport,
            &Position,
            &Rotation,
            &LinearVelocity,
        ),
        Without<Ship>,
    >,
    mut ships: Query<
        (
            &mut TractorBeam,
            &ShipStats,
            &Position,
            &Rotation,
            &LinearVelocity,
            &mut Hold,
            &mut CanisterMounts,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    mut commands: Commands,
) {
    let docking = &config.docking;
    for (entity, mut transport, position, rotation, velocity) in &mut transports {
        let (departs_tick, stage) = match transport.state {
            TransportState::Docking {
                departs_tick,
                stage,
            } => (departs_tick, stage),
            TransportState::Berthing { until_tick } => {
                if tick.0 >= until_tick {
                    transport.state = TransportState::Departing {
                        course: Course::Holding,
                    };
                }
                continue;
            }
            TransportState::WarpingIn { .. }
            | TransportState::Aborted { .. }
            | TransportState::Waiting { .. }
            | TransportState::Loading { .. }
            | TransportState::Departing { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => continue,
        };
        let wait_on = TransportState::Waiting { departs_tick };
        // Out of play, it is gone: `fly_transports` sees to that.
        let Ok((
            mut beam,
            stats,
            ship_position,
            ship_rotation,
            ship_velocity,
            mut hold,
            mut mounts,
        )) = ships.get_mut(transport.caller)
        else {
            continue;
        };
        if beam.docks_with() != Some(entity) {
            transport.state = wait_on;
            continue;
        }
        let place = position.0 + *rotation * config.grip_place(stats);
        let off_place = ship_position.0.distance(place);
        let next = match stage {
            DockingStage::ReelingIn { until_tick } => {
                let heading_error = (*ship_rotation * Vec2::Y).angle_to(*rotation * Vec2::Y);
                let in_place = off_place <= docking.grip_distance
                    && heading_error.abs() <= docking.grip_angle
                    && ship_velocity.0.distance(velocity.0) <= docking.grip_speed;
                if in_place {
                    TransportState::Docking {
                        departs_tick,
                        stage: DockingStage::Gripping {
                            until_tick: tick.0 + docking.grip_ticks as u64,
                        },
                    }
                } else if tick.0 >= until_tick {
                    let winch = position.0 + *rotation * config.winch();
                    beam.let_out(winch.distance(ship_position.0));
                    wait_on
                } else {
                    continue;
                }
            }
            DockingStage::Gripping { .. } if off_place > docking.slip_distance => {
                TransportState::Docking {
                    departs_tick,
                    stage: DockingStage::ReelingIn {
                        until_tick: tick.0 + docking.reel_ticks as u64,
                    },
                }
            }
            DockingStage::Gripping { until_tick } => {
                if tick.0 < until_tick || !role.is_authoritative() {
                    continue;
                }
                board(&mut transport, &mut hold, &mut mounts, &config);
                *beam = TractorBeam::Idle;
                commands
                    .entity(transport.caller)
                    .insert(ShipInactive::Aboard);
                TransportState::Berthing {
                    until_tick: tick.0 + docking.berth_ticks as u64,
                }
            }
        };
        transport.state = next;
    }
}

/// The caller's crystals and the canisters on its mounts go into the transport, joining the
/// canisters it collected. With every container shot open, the caller keeps its crystals (it
/// can't bank them).
fn board(
    transport: &mut Transport,
    hold: &mut Hold,
    mounts: &mut CanisterMounts,
    config: &TransportConfig,
) {
    let mut load = hold.crystals();
    for (_, canister) in mounts.release_all() {
        load.add(canister.crystals);
    }
    let left = transport.stow(load, config.container_capacity);
    hold.set_crystals(left);
}

/// The caller rides along in the arms of its transport, also so that its camera follows it
/// out.
pub(crate) fn carry_callers(
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    transports: Query<(&Transport, &Position, &Rotation), Without<Ship>>,
    mut ships: Query<(&mut Position, &mut Rotation, &ShipStats), (With<Ship>, With<ShipInactive>)>,
) {
    for (transport, position, rotation) in &transports {
        let Ok((mut ship_position, mut ship_rotation, stats)) = ships.get_mut(transport.caller)
        else {
            continue;
        };
        if let Some(place) = config.place_in_arms(transport.state, stats, tick.0 as f32) {
            ship_position.0 = position.0 + *rotation * place;
            *ship_rotation = *rotation;
        }
    }
}

/// The part of a transport's collider that covers the ship in its arms.
#[derive(Component, PartialEq)]
pub(crate) struct CoversShip(Rect);

/// Keeps a transport's collider covering the ship in its arms, from the grip on, following it
/// into the berth. Derived from the state on every instance.
#[allow(clippy::type_complexity)]
pub(crate) fn cover_ships_in_arms(
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    transports: Query<(Entity, &Transport, Option<&CoversShip>)>,
    ships: Query<&ShipStats>,
    mut commands: Commands,
) {
    for (entity, transport, covers) in &transports {
        let carried = config.area_in_arms(transport, &ships, *tick);
        match (carried, covers) {
            (Some(area), Some(covers)) if covers.0 == area => {}
            (Some(area), _) => {
                commands
                    .entity(entity)
                    .insert((config.collider(Some(area)), CoversShip(area)));
            }
            (None, Some(_)) => {
                commands
                    .entity(entity)
                    .insert(config.collider(None))
                    .remove::<CoversShip>();
            }
            (None, None) => {}
        }
    }
}

impl TransportConfig {
    /// What the ship in a transport's arms takes up, in the transport's frame.
    pub(crate) fn area_in_arms(
        &self,
        transport: &Transport,
        ships: &Query<&ShipStats>,
        tick: SimTick,
    ) -> Option<Rect> {
        let stats = ships.get(transport.caller).ok()?;
        let place = self.place_in_arms(transport.state, stats, tick.0 as f32)?;
        let bounds = stats.bounds();
        Some(Rect::from_corners(place + bounds.min, place + bounds.max))
    }

    /// The hull, and what the ship in its arms takes up (`carried`), in the transport's frame.
    pub(crate) fn hull_areas(&self, carried: Option<Rect>) -> impl Iterator<Item = Rect> {
        std::iter::once(Rect::from_center_half_size(Vec2::ZERO, self.half_size)).chain(carried)
    }

    /// The transport's collider, `margin` (m) wider all round.
    pub(crate) fn inflated_collider(&self, carried: Option<Rect>, margin: f32) -> Collider {
        let parts: Vec<_> = self
            .hull_areas(carried)
            .map(|area| area.inflate(margin))
            .map(|area| {
                let part = Collider::rectangle(area.width(), area.height());
                (area.center(), 0.0, part)
            })
            .collect();
        match carried {
            // The hull is centred.
            None => parts[0].2.clone(),
            Some(_) => Collider::compound(parts),
        }
    }

    pub(crate) fn collider(&self, carried: Option<Rect>) -> Collider {
        self.inflated_collider(carried, 0.0)
    }
}
