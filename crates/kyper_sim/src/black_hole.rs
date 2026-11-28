//! Black holes: the evac points.
//!
//! A few black holes open and close on a staggered schedule. While open they pull
//! nearby bodies in (mildly) and swallow whatever crosses the event horizon:
//! - a ship banks its cargo and ends its run ([`InactiveReason::Extracted`]),
//! - canisters and crystals that a ship is towing are banked for that ship,
//! - everything else (rocks, loose crystals) is lost.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::arena::ArenaConfig;
use crate::beam::TractorBeam;
use crate::canister::{Canister, CanisterState};
use crate::crystal::{Cargo, CrystalPickup};
use crate::rng::SimRng;
use crate::ship::{InactiveReason, Ship, ShipConfig, ShipInactive};
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct BlackHoleConfig {
    pub count: usize,
    /// Bodies whose centre gets this close (m) are swallowed.
    pub horizon_radius: f32,
    /// Range (m) of the pull.
    pub gravity_radius: f32,
    /// Pull (m/s²) right at the horizon, fading to zero at `gravity_radius`. Mass
    /// independent, like real gravity; ships out-thrust it easily.
    pub max_gravity: f32,
    pub first_open_ticks: u32,
    pub open_ticks: u32,
    pub closed_ticks: u32,
}

impl Default for BlackHoleConfig {
    fn default() -> Self {
        Self {
            count: 3,
            horizon_radius: 2.5,
            gravity_radius: 25.0,
            max_gravity: 4.0,
            first_open_ticks: 64 * 30,
            open_ticks: 64 * 45,
            closed_ticks: 64 * 75,
        }
    }
}

#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct BlackHole {
    /// Black holes don't move. Kept here (not in `Position`) because they have no body.
    pub center: Vec2,
    pub state: BlackHoleState,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum BlackHoleState {
    Closed { opens_tick: u64 },
    Open { closes_tick: u64 },
}

/// Crystals a ship has extracted over the match.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Banked {
    pub units: u32,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<BlackHoleConfig>()
        .register_type::<BlackHole>()
        .register_type::<Banked>()
        .init_resource::<BlackHoleConfig>()
        .add_systems(Startup, spawn_black_holes.run_if(is_authoritative))
        .add_systems(
            FixedUpdate,
            (
                cycle_black_holes,
                pull_bodies,
                swallow_bodies.run_if(is_authoritative),
            )
                .chain()
                .in_set(SimSet::Gameplay),
        );
}

pub fn black_hole_bundle(center: Vec2, state: BlackHoleState) -> impl Bundle {
    (
        Name::new("Black hole"),
        BlackHole { center, state },
        Transform::from_translation(center.extend(0.0)),
    )
}

fn spawn_black_holes(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<BlackHoleConfig>,
    arena: Res<ArenaConfig>,
) {
    // Evenly around the arena (random rotation and distance), so one is always reachable.
    let offset = rng.random_range(0.0..TAU);
    for i in 0..config.count {
        let angle = offset + i as f32 / config.count as f32 * TAU;
        let distance = arena.radius * rng.random_range(0.45..0.8);
        let opens_tick = config.first_open_ticks as u64
            + i as u64 * (config.open_ticks + config.closed_ticks) as u64 / config.count as u64;
        commands.spawn(black_hole_bundle(
            Vec2::from_angle(angle) * distance,
            BlackHoleState::Closed { opens_tick },
        ));
    }
}

fn cycle_black_holes(tick: Res<SimTick>, config: Res<BlackHoleConfig>, mut holes: Query<&mut BlackHole>) {
    for mut hole in &mut holes {
        let next = match hole.state {
            BlackHoleState::Closed { opens_tick } if tick.0 >= opens_tick => BlackHoleState::Open {
                closes_tick: tick.0 + config.open_ticks as u64,
            },
            BlackHoleState::Open { closes_tick } if tick.0 >= closes_tick => BlackHoleState::Closed {
                opens_tick: tick.0 + config.closed_ticks as u64,
            },
            BlackHoleState::Closed { .. } | BlackHoleState::Open { .. } => continue,
        };
        hole.state = next;
    }
}

fn pull_bodies(
    config: Res<BlackHoleConfig>,
    holes: Query<&BlackHole>,
    mut bodies: Query<(&RigidBody, Forces), Without<ShipInactive>>,
) {
    for hole in &holes {
        if !matches!(hole.state, BlackHoleState::Open { .. }) {
            continue;
        }
        for (body, mut forces) in &mut bodies {
            if !body.is_dynamic() {
                continue;
            }
            let to_center = hole.center - forces.position();
            let distance = to_center.length();
            if distance >= config.gravity_radius || distance < 1e-3 {
                continue;
            }
            let falloff = 1.0 - (distance - config.horizon_radius).max(0.0)
                / (config.gravity_radius - config.horizon_radius);
            forces.apply_linear_acceleration(to_center / distance * config.max_gravity * falloff * falloff);
        }
    }
}

pub(crate) fn swallow_bodies(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<BlackHoleConfig>,
    ship_config: Res<ShipConfig>,
    holes: Query<&BlackHole>,
    bodies: Query<(Entity, &Position, &RigidBody, Has<Ship>), Without<ShipInactive>>,
    mut ships: Query<(Entity, &mut Cargo, &mut Banked, &TractorBeam), With<Ship>>,
    canisters: Query<&Canister>,
    pickups: Query<&CrystalPickup>,
) {
    for hole in &holes {
        if !matches!(hole.state, BlackHoleState::Open { .. }) {
            continue;
        }
        for (entity, position, body, is_ship) in &bodies {
            if !body.is_dynamic() || position.distance(hole.center) > config.horizon_radius {
                continue;
            }
            if is_ship {
                let Ok((_, mut cargo, mut banked, beam)) = ships.get_mut(entity) else {
                    continue;
                };
                // Cargo, plus whatever is on the beam right now.
                let mut units = cargo.units;
                if let TractorBeam::Attached { target, .. } = *beam {
                    let towed = loot_units(&mut commands, target, &canisters, &pickups);
                    if towed > 0 {
                        units += towed;
                        commands.entity(target).despawn();
                    }
                }
                banked.units += units;
                cargo.units = 0;
                commands.entity(entity).insert(ShipInactive {
                    reason: InactiveReason::Extracted { banked: units },
                    respawn_tick: tick.0 + ship_config.respawn_ticks as u64,
                });
                continue;
            }

            // Towed loot is banked for the towing ship.
            let loot = loot_units(&mut commands, entity, &canisters, &pickups);
            if loot > 0
                && let Some((.., mut banked, _)) = ships.iter_mut().find(|(.., beam)| {
                    matches!(beam, TractorBeam::Attached { target, .. } if *target == entity)
                })
            {
                banked.units += loot;
            }
            commands.entity(entity).despawn();
        }
    }
}

/// Crystals contained in a canister or pickup (0 for anything else). Cuts a canister's
/// weld, since the caller is about to despawn it.
fn loot_units(
    commands: &mut Commands,
    entity: Entity,
    canisters: &Query<&Canister>,
    pickups: &Query<&CrystalPickup>,
) -> u32 {
    if let Ok(canister) = canisters.get(entity) {
        if let CanisterState::Extracting { joint, .. } = canister.state
            && let Ok(mut joint) = commands.get_entity(joint)
        {
            joint.despawn();
        }
        return canister.units.floor() as u32;
    }
    pickups.get(entity).map(|pickup| pickup.units).unwrap_or(0)
}
