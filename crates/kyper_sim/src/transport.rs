//! Evac transports: how ships bank their cargo and end a run.
//!
//! Holding the beacon button calls a transport to where the ship is. Each ship can have
//! one transport coming for it at a time. It flies in from outside the arena, waits at the beacon
//! for the caller to dock, then flies out again with the caller and the cargo aboard.
//! The cargo is banked only once it leaves the arena, so anyone can shoot it down on
//! the way: transports are always vulnerable, but armoured while moving.

use std::f32::consts::PI;

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::arena::ArenaConfig;
use crate::beam::TractorBeam;
use crate::canister::{Canister, CanisterState};
use crate::crystal::{Cargo, CrystalConfig, Spill, spawn_crystal_pickups};
use crate::pickup::{Pickup, PickupConfig};
use crate::health::{DamageFactor, Destroyed, Health};
use crate::input::ShipInput;
use crate::light::Exposure;
use crate::match_loop::{MatchSettings, MatchState};
use crate::rng::SimRng;
use crate::ship::{Ship, ShipConfig, ShipInactive};
use crate::{SimRole, SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct TransportConfig {
    /// How long (ticks) the beacon button must be held to call a transport.
    pub beacon_hold_ticks: u32,
    /// Distance (m) beyond the arena edge where transports appear and disappear.
    pub edge_margin: f32,
    /// Transports approach from within this angle (rad) of the beacon's direction from
    /// the arena centre.
    pub approach_spread: f32,
    pub inbound_speed: f32,
    /// Distance (m) from the beacon at which an inbound transport starts slowing down.
    pub arrival_radius: f32,
    /// How long (ticks) a transport waits at the beacon for its caller.
    pub wait_ticks: u32,
    pub departure_accel: f32,
    pub departure_speed: f32,
    /// The caller docks by getting this close (m) to a waiting transport's hull.
    pub docking_range: f32,
    pub half_size: Vec2,
    pub max_health: f32,
    /// Share of damage a moving transport takes. Waiting at the beacon it takes all of it.
    pub moving_damage_factor: f32,
}

impl Default for TransportConfig {
    fn default() -> Self {
        Self {
            beacon_hold_ticks: 96,
            edge_margin: 25.0,
            approach_spread: 1.0,
            inbound_speed: 7.0,
            arrival_radius: 12.0,
            wait_ticks: 64 * 10,
            departure_accel: 2.0,
            departure_speed: 14.0,
            docking_range: 3.0,
            half_size: Vec2::new(2.5, 7.0),
            max_health: 800.0,
            moving_damage_factor: 0.25,
        }
    }
}

#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(DamageFactor, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Transport {
    /// The ship that called it. Only the caller can dock.
    pub caller: Entity,
    /// Where the caller was when the call went out. The transport flies here and waits.
    pub beacon: Vec2,
    pub state: TransportState,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum TransportState {
    /// Flying from the arena edge to the beacon.
    Inbound,
    /// Stationary at the beacon with the bay open.
    Waiting { departs_tick: u64 },
    /// Leaving the arena with the caller and `load` units aboard.
    Departing { load: u32 },
    /// Leaving empty: the caller missed it or died.
    LeavingEmpty,
}

impl Transport {
    /// Inbound or waiting for its caller, which can't call another one meanwhile.
    pub fn is_coming_for_caller(&self) -> bool {
        match self.state {
            TransportState::Inbound | TransportState::Waiting { .. } => true,
            TransportState::Departing { .. } | TransportState::LeavingEmpty => false,
        }
    }
}

impl TransportConfig {
    /// Distance from `point` to the hull of a transport at `position` (0 inside).
    pub fn distance_to_hull(&self, position: Vec2, rotation: Rotation, point: Vec2) -> f32 {
        let local = rotation.inverse() * (point - position);
        (local.abs() - self.half_size).max(Vec2::ZERO).length()
    }
}

impl TransportState {
    pub fn is_moving(self) -> bool {
        match self {
            TransportState::Waiting { .. } => false,
            TransportState::Inbound | TransportState::Departing { .. } | TransportState::LeavingEmpty => true,
        }
    }
}

/// The caller is an entity reference, which differs between server and client worlds.
impl MapEntities for Transport {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        self.caller = mapper.get_mapped(self.caller);
    }
}

/// How long a ship has held the beacon button so far (0 when released).
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct BeaconCharge {
    pub held_ticks: u32,
}

/// Crystals a ship has extracted over the match.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Banked {
    pub units: u32,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<TransportConfig>()
        .register_type::<Transport>()
        .register_type::<BeaconCharge>()
        .register_type::<Banked>()
        .init_resource::<TransportConfig>()
        .add_systems(FixedUpdate, charge_beacons.in_set(SimSet::Control).after(crate::canister::deploy_canisters))
        .add_systems(
            FixedUpdate,
            shoot_down_transports
                .in_set(SimSet::Destruction)
                .after(crate::canister::burst_destroyed_canisters)
                .run_if(is_authoritative),
        )
        .add_systems(
            FixedUpdate,
            (fly_transports, dock_callers.run_if(is_authoritative))
                .chain()
                .in_set(SimSet::Gameplay)
                .after(crate::pickup::collect_pickups),
        );
}

