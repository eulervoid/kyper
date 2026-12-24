//! Evac transports: how ships bank their cargo and end a run.
//!
//! Holding the beacon button inside an extraction zone ([`crate::extraction_zone`]) calls a
//! transport to where the ship is. Each ship can have one transport coming for it at a time.
//! It warps in from hyperspace along a lane from the arena edge, which everyone sees for a while beforehand: if debris blocks the lane by then,
//! the warp aborts and the caller has to wait before calling again. Otherwise the transport
//! knocks aside what is left in the lane, hurts the ships there, and waits at the beacon.
//! What happens then depends on the match's [`DeathRule`]:
//! - **Permadeath:** the caller docks ([`crate::docking`]) and flies out in the transport's
//!   arms with its cargo, ending its run.
//! - **Respawn:** the caller tethers the transport with its tractor beam, and its crystals
//!   move across while the beam holds. The transport leaves once it is full enough, after a
//!   while, or once fire has worn its shield down to half, and the caller stays in the arena.
//!
//! Either way, a transport collects loose canisters that come within a few metres of its
//! hull while it waits or loads: it draws them in and stows their crystals, for its
//! caller, whoever filled them, until its containers are full. Only what a docking ship
//! brings aboard goes on top.
//!
//! The cargo is banked only once the transport leaves the arena, so anyone can shoot it
//! down on the way: a strong shield ([`Shield`], like a ship's) guards a weak hull, so it
//! takes a sustained attack to break, and then only a few more shots. It holds its load in
//! cargo containers along its flanks, which, once the shield is down, take the hits that
//! land on them in place of the hull: one shot open spills its share and the transport
//! flies on with the rest. Shot down, it spills what is left in the others.
//!
//! At the beacon it already turns towards its way out, as far as nothing is in its way. Leaving,
//! it takes the shortest route out (straight across the nearest side of the arena)
//! and steers around rocks and hazards rather than shoving them, waiting for a gap if it must.
//! At the edge it warps out.

use std::f32::consts::{FRAC_PI_4, TAU};

use avian2d::prelude::*;
use bevy::{
    ecs::{entity::MapEntities, system::SystemParam},
    prelude::*,
};
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, ArenaPart};
use crate::beam::TractorBeam;
use crate::canister::Canister;
use crate::crystal::{CrystalConfig, Crystals, Spill, spawn_crystal_pickups};
use crate::docking::{
    DockingConfig, DockingStage, carry_callers, cover_ships_in_arms, run_docking,
};
use crate::extraction_zone::{ExtractionZone, zone_at};
use crate::health::{
    Damage, DamageKind, Destroyed, Health, HitArea, HitZone, HitZoneDestroyed, HitZones, Shield,
};
use crate::hold::Hold;
use crate::input::ShipInput;
use crate::light::Exposure;
use crate::loadout::{Haul, Loadout};
use crate::match_loop::{DeathRule, MatchSettings, MatchState};
use crate::mine::Mine;
use crate::part_damage::PartConditions;
use crate::pickup::{Pickup, PickupConfig};
use crate::rng::SimRng;
use crate::seeker::Seeker;
use crate::ship::{NextRuns, Ship, ShipInactive};
use crate::ship_end::ShipEnd;
use crate::ship_stats::ShipStats;
use crate::slice::CrossSection;
use crate::weapon::Weapons;
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct TransportConfig {
    /// How long (ticks) the beacon button must be held to call a transport.
    pub beacon_hold_ticks: u32,
    /// How long (ticks) the lane is shown before the transport warps in along it.
    pub telegraph_ticks: u32,
    /// Width (m) of the lane: as wide as the transport.
    pub lane_width: f32,
    /// Lanes the call considers, as angles (rad) from the straight line out of the arena
    /// through the beacon. It takes the one with the least debris; ties go to the earlier one.
    pub lane_angles: Vec<f32>,
    /// The warp aborts if the debris overlapping the lane covers more than this (m²).
    pub blocking_area: f32,
    /// Damage dealt to ships in the lane when the transport warps in.
    pub warp_in_damage: f32,
    /// Velocity change (m/s) that knocks bodies in the lane sideways out of it on warp-in.
    pub warp_in_knock_speed: f32,
    /// How long (ticks) after a blocked lane the caller has to wait to call again.
    pub abort_cooldown_ticks: u32,
    /// How long (ticks) a transport waits at the beacon for its caller to dock (permadeath).
    pub wait_ticks: u32,
    /// How long (ticks) a transport waits at the beacon to be loaded over the tether
    /// (respawn), unless it fills up or flees fire first.
    pub loading_ticks: u32,
    /// A loading transport under fire keeps loading while its shield holds more than this
    /// share of its charge, so a stray shot doesn't end an extraction, and flees once it is
    /// down to it.
    pub flee_shield_fraction: f32,
    /// Where the cargo containers are, in the transport's frame: two a row along the flanks,
    /// in fill order (front to back, left then right). Shots land on the hull's outline, so
    /// each reaches out to it. The model's containers (`tools/cad/kyper_cad/transport.py`)
    /// have these footprints.
    pub containers: [Rect; CONTAINERS],
    /// Units each container holds when full. A loading transport leaves once all of them are
    /// full.
    pub container_capacity: u32,
    /// Damage that shoots a container open.
    pub container_health: f32,
    /// How long (ticks) a transport that leaves on time still takes crystals over the
    /// tether as it flies off, until it is full. One that flees fire, or loses its caller,
    /// takes no more.
    pub loading_grace_ticks: u32,
    /// One unit moves across a tether every this many ticks.
    pub transfer_ticks: u32,
    /// Acceleration and braking (m/s²) while leaving.
    pub departure_accel: f32,
    pub departure_speed: f32,
    /// How fast (rad/s) a leaving transport turns.
    pub turn_rate: f32,
    /// How far (m) ahead a heading must be clear of obstacles to be taken.
    pub lookahead: f32,
    /// Gap (m) a planned heading keeps between the hull and obstacles.
    pub clearance: f32,
    /// Largest angle (rad) between a leaving transport's heading and the direct way out.
    pub max_deviation: f32,
    /// A leaving transport plans its heading again every this many ticks, as rocks drift.
    pub replan_ticks: u32,
    /// How fast (rad/s) a transport at the beacon turns towards its way out, slowly enough
    /// to keep a beam on its rear end, and how quickly (rad/s²) it starts and stops.
    pub waiting_turn_rate: f32,
    pub waiting_turn_acceleration: f32,
    /// How far (m) anything has to be from the hull all the way round for it to turn there.
    pub turning_clearance: f32,
    pub docking: DockingConfig,
    /// Loose canisters this close (m) to the hull of a transport that collects them are
    /// drawn in, at up to `canister_pull_speed` (m/s, relative to the transport) and
    /// `canister_pull_acceleration` (m/s²): gentle enough that a beam towing one away wins.
    pub canister_pull_range: f32,
    pub canister_pull_speed: f32,
    pub canister_pull_acceleration: f32,
    /// A canister whose centre comes this close (m) to the hull goes aboard: about touching.
    pub canister_collect_range: f32,
    pub half_size: Vec2,
    /// The hull behind the shield: a few cannon hits once the shield is down.
    pub max_health: f32,
    /// Three times a ship's: a lone cannon needs a sustained attack to break it.
    pub max_shield: f32,
}

