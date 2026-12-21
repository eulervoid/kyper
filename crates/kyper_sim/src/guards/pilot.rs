//! Guard pilots fly their squad's orders through [`ShipInput`], like AI pilots: they steer
//! around rocks and the megastructure and clear of the mines they see, shoot down seekers hunting them, and in a
//! fight take a reaction time before opening fire, fire in bursts and misjudge the aim
//! ([`AiConfig`]'s handicaps). They hold fire while a fellow Guard is near the line of fire.

use avian2d::prelude::*;
use bevy::prelude::*;

use super::{GuardConfig, GuardShip};
use crate::ai::{AiConfig, avoid_mine, seek, steer_around_rocks};
use crate::asteroid::Asteroid;
use crate::input::{ShipInput, Steering};
use crate::light::Sight;
use crate::megastructure::MegastructureSegment;
use crate::mine::{Mine, MineConfig};
use crate::seeker::Seeker;
use crate::ship::{ShipInactive, Turret};
use crate::transport::Transport;
use crate::weapon::{WeaponConfigs, WeaponKind, Weapons};
use crate::{SimTick, TICK_HZ};

/// The Guard flying a [`GuardShip`]: its squad's latest order. Authoritative only.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
pub struct GuardPilot {
    pub order: GuardOrder,
    /// Current misjudgement of the intercept point (rad), re-rolled when the squad thinks.
    pub aim_error: f32,
}

impl GuardPilot {
    /// Holding at `position` until its squad gives an order.
    pub(crate) fn new(position: Vec2) -> Self {
        Self {
            order: GuardOrder::Lead {
                point: position,
                speed: 0.0,
            },
            aim_error: 0.0,
        }
    }
}

/// What its squad wants a GuardShip to do.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub enum GuardOrder {
    /// Lead the formation to `point` at `speed`.
    Lead { point: Vec2, speed: f32 },
    /// Keep station on `leader`: `offset` (across to the right, behind) in the frame of the
    /// formation's `heading`.
    Follow {
        leader: Entity,
        offset: Vec2,
        heading: Dir2,
    },
    /// Fight `target` (a ship or a transport) in `role`, opening fire from `fire_from_tick`.
    Attack {
        target: Entity,
        role: AttackRole,
        fire_from_tick: u64,
    },
    /// Look for a lost ship at `point`, the lights on.
    Search { point: Vec2 },
}