/// Physics of a transport. Network clients add this to replicated transports. Kinematic:
/// it follows its flight plan and shoves rocks and ships out of the way.
pub fn transport_physics(config: &TransportConfig) -> impl Bundle + use<> {
    (
        RigidBody::Kinematic,
        Collider::rectangle(config.half_size.x * 2.0, config.half_size.y * 2.0),
        SleepingDisabled,
    )
}

/// A transport appearing at `spawn` (outside the arena), heading for `beacon`.
pub fn transport_bundle(config: &TransportConfig, caller: Entity, spawn: Vec2, beacon: Vec2) -> impl Bundle + use<> {
    // Local forward is +Y, as for ships.
    let angle = Vec2::Y.angle_to(beacon - spawn);
    (
        Name::new("Transport"),
        Transport {
            caller,
            beacon,
            state: TransportState::Inbound,
        },
        transport_physics(config),
        Health::new(config.max_health),
        Position(spawn),
        Rotation::radians(angle),
        Transform::from_translation(spawn.extend(0.0)).with_rotation(Quat::from_rotation_z(angle)),
    )
}

pub(crate) fn charge_beacons(
    mut commands: Commands,
    tick: Res<SimTick>,
    role: Res<SimRole>,
    config: Res<TransportConfig>,
    light: Res<crate::light::LightConfig>,
    arena: Res<ArenaConfig>,
    mut rng: ResMut<SimRng>,
    mut ships: Query<(Entity, &ShipInput, &Position, &mut BeaconCharge, &mut Exposure), (With<Ship>, Without<ShipInactive>)>,
    transports: Query<&Transport>,
) {
    // One transport per ship: while one is coming for a ship, its beacon doesn't charge.
    // (A departing transport has its caller aboard, so that ship can't call anyway.)
    let mut callers: Vec<Entity> = transports
        .iter()
        .filter(|transport| transport.is_coming_for_caller())
        .map(|transport| transport.caller)
        .collect();
    for (ship, input, position, mut charge, mut exposure) in &mut ships {
        if !input.beacon || callers.contains(&ship) {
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
        callers.push(ship);
        // Clients wait for the server's transport.
        if role.is_authoritative() {
            let beacon = position.0;
            let towards_beacon = beacon.to_angle();
            let spread = if beacon.length() < 1.0 { PI } else { config.approach_spread };
            let angle = towards_beacon + rng.random_range(-spread..=spread);
            let spawn = Vec2::from_angle(angle) * (arena.radius + config.edge_margin);
            commands.spawn(transport_bundle(&config, ship, spawn, beacon));
        }
    }
}

pub(crate) fn fly_transports(
    mut commands: Commands,
    tick: Res<SimTick>,
    role: Res<SimRole>,
    time: Res<Time>,
    config: Res<TransportConfig>,
    ship_config: Res<ShipConfig>,
    settings: Res<MatchSettings>,
    arena: Res<ArenaConfig>,
    mut transports: Query<
        (Entity, &mut Transport, &Position, &Rotation, &mut LinearVelocity, &mut AngularVelocity, &mut DamageFactor),
        Without<Ship>,
    >,
    mut ships: Query<(Option<&ShipInactive>, &mut Position, &mut Banked), With<Ship>>,
) {
    let dt = time.delta_secs().max(1e-6);
    for (entity, mut transport, position, rotation, mut velocity, mut spin, mut damage_factor) in &mut transports {
        let caller_active = ships
            .get(transport.caller)
            .is_ok_and(|(inactive, ..)| inactive.is_none());
        let next = match transport.state {
            TransportState::Inbound | TransportState::Waiting { .. } if !caller_active => {
                Some(TransportState::LeavingEmpty)
            }
            TransportState::Inbound => {
                let offset = transport.beacon - position.0;
                let distance = offset.length();
                if distance < 0.05 {
                    velocity.0 = Vec2::ZERO;
                    Some(TransportState::Waiting {
                        departs_tick: tick.0 + config.wait_ticks as u64,
                    })
                } else {
                    let speed = (config.inbound_speed * (distance / config.arrival_radius).clamp(0.1, 1.0))
                        .min(distance / dt);
                    velocity.0 = offset / distance * speed;
                    None
                }
            }
            TransportState::Waiting { departs_tick } => {
                velocity.0 = Vec2::ZERO;
                (tick.0 >= departs_tick).then_some(TransportState::LeavingEmpty)
            }
            TransportState::Departing { .. } | TransportState::LeavingEmpty => {
                // Straight on, out the other side.
                let heading = *rotation * Vec2::Y;
                let speed = (velocity.length() + config.departure_accel * dt).min(config.departure_speed);
                velocity.0 = heading * speed;
                None
            }
        };
        if let Some(next) = next {
            transport.state = next;
        }
        spin.0 = 0.0;
        damage_factor.set_if_neq(DamageFactor(if transport.state.is_moving() {
            config.moving_damage_factor
        } else {
            1.0
        }));

        // The caller rides along (so its camera follows the transport out).
        if let TransportState::Departing { .. } = transport.state
            && let Ok((_, mut caller_position, _)) = ships.get_mut(transport.caller)
        {
            caller_position.0 = position.0;
        }

        let leaving = position.length() > arena.radius + config.edge_margin && position.dot(velocity.0) > 0.0;
        if !leaving || !role.is_authoritative() {
            continue;
        }
        match transport.state {
            TransportState::Departing { load } => {
                if let Ok((_, _, mut banked)) = ships.get_mut(transport.caller) {
                    banked.units += load;
                    commands.entity(transport.caller).insert(ShipInactive::Extracted {
                        banked: load,
                        respawn_tick: ship_config.respawn_tick(tick.0, settings.death_rule),
                    });
                }
                commands.entity(entity).despawn();
            }
            TransportState::LeavingEmpty => commands.entity(entity).despawn(),
            TransportState::Inbound | TransportState::Waiting { .. } => {}
        }
    }
}

/// The caller docks with its waiting transport by flying close: its cargo and whatever it
/// tows go aboard, and the transport departs.
pub(crate) fn dock_callers(
    mut commands: Commands,
    config: Res<TransportConfig>,
    mut transports: Query<(&mut Transport, &Position, &Rotation)>,
    mut ships: Query<(&Position, &mut Cargo, &TractorBeam), (With<Ship>, Without<ShipInactive>)>,
    canisters: Query<&Canister>,
    pickups: Query<&Pickup>,
) {
    for (mut transport, position, rotation) in &mut transports {
        let TransportState::Waiting { .. } = transport.state else {
            continue;
        };
        let Ok((caller_position, mut cargo, beam)) = ships.get_mut(transport.caller) else {
            continue;
        };
        if config.distance_to_hull(position.0, *rotation, caller_position.0) > config.docking_range {
            continue;
        }
        let mut load = cargo.units;
        if let TractorBeam::Attached { target, .. } = *beam {
            let towed = loot_units(&mut commands, target, &canisters, &pickups);
            if towed > 0 {
                load += towed;
                commands.entity(target).despawn();
            }
        }
        cargo.units = 0;
        transport.state = TransportState::Departing { load };
        commands.entity(transport.caller).insert(ShipInactive::Aboard);
    }
}

/// A destroyed transport spills its load; a caller aboard goes down with it.
pub(crate) fn shoot_down_transports(
    mut commands: Commands,
    tick: Res<SimTick>,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    crystal_config: Res<CrystalConfig>,
    ship_config: Res<ShipConfig>,
    settings: Res<MatchSettings>,
    mut destroyed: MessageReader<Destroyed>,
    transports: Query<(&Transport, &Position, &LinearVelocity)>,
) {
    for event in destroyed.read() {
        let Ok((transport, position, velocity)) = transports.get(event.entity) else {
            continue;
        };
        match transport.state {
            TransportState::Departing { load } => {
                spawn_crystal_pickups(&mut commands, &mut rng, &pickup_config, &crystal_config, Spill {
                    units: load,
                    origin: position.0,
                    velocity: velocity.0,
                    direction: Vec2::ZERO,
                });
                commands.entity(transport.caller).insert(ShipInactive::Destroyed {
                    at: position.0,
                    respawn_tick: ship_config.respawn_tick(tick.0, settings.death_rule),
                });
            }
            TransportState::Inbound | TransportState::Waiting { .. } | TransportState::LeavingEmpty => {}
        }
        commands.entity(event.entity).despawn();
    }
}

/// Crystals contained in a canister or crystal pickup (0 for anything else: items don't
/// bank). Cuts a canister's
/// weld, since the caller is about to despawn it.
fn loot_units(
    commands: &mut Commands,
    entity: Entity,
    canisters: &Query<&Canister>,
    pickups: &Query<&Pickup>,
) -> u32 {
    if let Ok(canister) = canisters.get(entity) {
        if let CanisterState::Extracting { joint, .. } = canister.state
            && let Ok(mut joint) = commands.get_entity(joint)
        {
            joint.despawn();
        }
        return canister.units.floor() as u32;
    }
    match pickups.get(entity).cloned() {
        Ok(Pickup::Crystals { units }) => units,
        Ok(Pickup::Item(_)) | Err(_) => 0,
    }
}
