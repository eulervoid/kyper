//! Radar (PLAN §7.6): a ship pings a narrow beam along its turret, which marks the ships
//! in it through rocks and shadows as [`Contact`]s, not as visible ships. The ping exposes
//! the ship, every ship it found learns where it came from, and the radar recharges for a
//! while.

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::input::{PreviousShipInput, ShipInput};
use crate::light::{Contact, Exposure, LightConfig, Sight};
use crate::ship::{Ship, ShipInactive, Turret};
use crate::{SimSet, SimTick, TICK_HZ};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct RadarConfig {
    /// How far (m) a ping reaches.
    pub range: f32,
    /// Half opening angle (rad) of the beam around the turret direction.
    pub half_angle: f32,
    /// Ticks from one ping to the next. Longer than a contact lasts, so a ship can't be
    /// tracked by pinging it again and again.
    pub cooldown_ticks: u32,
}

impl Default for RadarConfig {
    fn default() -> Self {
        Self {
            range: 70.0,
            half_angle: 0.08,
            cooldown_ticks: 6 * TICK_HZ as u32,
        }
    }
}

impl RadarConfig {
    /// Whether `point` lies in the beam of a ping from `origin` along `direction` (a unit
    /// vector). Rocks don't matter.
    pub fn covers(&self, origin: Vec2, direction: Vec2, point: Vec2) -> bool {
        let offset = point - origin;
        offset.length_squared() <= self.range * self.range
            && direction.angle_to(offset).abs() <= self.half_angle
    }
}

/// A ship's radar: the tick from which it can ping again.
#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Radar {
    pub ready_tick: u64,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<RadarConfig>()
        .register_type::<Radar>()
        .init_resource::<RadarConfig>()
        // After sight, so a ping knows who already sees whom this tick.
        .add_systems(
            FixedUpdate,
            ping_radars
                .in_set(SimSet::Gameplay)
                .after(crate::light::update_sight),
        );
}

/// A ping this tick, from the ship that sent it.
struct Ping {
    ship: Entity,
    position: Vec2,
    velocity: Vec2,
    direction: Vec2,
}

/// Pressing the ping button with a ready radar marks every other active ship in the beam
/// as a contact of the pinging ship, and the pinging ship as a contact of each of them,
/// except where one already sees the other. The pinging ship is exposed.
pub(crate) fn ping_radars(
    tick: Res<SimTick>,
    config: Res<RadarConfig>,
    light: Res<LightConfig>,
    mut radars: Query<
        (
            Entity,
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &LinearVelocity,
            &Turret,
            &mut Radar,
            &mut Exposure,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    ships: Query<(Entity, &Position, &LinearVelocity), (With<Ship>, Without<ShipInactive>)>,
    mut sights: Query<&mut Sight, With<Ship>>,
) {
    let mut pings = Vec::new();
    for (ship, input, previous, position, velocity, turret, mut radar, mut exposure) in &mut radars
    {
        if !input.ping || previous.0.ping || tick.0 < radar.ready_tick {
            continue;
        }
        radar.ready_tick = tick.0 + config.cooldown_ticks as u64;
        exposure.until_tick = exposure
            .until_tick
            .max(tick.0 + light.exposure_ticks as u64);
        pings.push(Ping {
            ship,
            position: position.0,
            velocity: velocity.0,
            direction: turret.direction(),
        });
    }

    for ping in &pings {
        for (target, position, velocity) in &ships {
            if target == ping.ship || !config.covers(ping.position, ping.direction, position.0) {
                continue;
            }
            let found = Contact {
                ship: target,
                position: position.0,
                velocity: velocity.0,
                tick: tick.0,
            };
            let pinged_by = Contact {
                ship: ping.ship,
                position: ping.position,
                velocity: ping.velocity,
                tick: tick.0,
            };
            for (observer, contact) in [(ping.ship, found), (target, pinged_by)] {
                if let Ok(mut sight) = sights.get_mut(observer)
                    && !sight.visible.contains(&contact.ship)
                {
                    sight.remember(contact);
                }
            }
        }
    }
}