impl Default for TransportConfig {
    fn default() -> Self {
        let half_size = Vec2::new(2.5, 7.0);
        Self {
            beacon_hold_ticks: 96,
            telegraph_ticks: 64 * 8,
            lane_width: half_size.x * 2.0,
            lane_angles: vec![0.0, -0.26, 0.26, -0.52, 0.52],
            blocking_area: 6.0,
            warp_in_damage: 100.0,
            warp_in_knock_speed: 12.0,
            abort_cooldown_ticks: 64 * 6,
            wait_ticks: 64 * 10,
            loading_ticks: 64 * 45,
            flee_shield_fraction: 0.5,
            containers: container_areas(half_size),
            container_capacity: 34,
            container_health: 30.0,
            loading_grace_ticks: 64 * 3,
            transfer_ticks: 4,
            departure_accel: 2.0,
            departure_speed: 10.0,
            turn_rate: 0.6,
            lookahead: 25.0,
            clearance: 1.0,
            max_deviation: FRAC_PI_4,
            replan_ticks: 8,
            waiting_turn_rate: 0.4,
            waiting_turn_acceleration: 0.5,
            turning_clearance: 0.5,
            docking: DockingConfig::default(),
            canister_pull_range: 6.0,
            canister_pull_speed: 4.0,
            canister_pull_acceleration: 8.0,
            canister_collect_range: 1.0,
            half_size,
            max_health: 60.0,
            max_shield: 300.0,
        }
    }
}

/// How many cargo containers a transport has.
pub const CONTAINERS: usize = 6;

/// The containers' footprints on a hull of `half_size` (see [`TransportConfig::containers`]).
fn container_areas(half_size: Vec2) -> [Rect; CONTAINERS] {
    const ROWS: [f32; 3] = [4.75, 3.65, 2.55];
    const INBOARD: f32 = 0.9;
    const HALF_LENGTH: f32 = 0.5;
    std::array::from_fn(|index| {
        let y = ROWS[index / 2];
        let side = if index % 2 == 0 { -1.0 } else { 1.0 };
        Rect::from_corners(
            Vec2::new(side * INBOARD, y - HALF_LENGTH),
            Vec2::new(side * half_size.x, y + HALF_LENGTH),
        )
    })
}

#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Transport {
    /// The ship that called it. Only the caller can dock with it or load it.
    pub caller: Entity,
    /// Where the caller was when the call went out. The transport warps in here and waits.
    pub beacon: Vec2,
    pub state: TransportState,
    /// Its load, filled in order (see [`TransportConfig::containers`]).
    pub containers: [Container; CONTAINERS],
}

/// A cargo container on a transport.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Container {
    Intact {
        crystals: Crystals,
    },
    /// Shot open: it spilled what it held and takes no more.
    Breached,
}

impl Container {
    pub const EMPTY: Container = Container::Intact {
        crystals: Crystals::NONE,
    };

    /// The crystals it holds, which bank or spill with it.
    pub fn crystals(self) -> Crystals {
        match self {
            Container::Intact { crystals } => crystals,
            Container::Breached => Crystals::NONE,
        }
    }
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum TransportState {
    /// Still in hyperspace: its lane is shown until it warps in along it at `warp_tick`,
    /// if the lane is clear by then.
    WarpingIn { lane: Lane, warp_tick: u64 },
    /// The lane was blocked, so it never came. Its caller can call again from `retry_tick`.
    Aborted { retry_tick: u64 },
    /// At the beacon, waiting for the caller to dock (permadeath).
    Waiting { departs_tick: u64 },
    /// Taking the caller in, which can still let go: then it waits on. Its time doesn't run
    /// out meanwhile; past `departs_tick` it leaves as soon as docking is broken off.
    Docking {
        departs_tick: u64,
        stage: DockingStage,
    },
    /// The caller is aboard, and the arms pull it into the berth until `until_tick`.
    Berthing { until_tick: u64 },
    /// At the beacon, taking the caller's crystals over its tether (respawn).
    Loading { departs_tick: u64 },
    /// Leaving the arena with the caller in its arms and the load aboard.
    Departing { course: Course },
    /// Leaving the arena with the load it was given; the caller stays behind. Until
    /// `loads_until_tick` it still takes crystals over the tether.
    Hauling {
        course: Course,
        loads_until_tick: u64,
    },
    /// Leaving empty: the caller missed it, died, or loaded nothing, and it collected no
    /// canisters.
    LeavingEmpty { course: Course },
}

/// Where a leaving transport steers, as last planned.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Course {
    /// For this heading, which was clear for the lookahead when planned.
    Heading(Dir2),
    /// No heading near the direct way out is clear: braking to wait for a gap.
    Holding,
}

/// The straight strip from the arena edge along which a transport warps in. It ends where
/// the transport's nose ends up, so it covers the whole hull at the beacon.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Lane {
    pub start: Vec2,
    pub end: Vec2,
}

impl Lane {
    /// The lane through `beacon` that comes in from the arena edge along `outward`.
    fn towards(beacon: Vec2, outward: Dir2, arena: &ArenaConfig, config: &TransportConfig) -> Self {
        // Where the ray from the beacon along `outward` leaves the arena; at least a
        // transport length out for beacons on or beyond the edge.
        let reach = arena
            .distance_to_exit(beacon, outward)
            .max(config.half_size.y * 2.0);
        Self {
            start: beacon + outward * reach,
            end: beacon - outward * config.half_size.y,
        }
    }

    /// Unit direction a transport travels along the lane.
    pub fn direction(&self) -> Vec2 {
        (self.end - self.start).normalize_or(Vec2::Y)
    }

    pub fn length(&self) -> f32 {
        self.start.distance(self.end)
    }

    pub fn centre(&self) -> Vec2 {
        self.start.midpoint(self.end)
    }

    /// Rotation of the lane's rectangle: local +Y along the lane, as for transports.
    pub fn rotation(&self) -> Rotation {
        Rotation::radians(Vec2::Y.angle_to(self.direction()))
    }

    /// The lane's rectangle, to place at [`Lane::centre`] with [`Lane::rotation`].
    pub fn shape(&self, width: f32) -> Collider {
        Collider::rectangle(width, self.length())
    }

    /// The point on the lane's centre line closest to `point`.
    pub fn closest_point(&self, point: Vec2) -> Vec2 {
        let along = (point - self.start)
            .dot(self.direction())
            .clamp(0.0, self.length());
        self.start + self.direction() * along
    }
}