/// A GuardShip's part in its squad's attack.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub enum AttackRole {
    /// Head on, at [`GuardConfig::anchor_range`].
    Anchor,
    /// `angle` (rad) round the target from the `anchor`, at [`GuardConfig::flank_range`].
    Flanker { anchor: Entity, angle: f32 },
    /// On the target's way out, `escape`, at [`GuardConfig::cutter_range`].
    Cutter { escape: Dir2 },
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn fly_guards(
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    ai_config: Res<AiConfig>,
    weapon_configs: WeaponConfigs,
    mine_config: Res<MineConfig>,
    spatial: SpatialQuery,
    mut pilots: Query<
        (
            Entity,
            &GuardPilot,
            &mut ShipInput,
            &Position,
            &Turret,
            &LinearVelocity,
            &Sight,
            &Weapons,
        ),
        (With<GuardShip>, Without<ShipInactive>),
    >,
    bodies: Query<(&Position, Option<&LinearVelocity>)>,
    guards: Query<(Entity, &Position), (With<GuardShip>, Without<ShipInactive>)>,
    seekers: Query<&Seeker>,
    mines: Query<&Position, With<Mine>>,
    transports: Query<(), With<Transport>>,
    obstacles: Query<(), Or<(With<Asteroid>, With<MegastructureSegment>)>>,
) {
    for (ship, pilot, mut input, position, turret, velocity, sight, weapons) in &mut pilots {
        let here = position.0;
        let barrel = turret.direction();
        let weapon = weapons.active().kind();
        let flight_time = |distance| weapon_configs.flight_time(weapon, distance);
        let range = weapon_configs.range(weapon);
        let body = |entity| {
            bodies
                .get(entity)
                .ok()
                .map(|(position, velocity)| (position.0, velocity.map_or(Vec2::ZERO, |v| v.0)))
        };
        // Where to aim to hit a body at `at` moving at `moving`.
        let intercept = |at: Vec2, moving: Vec2| {
            let offset = at - here;
            offset + (moving - velocity.0) * flight_time(offset.length())
        };
        // No fellow Guard near the line of fire up to the target.
        let clear_line = |aim: Vec2, distance: f32| {
            let Ok(direction) = Dir2::new(aim) else {
                return false;
            };
            guards.iter().all(|(guard, guard_position)| {
                let offset = guard_position.0 - here;
                let along = offset.dot(*direction);
                guard == ship
                    || along <= 0.0
                    || along > distance
                    || offset.perp_dot(*direction).abs() > config.friendly_fire_clearance
            })
        };
        let mut next = ShipInput::default();
        let mut thrust = Vec2::ZERO;

        // A seeker shows itself while it hunts: shoot it first, with no handicaps.
        let hunting_seeker = sight.visible.iter().copied().find(
            |&e| matches!(seekers.get(e), Ok(Seeker::Hunting { target, .. }) if *target == ship),
        );
        if let Some((seeker_position, seeker_velocity)) = hunting_seeker.and_then(body) {
            next.aim = intercept(seeker_position, seeker_velocity);
            next.fire = barrel.angle_to(next.aim).abs() < ai_config.fire_tolerance
                && next.aim.length() < range
                && clear_line(next.aim, next.aim.length());
            let away = here + (here - seeker_position).normalize_or(Vec2::X) * config.engage_range;
            thrust = seek(here, velocity.0, away, config.attack_speed, 0.0);
        } else {
            match pilot.order {
                GuardOrder::Lead { point, speed } => {
                    thrust = seek(here, velocity.0, point, speed, 8.0);
                    next.aim = point - here;
                }
                GuardOrder::Follow {
                    leader,
                    offset,
                    heading,
                } => {
                    if let Some((leader_position, leader_velocity)) = body(leader) {
                        let slot =
                            leader_position + heading.perp() * -offset.x - *heading * offset.y;
                        thrust = seek(
                            here,
                            velocity.0 - leader_velocity,
                            slot,
                            config.attack_speed,
                            4.0,
                        );
                        next.aim = *heading;
                    }
                }
                GuardOrder::Search { point } => {
                    thrust = seek(here, velocity.0, point, config.search_speed, 6.0);
                    let offset = point - here;
                    let sweep = tick.0 as f32 / TICK_HZ as f32 * ai_config.search_sweep_rate;
                    next.aim = if offset.length() > 6.0 {
                        Rot2::radians(ai_config.search_sweep_angle * sweep.sin()) * offset
                    } else {
                        Vec2::from_angle(sweep)
                    };
                    next.lights = true;
                }
                GuardOrder::Attack {
                    target,
                    role,
                    fire_from_tick,
                } => {
                    if let Some((target_position, target_velocity)) = body(target) {
                        let from_target = (here - target_position).normalize_or(Vec2::X);
                        let station = match role {
                            AttackRole::Anchor => {
                                target_position + from_target * config.anchor_range
                            }
                            AttackRole::Flanker { anchor, angle } => {
                                let anchor_side =
                                    body(anchor).map_or(from_target, |(anchor, _)| {
                                        (anchor - target_position).normalize_or(from_target)
                                    });
                                target_position
                                    + Rot2::radians(angle) * anchor_side * config.flank_range
                            }
                            AttackRole::Cutter { escape } => {
                                target_position + *escape * config.cutter_range
                            }
                        };
                        thrust = seek(
                            here,
                            velocity.0 - target_velocity,
                            station,
                            config.attack_speed,
                            6.0,
                        );
                        let aim = intercept(target_position, target_velocity);
                        next.aim = Rot2::radians(pilot.aim_error) * aim;
                        let burst_cycle =
                            (ai_config.burst_ticks + ai_config.burst_pause_ticks).max(1) as u64;
                        let in_burst = tick.0.checked_sub(fire_from_tick).is_some_and(|since| {
                            since % burst_cycle < ai_config.burst_ticks as u64
                        });
                        let trigger = match weapon {
                            WeaponKind::MiningLaser => tick.0 >= fire_from_tick,
                            WeaponKind::Cannon
                            | WeaponKind::ChargeCannon
                            | WeaponKind::GrenadeLauncher => in_burst,
                        };
                        // Only at a target it sees itself, like everyone; transports are
                        // always visible.
                        let sees = sight.visible.contains(&target) || transports.contains(target);
                        next.fire = trigger
                            && sees
                            && barrel.angle_to(next.aim).abs() < ai_config.fire_tolerance
                            && aim.length() < range
                            && clear_line(next.aim, aim.length());
                    }
                }
            }
        }

        thrust = steer_around_rocks(&spatial, ship, here, velocity.0, thrust, |e| {
            obstacles.contains(e)
        });
        let keep_out = mine_config.trigger_radius + ai_config.mine_margin;
        for mine in sight.visible.iter().filter_map(|&e| mines.get(e).ok()) {
            thrust = avoid_mine(here, velocity.0, thrust, mine.0, keep_out);
        }
        next.steering = Steering::Absolute { thrust };
        input.set_if_neq(next);
    }
}