impl Transport {
    /// Warping in or waiting for its caller, which can't call another one meanwhile.
    pub fn is_coming_for_caller(&self) -> bool {
        match self.state {
            TransportState::WarpingIn { .. }
            | TransportState::Waiting { .. }
            | TransportState::Docking { .. }
            | TransportState::Loading { .. } => true,
            TransportState::Aborted { .. }
            | TransportState::Berthing { .. }
            | TransportState::Departing { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => false,
        }
    }

    /// The crystals aboard: what its intact containers hold.
    pub fn load(&self) -> Crystals {
        let mut load = Crystals::NONE;
        for container in &self.containers {
            load.add(container.crystals());
        }
        load
    }

    /// Units that still fit into its intact containers, each holding `capacity`.
    pub fn room(&self, capacity: u32) -> u32 {
        self.containers
            .iter()
            .map(|container| match container {
                Container::Intact { crystals } => capacity.saturating_sub(crystals.units()),
                Container::Breached => 0,
            })
            .sum()
    }

    /// Whether every intact container is full, so it takes no more over the tether and no
    /// more canisters.
    pub fn is_full(&self, capacity: u32) -> bool {
        self.room(capacity) == 0
    }

    /// Whether it collects canisters at `tick`: while its state lets it
    /// ([`TransportState::lets_canisters_aboard`]) and until it is full.
    pub fn collects_canisters(&self, tick: u64, capacity: u32) -> bool {
        self.state.lets_canisters_aboard(tick) && !self.is_full(capacity)
    }

    /// Stows `crystals`: each unit goes into the first intact container with room, then,
    /// once all are full, into the emptiest, as when a ship docks with more than fits.
    /// Returns what is left over when every container is breached.
    pub fn stow(&mut self, mut crystals: Crystals, capacity: u32) -> Crystals {
        while !crystals.is_empty() {
            let with_room = self.containers.iter().position(|container| {
                matches!(container, Container::Intact { crystals } if crystals.units() < capacity)
            });
            let emptiest = || {
                (0..CONTAINERS)
                    .filter(|&index| matches!(self.containers[index], Container::Intact { .. }))
                    .min_by_key(|&index| self.containers[index].crystals().units())
            };
            let Some(index) = with_room.or_else(emptiest) else {
                return crystals;
            };
            if let Container::Intact { crystals: held } = &mut self.containers[index] {
                held.add(crystals.take(1));
            }
        }
        Crystals::NONE
    }

    /// Whether the caller's beacon is held off: while this transport comes for it, or
    /// during the cooldown after a blocked lane.
    pub fn holds_off_caller(&self, tick: SimTick) -> bool {
        match self.state {
            TransportState::Aborted { retry_tick } => tick.0 < retry_tick,
            TransportState::WarpingIn { .. }
            | TransportState::Waiting { .. }
            | TransportState::Docking { .. }
            | TransportState::Loading { .. } => true,
            // Some have their caller aboard, so that ship can't call anyway. A hauling one
            // left its caller behind, free to call the next.
            TransportState::Berthing { .. }
            | TransportState::Departing { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => false,
        }
    }
}

impl TransportConfig {
    /// The next spin (rad/s) of a transport at the beacon that stops turning.
    fn steadied(&self, spin: f32, dt: f32) -> f32 {
        let step = self.waiting_turn_acceleration * 2.0 * dt;
        spin - spin.clamp(-step, step)
    }

    /// Units a transport holds with every container full.
    pub fn capacity(&self) -> u32 {
        self.container_capacity * CONTAINERS as u32
    }

    /// Distance from `point` to the hull of a transport at `position` (0 inside).
    pub fn distance_to_hull(&self, position: Vec2, rotation: Rotation, point: Vec2) -> f32 {
        let local = rotation.inverse() * (point - position);
        (local.abs() - self.half_size).max(Vec2::ZERO).length()
    }

    /// The point of the hull of a transport at `position` nearest to `point` (`point`
    /// itself inside).
    pub fn nearest_hull_point(&self, position: Vec2, rotation: Rotation, point: Vec2) -> Vec2 {
        let local = rotation.inverse() * (point - position);
        position + rotation * local.clamp(-self.half_size, self.half_size)
    }

    /// How long (s) a transport in `state` at `position` with `shield` stays in the arena
    /// from `tick` on, if it comes under fire then, at `shield_damage_rate` (per second):
    /// until it leaves the beacon (a loading one once the fire has worn its shield down to
    /// [`flee_shield_fraction`](Self::flee_shield_fraction)), plus its flight straight out to
    /// the edge. One at the beacon speeds up from a standstill; one already leaving is taken
    /// to be at full speed. `None` while it is in hyperspace.
    pub fn time_left_under_fire(
        &self,
        state: TransportState,
        position: Vec2,
        shield: &Shield,
        shield_damage_rate: f32,
        arena: &ArenaConfig,
        tick: u64,
    ) -> Option<f32> {
        // Reaching full speed from a standstill takes `v / a` and covers `v² / 2a`: half
        // that time is lost against flying at full speed all the way.
        let speeding_up = self.departure_speed / (2.0 * self.departure_accel);
        let secs_until = |until: u64| until.saturating_sub(tick) as f32 / crate::TICK_HZ as f32;
        let at_beacon = match state {
            TransportState::WarpingIn { .. } | TransportState::Aborted { .. } => return None,
            TransportState::Waiting { departs_tick } => secs_until(departs_tick) + speeding_up,
            TransportState::Docking { .. } => {
                let ticks = self.docking.grip_ticks + self.docking.berth_ticks;
                ticks as f32 / crate::TICK_HZ as f32 + speeding_up
            }
            TransportState::Berthing { until_tick } => secs_until(until_tick) + speeding_up,
            TransportState::Loading { .. } => {
                let to_flee = (shield.charge - shield.max * self.flee_shield_fraction).max(0.0);
                to_flee / shield_damage_rate.max(1e-3) + speeding_up
            }
            TransportState::Departing { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => 0.0,
        };
        let to_edge = arena.distance_to_edge(ArenaPart::Whole, position).max(0.0);
        let flight = to_edge / self.departure_speed;
        Some(at_beacon + flight)
    }
}

impl TransportState {
    /// Whether the transport is in the arena (rather than in hyperspace): only then does it
    /// collide and take hits, and only then is it drawn.
    pub fn is_materialised(self) -> bool {
        match self {
            TransportState::WarpingIn { .. } | TransportState::Aborted { .. } => false,
            TransportState::Waiting { .. }
            | TransportState::Docking { .. }
            | TransportState::Berthing { .. }
            | TransportState::Loading { .. }
            | TransportState::Departing { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => true,
        }
    }

    /// Whether the caller is aboard, in the arms.
    pub fn carries_caller(self) -> bool {
        match self {
            TransportState::Berthing { .. } | TransportState::Departing { .. } => true,
            TransportState::WarpingIn { .. }
            | TransportState::Aborted { .. }
            | TransportState::Waiting { .. }
            | TransportState::Docking { .. }
            | TransportState::Loading { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => false,
        }
    }

    /// Leaving empty, with its course still to be planned.
    pub fn leaving_empty() -> Self {
        TransportState::LeavingEmpty {
            course: Course::Holding,
        }
    }

    /// Leaving without its caller, with `load` units aboard (empty if none: then it takes no
    /// more), taking crystals over the tether until `loads_until_tick`, its course still to
    /// be planned.
    pub fn leaving_with(load: Crystals, loads_until_tick: u64) -> Self {
        if !load.is_empty() {
            TransportState::Hauling {
                course: Course::Holding,
                loads_until_tick,
            }
        } else {
            Self::leaving_empty()
        }
    }

    /// Whether canisters may go aboard at `tick`, if there is room
    /// ([`Transport::collects_canisters`]): while it waits, docks or loads at the beacon, and
    /// while it still takes cargo as it leaves.
    pub fn lets_canisters_aboard(self, tick: u64) -> bool {
        match self {
            TransportState::Waiting { .. } | TransportState::Docking { .. } => true,
            TransportState::Loading { .. }
            | TransportState::Hauling { .. }
            | TransportState::WarpingIn { .. }
            | TransportState::Aborted { .. }
            | TransportState::Berthing { .. }
            | TransportState::Departing { .. }
            | TransportState::LeavingEmpty { .. } => self.takes_cargo(tick),
        }
    }

    /// Whether it takes its caller's crystals over the tether at `tick`: while loading at the
    /// beacon, and for a while after it leaves (`TransportConfig::loading_grace_ticks`).
    pub fn takes_cargo(self, tick: u64) -> bool {
        match self {
            TransportState::Loading { .. } => true,
            TransportState::Hauling {
                loads_until_tick, ..
            } => tick < loads_until_tick,
            TransportState::WarpingIn { .. }
            | TransportState::Aborted { .. }
            | TransportState::Waiting { .. }
            | TransportState::Docking { .. }
            | TransportState::Berthing { .. }
            | TransportState::Departing { .. }
            | TransportState::LeavingEmpty { .. } => false,
        }
    }
}

/// The caller is an entity reference, which differs between server and client worlds.
impl MapEntities for Transport {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        self.caller = mapper.get_mapped(self.caller);
    }
}

/// How long (ticks) a [`WarpOut`] stays around: long enough to replicate and be shown.
pub const WARP_OUT_TICKS: u64 = 32;

/// Where a transport warped out at the arena edge, or a ship with a warp beacon
/// ([`crate::warp_beacon`]). Short-lived, like an `Explosion`, so
/// clients show the flash from replicated state after the transport or ship itself is gone.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct WarpOut {
    pub traveller: WarpOutTraveller,
    /// The way the transport was flying, or the ship's nose pointed.
    pub direction: Dir2,
    /// Despawned at this tick.
    pub until_tick: u64,
}

/// What warped out.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WarpOutTraveller {
    Transport,
    Ship,
}

/// How long a ship has held the beacon button so far (0 when released).
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct BeaconCharge {
    pub held_ticks: u32,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<TransportConfig>()
        .register_type::<Transport>()
        .register_type::<BeaconCharge>()
        .register_type::<WarpOut>()
        .init_resource::<TransportConfig>()
        .add_message::<BeaconCalled>()
        .add_systems(
            FixedUpdate,
            (charge_beacons, call_transports.run_if(is_authoritative))
                .chain()
                .in_set(SimSet::Control)
                .after(crate::item::use_items),
        )
        .add_systems(
            FixedUpdate,
            (breach_containers, shoot_down_transports)
                .chain()
                .in_set(SimSet::Destruction)
                .after(crate::canister::burst_destroyed_canisters)
                .run_if(is_authoritative),
        )
        .add_systems(
            FixedUpdate,
            (
                warp_in_transports.run_if(is_authoritative),
                fly_transports,
                warp_out_transports.run_if(is_authoritative),
                run_docking,
                carry_callers,
                (materialise_transports, cover_ships_in_arms),
                load_over_tethers.run_if(is_authoritative),
                // On every instance, like any other force: canisters are predicted.
                pull_canisters.after(crate::arena::soft_boundary),
                collect_canisters.run_if(is_authoritative),
            )
                .chain()
                .in_set(SimSet::Gameplay)
                .after(crate::canister::transfer_canisters),
        )
        .add_systems(
            FixedUpdate,
            expire_warp_outs
                .in_set(SimSet::Gameplay)
                .run_if(is_authoritative),
        );
}

/// Physics of a transport. Network clients add this to replicated transports. Kinematic:
/// it follows its flight plan and shoves what it touches. Leaving, it steers around rocks
/// and hazards and moves gently, so those it does touch get nudged. Disabled while it is in
/// hyperspace (see [`materialise_transports`]).
pub fn transport_physics(config: &TransportConfig) -> impl Bundle + use<> {
    (
        RigidBody::Kinematic,
        config.collider(None),
        SleepingDisabled,
    )
}

/// A transport for `caller` at `beacon`, facing `heading` (its local forward is +Y, as for
/// ships).
pub fn transport_bundle(
    config: &TransportConfig,
    caller: Entity,
    beacon: Vec2,
    heading: Vec2,
    state: TransportState,
) -> impl Bundle + use<> {
    let angle = Vec2::Y.angle_to(heading);
    (
        Name::new("Transport"),
        Transport {
            caller,
            beacon,
            state,
            containers: [Container::EMPTY; CONTAINERS],
        },
        transport_physics(config),
        Health::new(config.max_health),
        HitZones(
            config
                .containers
                .iter()
                .map(|&area| HitZone {
                    area,
                    health: Health::new(config.container_health),
                })
                .collect(),
        ),
        Shield::new(config.max_shield),
        Position(beacon),
        Rotation::radians(angle),
        Transform::from_translation(beacon.extend(0.0)).with_rotation(Quat::from_rotation_z(angle)),
    )
}

/// The bodies that block a lane (the [`Obstacle`]s a leaving transport steers around), and
/// the query to find them in it. Ships and pickups never block: otherwise a rival could cancel
/// an evac by parking in the lane.
#[derive(SystemParam)]
pub(crate) struct LaneDebris<'w, 's> {
    spatial: SpatialQuery<'w, 's>,
    debris: Query<'w, 's, &'static Collider, Obstacle>,
}

impl LaneDebris<'_, '_> {
    /// Footprint area (m²) of the debris overlapping `lane`.
    fn area(&self, lane: &Lane, width: f32) -> f32 {
        self.spatial
            .shape_intersections(
                &lane.shape(width),
                lane.centre(),
                lane.rotation(),
                &SpatialQueryFilter::default(),
            )
            .into_iter()
            .filter_map(|entity| self.debris.get(entity).ok())
            .map(|collider| collider.mass_properties(1.0).mass)
            .sum()
    }

    /// The candidate lane to `beacon` with the least debris on it.
    fn choose_lane(&self, config: &TransportConfig, arena: &ArenaConfig, beacon: Vec2) -> Lane {
        // Straight across the nearest side.
        let outward = arena.nearest_edge(beacon).outward;
        let straight = Lane::towards(beacon, outward, arena, config);
        config
            .lane_angles
            .iter()
            .map(|&angle| Lane::towards(beacon, Rot2::radians(angle) * outward, arena, config))
            .map(|lane| (lane, self.area(&lane, config.lane_width)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(straight, |(lane, _)| lane)
    }
}

pub(crate) fn charge_beacons(
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    light: Res<crate::light::LightConfig>,
    mut called: MessageWriter<BeaconCalled>,
    mut ships: Query<
        (
            Entity,
            &ShipInput,
            &Position,
            &mut BeaconCharge,
            &mut Exposure,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    transports: Query<&Transport>,
    zones: Query<&ExtractionZone>,
) {
    // One transport per ship: while one is coming for a ship, or during the cooldown after
    // a blocked lane, its beacon doesn't charge. Nor does it outside an extraction zone:
    // leaving one while holding the button starts over.
    let callers: Vec<Entity> = transports
        .iter()
        .filter(|transport| transport.holds_off_caller(*tick))
        .map(|transport| transport.caller)
        .collect();
    for (ship, input, position, mut charge, mut exposure) in &mut ships {
        if !input.beacon || callers.contains(&ship) || zone_at(zones.iter(), position.0).is_none() {
            charge.set_if_neq(BeaconCharge::default());
            continue;
        }
        // Calling is loud.
        exposure.until_tick = tick.0 + light.exposure_ticks as u64;
        charge.held_ticks += 1;
        if charge.held_ticks < config.beacon_hold_ticks {
            continue;
        }
        *charge = BeaconCharge::default();
        called.write(BeaconCalled {
            caller: ship,
            beacon: position.0,
        });
    }
}

/// A ship's beacon finished charging at `beacon` this tick.
#[derive(Message, Clone, Copy, Debug)]
pub(crate) struct BeaconCalled {
    caller: Entity,
    beacon: Vec2,
}

/// Sends a transport to every finished call: it picks the lane with the least debris and
/// telegraphs its warp. Authoritative; clients wait for the server's transport.
pub(crate) fn call_transports(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    arena: Res<ArenaConfig>,
    mut called: MessageReader<BeaconCalled>,
    debris: LaneDebris,
) {
    for &BeaconCalled { caller, beacon } in called.read() {
        let lane = debris.choose_lane(&config, &arena, beacon);
        let state = TransportState::WarpingIn {
            lane,
            warp_tick: tick.0 + config.telegraph_ticks as u64,
        };
        commands.spawn(transport_bundle(
            &config,
            caller,
            beacon,
            lane.direction(),
            state,
        ));
    }
}

/// When the telegraph runs out, a transport warps in along its lane if the lane is clear,
/// knocking what is left in it aside and hurting the ships there; otherwise it aborts.
/// Also clears away calls that are over: aborted ones after their cooldown, and those whose
/// caller died before the warp.
pub(crate) fn warp_in_transports(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    settings: Res<MatchSettings>,
    mut transports: Query<(Entity, &mut Transport)>,
    callers: Query<Has<ShipInactive>, With<Ship>>,
    debris: LaneDebris,
    mut bodies: Query<(&RigidBody, &Position, &mut LinearVelocity, Has<Ship>), Without<Transport>>,
    mut damage: MessageWriter<Damage>,
) {
    for (entity, mut transport) in &mut transports {
        let caller_active = callers
            .get(transport.caller)
            .is_ok_and(|inactive| !inactive);
        match transport.state {
            TransportState::WarpingIn { .. } if !caller_active => commands.entity(entity).despawn(),
            TransportState::WarpingIn { lane, warp_tick } if tick.0 >= warp_tick => {
                if debris.area(&lane, config.lane_width) > config.blocking_area {
                    transport.state = TransportState::Aborted {
                        retry_tick: tick.0 + config.abort_cooldown_ticks as u64,
                    };
                    continue;
                }
                let in_lane = debris.spatial.shape_intersections(
                    &lane.shape(config.lane_width),
                    lane.centre(),
                    lane.rotation(),
                    &SpatialQueryFilter::default(),
                );
                for body in in_lane {
                    let Ok((rigid_body, position, mut velocity, is_ship)) = bodies.get_mut(body)
                    else {
                        continue;
                    };
                    if !rigid_body.is_dynamic() {
                        continue;
                    }
                    let from_lane = position.0 - lane.closest_point(position.0);
                    let aside = from_lane.try_normalize().unwrap_or(lane.direction().perp());
                    velocity.0 += aside * config.warp_in_knock_speed;
                    if is_ship {
                        damage.write(Damage {
                            target: body,
                            amount: config.warp_in_damage,
                            kind: DamageKind::Force,
                            point: position.0,
                            direction: aside,
                            area: HitArea::Point,
                            source: Some(entity),
                        });
                    }
                }
                transport.state = match settings.death_rule {
                    DeathRule::Permadeath => TransportState::Waiting {
                        departs_tick: tick.0 + config.wait_ticks as u64,
                    },
                    DeathRule::Respawn => TransportState::Loading {
                        departs_tick: tick.0 + config.loading_ticks as u64,
                    },
                };
            }
            TransportState::Aborted { retry_tick } if tick.0 >= retry_tick => {
                commands.entity(entity).despawn()
            }
            TransportState::WarpingIn { .. }
            | TransportState::Aborted { .. }
            | TransportState::Waiting { .. }
            | TransportState::Docking { .. }
            | TransportState::Berthing { .. }
            | TransportState::Loading { .. }
            | TransportState::Departing { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => {}
        }
    }
}

/// What a leaving transport steers around. Ships aren't on the list: they can get out of
/// the way, and parking in front of a transport mustn't hold it up.
type Obstacle = Or<(With<CrossSection>, With<Canister>, With<Mine>, With<Seeker>)>;

/// Headings tried on each side of the direct way out, spread evenly up to `max_deviation`.
const HEADING_SAMPLES_PER_SIDE: u32 = 6;

pub(crate) fn fly_transports(
    tick: Res<SimTick>,
    time: Res<Time>,
    config: Res<TransportConfig>,
    arena: Res<ArenaConfig>,
    spatial: SpatialQuery,
    obstacles: Query<(), Obstacle>,
    in_the_way_of_turning: Query<(), InTheWayOfTurning>,
    mut transports: Query<
        (
            Entity,
            &mut Transport,
            &Position,
            &Rotation,
            &mut LinearVelocity,
            &mut AngularVelocity,
            &Shield,
        ),
        Without<Ship>,
    >,
    ships: Query<Option<&ShipInactive>, With<Ship>>,
    ship_stats: Query<&ShipStats>,
) {
    let dt = time.delta_secs().max(1e-6);
    let replan = tick.0.is_multiple_of(config.replan_ticks.max(1) as u64);
    for (entity, mut transport, position, rotation, mut velocity, mut spin, shield) in
        &mut transports
    {
        let caller_active = ships
            .get(transport.caller)
            .is_ok_and(|inactive| inactive.is_none());
        let hull = Hull {
            config: &config,
            arena: &arena,
            spatial: &spatial,
            obstacles: &obstacles,
            in_the_way_of_turning: &in_the_way_of_turning,
            transport: entity,
            carried: config.area_in_arms(&transport, &ship_stats, *tick),
        };
        let turning = spin.0;
        spin.0 = 0.0;
        let next = match transport.state {
            // In hyperspace: `warp_in_transports` decides what happens.
            TransportState::WarpingIn { .. } | TransportState::Aborted { .. } => {
                velocity.0 = Vec2::ZERO;
                None
            }
            // Without its caller, it hauls off the canisters it collected.
            TransportState::Waiting { .. } | TransportState::Docking { .. } if !caller_active => {
                Some(TransportState::leaving_with(transport.load(), tick.0))
            }
            TransportState::Waiting { departs_tick } => {
                velocity.0 = Vec2::ZERO;
                spin.0 = hull.turn_towards_way_out(position.0, *rotation, turning, dt);
                (tick.0 >= departs_tick)
                    .then_some(TransportState::leaving_with(transport.load(), tick.0))
            }
            // It stands still for the ship to line up; with the ship in its arms, it goes on
            // turning. `docking::run_docking` decides what happens.
            TransportState::Docking { .. } => {
                velocity.0 = Vec2::ZERO;
                spin.0 = config.steadied(turning, dt);
                None
            }
            TransportState::Berthing { .. } => {
                velocity.0 = Vec2::ZERO;
                spin.0 = hull.turn_towards_way_out(position.0, *rotation, turning, dt);
                None
            }
            TransportState::Loading { departs_tick } => {
                velocity.0 = Vec2::ZERO;
                spin.0 = hull.turn_towards_way_out(position.0, *rotation, turning, dt);
                // Fire that wears its shield down to half scares it off with what it has
                // (every hit lands on the shield first, so a damaged hull or container means
                // it is long down), and so does losing its caller. Leaving on time, it keeps
                // taking crystals for a while as it goes.
                let under_heavy_fire = shield.fraction() <= config.flee_shield_fraction;
                let flees = !caller_active || under_heavy_fire;
                let full = transport.is_full(config.container_capacity);
                let leaves = flees || full || tick.0 >= departs_tick;
                let loads_until_tick = if flees || full {
                    tick.0
                } else {
                    tick.0 + config.loading_grace_ticks as u64
                };
                leaves.then_some(TransportState::leaving_with(
                    transport.load(),
                    loads_until_tick,
                ))
            }
            TransportState::Departing { course } => {
                let course = if replan {
                    hull.plan_course(position.0, *rotation)
                } else {
                    course
                };
                (velocity.0, spin.0) = hull.steer(course, position.0, *rotation, velocity.0, dt);
                Some(TransportState::Departing { course })
            }
            TransportState::Hauling {
                course,
                loads_until_tick,
            } => {
                let course = if replan {
                    hull.plan_course(position.0, *rotation)
                } else {
                    course
                };
                (velocity.0, spin.0) = hull.steer(course, position.0, *rotation, velocity.0, dt);
                Some(TransportState::Hauling {
                    course,
                    loads_until_tick,
                })
            }
            TransportState::LeavingEmpty { course } => {
                let course = if replan {
                    hull.plan_course(position.0, *rotation)
                } else {
                    course
                };
                (velocity.0, spin.0) = hull.steer(course, position.0, *rotation, velocity.0, dt);
                Some(TransportState::LeavingEmpty { course })
            }
        };
        if let Some(next) = next {
            transport.set_if_neq(Transport {
                state: next,
                ..*transport
            });
        }
    }
}

/// Leaving transports warp out at the arena edge, which banks their load and ends the run of
/// a caller aboard. Authoritative.
fn warp_out_transports(
    mut commands: Commands,
    tick: Res<SimTick>,
    next_runs: NextRuns,
    arena: Res<ArenaConfig>,
    transports: Query<(Entity, &Transport, &Position, &LinearVelocity), Without<Ship>>,
    mut ships: Query<
        (
            &mut Haul,
            &mut Hold,
            &mut Weapons,
            &mut Loadout,
            &PartConditions,
        ),
        With<Ship>,
    >,
) {
    for (entity, transport, position, velocity) in &transports {
        let at_edge = !arena.is_inside(ArenaPart::Whole, position.0, 0.0)
            && arena.nearest_edge(position.0).outward.dot(velocity.0) > 0.0;
        if !at_edge {
            continue;
        }
        // What its intact containers hold is banked.
        let load = transport.load();
        let warped_out = match transport.state {
            TransportState::Departing { .. } => {
                if let Ok((mut haul, mut hold, mut weapons, mut loadout, parts)) =
                    ships.get_mut(transport.caller)
                {
                    haul.extract(load, &mut hold, &mut weapons, &mut loadout, parts);
                    commands
                        .entity(transport.caller)
                        .insert(ShipInactive::Extracted {
                            banked: load,
                            respawn_tick: next_runs.respawn_tick(transport.caller),
                        });
                }
                true
            }
            // The caller stays in the arena; only its load is banked.
            TransportState::Hauling { .. } => {
                if let Ok((mut haul, ..)) = ships.get_mut(transport.caller) {
                    haul.extracted.crystals.add(load);
                }
                true
            }
            TransportState::LeavingEmpty { .. } => true,
            TransportState::WarpingIn { .. }
            | TransportState::Aborted { .. }
            | TransportState::Waiting { .. }
            | TransportState::Docking { .. }
            | TransportState::Berthing { .. }
            | TransportState::Loading { .. } => false,
        };
        if warped_out {
            commands.entity(entity).despawn();
            commands.spawn((
                Name::new("Warp out"),
                WarpOut {
                    traveller: WarpOutTraveller::Transport,
                    direction: Dir2::new(velocity.0).unwrap_or(Dir2::Y),
                    until_tick: tick.0 + WARP_OUT_TICKS,
                },
                Position(position.0),
                Transform::from_translation(position.extend(0.0)),
            ));
        }
    }
}

/// What a transport at the beacon doesn't turn into: what it steers around later, but for the
/// canisters it draws in, and ships, which may be about to dock.
type InTheWayOfTurning = Or<(
    With<CrossSection>,
    With<Mine>,
    With<Seeker>,
    (With<Ship>, Without<ShipInactive>),
)>;

/// A transport's hull, turned and swept along headings to find a clear way out.
struct Hull<'a, 'w, 's> {
    config: &'a TransportConfig,
    arena: &'a ArenaConfig,
    spatial: &'a SpatialQuery<'w, 's>,
    obstacles: &'a Query<'w, 's, (), Obstacle>,
    in_the_way_of_turning: &'a Query<'w, 's, (), InTheWayOfTurning>,
    transport: Entity,
    /// What the ship in its arms takes up, behind it.
    carried: Option<Rect>,
}

impl Hull<'_, '_, '_> {
    /// How far (m) the hull at `position`, turned to `heading`, gets along it before it comes
    /// within `gap` of an obstacle. Up to `distance`.
    fn free_distance(&self, position: Vec2, heading: Dir2, distance: f32, gap: f32) -> f32 {
        let shape =
            Collider::rectangle(self.config.half_size.x * 2.0, self.config.half_size.y * 2.0);
        let cast = ShapeCastConfig {
            max_distance: distance,
            target_distance: gap,
            // A rock it is already leaving behind doesn't block.
            ignore_origin_penetration: true,
            ..default()
        };
        let filter = SpatialQueryFilter::from_excluded_entities([self.transport]);
        let rotation = Rotation::radians(Vec2::Y.angle_to(*heading));
        self.spatial
            .cast_shape_predicate(
                &shape,
                position,
                rotation,
                heading,
                &cast,
                &filter,
                &|hit| self.obstacles.contains(hit),
            )
            .map_or(distance, |hit| hit.distance)
    }

    /// The obstacles the hull at `position` overlaps with the ship in its arms, turned to
    /// `rotation`.
    fn overlapped(&self, position: Vec2, rotation: Rotation) -> Vec<Entity> {
        let shape = self.config.collider(self.carried);
        let filter = SpatialQueryFilter::from_excluded_entities([self.transport]);
        self.spatial
            .shape_intersections(&shape, position, rotation, &filter)
            .into_iter()
            .filter(|&entity| self.obstacles.contains(entity))
            .collect()
    }

    /// The heading closest to the direct way out whose path is clear for the lookahead (or
    /// to the edge, if that is nearer). Between equally close ones, the one nearer the
    /// current facing, so the transport doesn't swap sides.
    fn plan_course(&self, position: Vec2, rotation: Rotation) -> Course {
        let facing = Dir2::new(rotation * Vec2::Y).unwrap_or(Dir2::Y);
        let direct = self.arena.nearest_edge(position).outward;
        let step = self.config.max_deviation / HEADING_SAMPLES_PER_SIDE as f32;
        let turned_towards_facing = if direct.perp_dot(*facing) >= 0.0 {
            1.0
        } else {
            -1.0
        };
        let deviations = (0..=HEADING_SAMPLES_PER_SIDE).flat_map(|sample| {
            let deviation = sample as f32 * step * turned_towards_facing;
            [deviation, -deviation]
                .into_iter()
                .take(if sample == 0 { 1 } else { 2 })
        });
        let touched = self.overlapped(position, rotation);
        for deviation in deviations {
            let heading = Rot2::radians(deviation) * direct;
            // Beside a rock, turning would swing the long hull into it, which the sweep
            // below takes for one it leaves behind.
            let turned = Rotation::radians(Vec2::Y.angle_to(*heading));
            let swings_into_rock = self
                .overlapped(position, turned)
                .iter()
                .any(|obstacle| !touched.contains(obstacle));
            if swings_into_rock {
                continue;
            }
            let needed = self
                .config
                .lookahead
                .min(self.arena.distance_to_exit(position, heading));
            if self.free_distance(position, heading, needed, self.config.clearance) >= needed {
                return Course::Heading(heading);
            }
        }
        Course::Holding
    }

    /// Spin for this tick of a transport at the beacon that turns towards the direct way out,
    /// after spinning at `spin` (rad/s): the shorter way round, or the longer one if only that
    /// is clear all the way. With neither clear, it turns the shorter way up to what is in the
    /// way, so it never shoves anything.
    fn turn_towards_way_out(&self, position: Vec2, rotation: Rotation, spin: f32, dt: f32) -> f32 {
        let config = self.config;
        let facing = rotation * Vec2::Y;
        let shorter = facing.angle_to(*self.arena.nearest_edge(position).outward);
        let longer = shorter - TAU.copysign(shorter);
        let clear_of = self.clear_turn(position, rotation, shorter);
        let left = if clear_of == shorter || self.clear_turn(position, rotation, longer) != longer {
            clear_of
        } else {
            longer
        };
        // Slowing down in time to stop there.
        let acceleration = config.waiting_turn_acceleration;
        let fastest = (2.0 * acceleration * left.abs()).sqrt();
        let wanted = (left / dt)
            .clamp(-fastest, fastest)
            .clamp(-config.waiting_turn_rate, config.waiting_turn_rate);
        spin + (wanted - spin).clamp(-acceleration * 2.0 * dt, acceleration * 2.0 * dt)
    }

    /// How much of `turn` (rad, counter-clockwise) the hull at `position` can make from
    /// `rotation` without coming within `turning_clearance` of anything.
    fn clear_turn(&self, position: Vec2, rotation: Rotation, turn: f32) -> f32 {
        /// The turn is checked in steps this wide (rad): the hull's width covers the gaps.
        const STEP: f32 = 0.2;
        let shape = self
            .config
            .inflated_collider(self.carried, self.config.turning_clearance);
        let filter = SpatialQueryFilter::from_excluded_entities([self.transport]);
        let is_blocked = |shape: &Collider, rotation: Rotation| {
            let mut blocked = false;
            self.spatial.shape_intersections_callback(
                shape,
                position,
                rotation,
                &filter,
                |entity| {
                    blocked = self.in_the_way_of_turning.contains(entity);
                    !blocked
                },
            );
            blocked
        };
        // Mostly nothing is near at all.
        let reach = self
            .config
            .hull_areas(self.carried)
            .flat_map(|area| [area.min, area.max])
            .map(Vec2::length)
            .fold(0.0, f32::max)
            + self.config.turning_clearance;
        if !is_blocked(&Collider::circle(reach), rotation) {
            return turn;
        }
        let steps = (turn.abs() / STEP).ceil().max(1.0) as u32;
        let step = turn / steps as f32;
        (1..=steps)
            .find(|&index| {
                let turned = rotation * Rotation::radians(step * index as f32);
                is_blocked(&shape, turned)
            })
            .map_or(turn, |blocked| step * (blocked - 1) as f32)
    }

    /// Velocity and spin for this tick: turn towards the course at `turn_rate`, fly where the
    /// hull points, speed up or brake at `departure_accel`, and brake in time to stop before
    /// touching whatever is ahead, so a contact is a nudge. Holding, it keeps its facing and
    /// brakes to a stop.
    fn steer(
        &self,
        course: Course,
        position: Vec2,
        rotation: Rotation,
        velocity: Vec2,
        dt: f32,
    ) -> (Vec2, f32) {
        let config = self.config;
        let facing = Dir2::new(rotation * Vec2::Y).unwrap_or(Dir2::Y);
        let (wanted_speed, spin) = match course {
            Course::Heading(heading) => {
                let error = facing.angle_to(*heading);
                let spin = (error / dt).clamp(-config.turn_rate, config.turn_rate);
                // Slow for sharp turns, so it swings round rather than skids.
                (config.departure_speed * facing.dot(*heading).max(0.0), spin)
            }
            Course::Holding => (0.0, 0.0),
        };
        let speed = velocity.dot(*facing).max(0.0);
        let step = config.departure_accel * dt;
        let speed = speed + (wanted_speed - speed).clamp(-step, step);
        // Brake in time for anything that drifted into the way since the last plan. The
        // clearance is for planning only: sliding past a rock closer than that is fine.
        let room = self.free_distance(position, facing, config.lookahead, 0.0);
        let speed = speed.min((2.0 * config.departure_accel * room).sqrt());
        (facing * speed, spin)
    }
}

fn expire_warp_outs(mut commands: Commands, tick: Res<SimTick>, warps: Query<(Entity, &WarpOut)>) {
    for (entity, warp) in &warps {
        if tick.0 >= warp.until_tick {
            commands.entity(entity).despawn();
        }
    }
}

/// A transport collides and takes hits only once it has warped in.
pub(crate) fn materialise_transports(
    mut commands: Commands,
    transports: Query<(Entity, &Transport, Has<ColliderDisabled>)>,
) {
    for (entity, transport, disabled) in &transports {
        match (transport.state.is_materialised(), disabled) {
            (true, true) => {
                commands
                    .entity(entity)
                    .remove::<(ColliderDisabled, RigidBodyDisabled)>();
            }
            (false, false) => {
                commands
                    .entity(entity)
                    .insert((ColliderDisabled, RigidBodyDisabled));
            }
            (true, false) | (false, true) => {}
        }
    }
}

/// While the caller's beam holds its transport and it takes cargo (see
/// [`TransportState::takes_cargo`]), the caller's crystals move across, one every
/// `transfer_ticks`.
pub(crate) fn load_over_tethers(
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    mut transports: Query<(Entity, &mut Transport)>,
    mut ships: Query<(&mut Hold, &TractorBeam), (With<Ship>, Without<ShipInactive>)>,
) {
    if !tick.0.is_multiple_of(config.transfer_ticks.max(1) as u64) {
        return;
    }
    for (entity, mut transport) in &mut transports {
        // A loading transport leaves once full (`fly_transports`, earlier in the tick).
        if !transport.state.takes_cargo(tick.0) {
            continue;
        }
        let Ok((mut hold, beam)) = ships.get_mut(transport.caller) else {
            continue;
        };
        let tethered = matches!(*beam, TractorBeam::Attached { target, .. } if target == entity);
        if !tethered || hold.crystals().is_empty() || transport.is_full(config.container_capacity) {
            continue;
        }
        let unit = hold.take_crystals(1);
        transport.stow(unit, config.container_capacity);
        // Full, a hauling transport takes no more.
        let full = transport.is_full(config.container_capacity);
        if let TransportState::Hauling {
            loads_until_tick, ..
        } = &mut transport.state
            && full
        {
            *loads_until_tick = tick.0;
        }
    }
}

/// The transport that collects canisters (see [`Transport::collects_canisters`])
/// nearest to `point`, within `range` of its hull: its entity, the nearest hull point and
/// its velocity.
pub(crate) fn nearest_collecting_transport<'a>(
    transports: impl Iterator<
        Item = (
            Entity,
            &'a Transport,
            &'a Position,
            &'a Rotation,
            &'a LinearVelocity,
        ),
    >,
    config: &TransportConfig,
    tick: u64,
    point: Vec2,
    range: f32,
) -> Option<(Entity, Vec2, Vec2)> {
    transports
        .filter(|(_, transport, ..)| transport.collects_canisters(tick, config.container_capacity))
        .map(|(entity, _, position, rotation, velocity)| {
            (
                entity,
                config.nearest_hull_point(position.0, *rotation, point),
                velocity.0,
            )
        })
        .filter(|(_, hull, _)| hull.distance(point) <= range)
        .min_by(|a, b| a.1.distance(point).total_cmp(&b.1.distance(point)))
}

/// Loose canisters near a transport that collects them drift towards its hull, also while
/// a beam holds them: towing one there banks it, and a beam towing one away wins against
/// the gentle pull. Those moored at a depot come off.
pub(crate) fn pull_canisters(
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    transports: Query<(Entity, &Transport, &Position, &Rotation, &LinearVelocity)>,
    mut canisters: Query<(&mut Canister, Forces), Without<Transport>>,
) {
    for (mut canister, mut forces) in &mut canisters {
        let here = forces.position();
        let Some((_, hull, hull_velocity)) = nearest_collecting_transport(
            transports.iter(),
            &config,
            tick.0,
            here,
            config.canister_pull_range,
        ) else {
            continue;
        };
        // A depot gives up those it has.
        if canister.custody.berth().is_some() {
            canister.custody = canister.custody.cast_off();
        }
        let wanted = hull_velocity + (hull - here).normalize_or_zero() * config.canister_pull_speed;
        let change = wanted - forces.linear_velocity();
        // Close the gap within about a tenth of a second, as hard as the pull allows.
        let acceleration = (change * 10.0).clamp_length_max(config.canister_pull_acceleration);
        forces.apply_linear_acceleration(acceleration);
    }
}

/// A canister that touches the hull of a transport that collects it goes aboard: its
/// crystals are stowed in the containers. If they don't all fit, the transport takes what
/// does, the most valuable first, and the canister stays outside with the rest. A full load
/// makes a loading transport leave, and a hauling one take no more. Any
/// transport takes any canister, so towing a rival's canister to yours banks it for you.
pub(crate) fn collect_canisters(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<TransportConfig>,
    mut transports: Query<(
        Entity,
        &mut Transport,
        &Position,
        &Rotation,
        &LinearVelocity,
    )>,
    mut canisters: Query<(Entity, &mut Canister, &Position)>,
) {
    for (canister_entity, mut canister, position) in &mut canisters {
        let collector = nearest_collecting_transport(
            transports.iter(),
            &config,
            tick.0,
            position.0,
            config.canister_collect_range,
        );
        let Some((transport_entity, ..)) = collector else {
            continue;
        };
        let Ok((_, mut transport, ..)) = transports.get_mut(transport_entity) else {
            continue;
        };
        let room = transport.room(config.container_capacity);
        if canister.crystals.units() <= room {
            transport.stow(canister.crystals, config.container_capacity);
            commands.entity(canister_entity).despawn();
        } else {
            let fitting = canister.crystals.take(room);
            transport.stow(fitting, config.container_capacity);
        }
        let full = transport.is_full(config.container_capacity);
        if let TransportState::Hauling {
            loads_until_tick, ..
        } = &mut transport.state
            && full
        {
            *loads_until_tick = tick.0;
        }
    }
}

/// A container shot open spills its share out of the flank it sits on, flung outwards, and
/// holds nothing from then on. The transport flies on with the rest.
pub(crate) fn breach_containers(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<TransportConfig>,
    pickup_config: Res<PickupConfig>,
    crystal_config: Res<CrystalConfig>,
    mut breached: MessageReader<HitZoneDestroyed>,
    mut transports: Query<(&mut Transport, &Position, &Rotation, &LinearVelocity)>,
) {
    for event in breached.read() {
        let Ok((mut transport, position, rotation, velocity)) = transports.get_mut(event.entity)
        else {
            continue;
        };
        let (Some(container), Some(area)) = (
            transport.containers.get_mut(event.zone),
            config.containers.get(event.zone),
        ) else {
            continue;
        };
        let crystals = container.crystals();
        *container = Container::Breached;
        let outboard_x = if area.center().x < 0.0 {
            area.min.x
        } else {
            area.max.x
        };
        let flank = Vec2::new(outboard_x, area.center().y);
        let outward = *rotation * Vec2::new(outboard_x.signum(), 0.0);
        spawn_crystal_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &crystal_config,
            Spill {
                crystals,
                origin: position.0 + *rotation * flank + outward * (pickup_config.radius + 0.1),
                velocity: velocity.0,
                direction: outward,
            },
        );
    }
}

/// A destroyed transport spills what its intact containers hold; a caller aboard goes down
/// with it.
pub(crate) fn shoot_down_transports(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    crystal_config: Res<CrystalConfig>,
    next_runs: NextRuns,
    mut destroyed: MessageReader<Destroyed>,
    transports: Query<(&Transport, &Position, &LinearVelocity)>,
    mut ships: Query<(&mut Hold, &mut Weapons, &mut Loadout), With<Ship>>,
) {
    for event in destroyed.read() {
        let Ok((transport, position, velocity)) = transports.get(event.entity) else {
            continue;
        };
        spawn_crystal_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &crystal_config,
            Spill {
                crystals: transport.load(),
                origin: position.0,
                velocity: velocity.0,
                direction: Vec2::ZERO,
            },
        );
        match transport.state {
            TransportState::Berthing { .. } | TransportState::Departing { .. } => {
                // The caller goes down with it, and so does everything it carried. It is
                // gone if its player left the match aboard (`AbandonShip`).
                if let Ok((mut hold, mut weapons, mut loadout)) = ships.get_mut(transport.caller) {
                    *loadout = Loadout::default();
                    hold.take_all();
                    weapons.fit(Loadout::FREE_WEAPON);
                }
                commands
                    .entity(transport.caller)
                    .try_insert(ShipInactive::Destroyed {
                        at: position.0,
                        end: ShipEnd::Explosion,
                        respawn_tick: next_runs.respawn_tick(transport.caller),
                    });
            }
            TransportState::WarpingIn { .. }
            | TransportState::Aborted { .. }
            | TransportState::Waiting { .. }
            | TransportState::Docking { .. }
            | TransportState::Loading { .. }
            | TransportState::Hauling { .. }
            | TransportState::LeavingEmpty { .. } => {}
        }
        commands.entity(event.entity).despawn();
    }
}

/// Crystals contained in a canister or crystal pickup (none in anything else: items,
/// weapons and modules leave only in a ship's hold).
pub(crate) fn loot_crystals(
    entity: Entity,
    canisters: &Query<&Canister>,
    pickups: &Query<&Pickup>,
) -> Crystals {
    if let Ok(canister) = canisters.get(entity) {
        return canister.crystals;
    }
    match pickups.get(entity).cloned() {
        Ok(Pickup::Crystals { kind, units }) => Crystals::of(kind, units),
        Ok(
            Pickup::Item(_)
            | Pickup::Weapon(_)
            | Pickup::Module(_)
            | Pickup::DamagedPart(_)
            | Pickup::Valuable(_)
            | Pickup::Material(_),
        )
        | Err(_) => Crystals::NONE,
    }
}
