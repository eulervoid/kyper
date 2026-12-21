//! Squads (PLAN §9.4): what a squad of GuardShips does, and each ship's part in it.
//!
//! A squad thinks every few ticks, by priority: pull back together after losing a ship;
//! fight a ship one of its members sees (one at a time, with an anchor, a flanker and
//! cutters); shoot down a transport within reach, the same way; search apart where it lost
//! the ship it fought; go for the freshest contact in [`GuardIntel`]; otherwise sweep
//! inwards from the edge, line abreast.

use std::f32::consts::{FRAC_PI_2, PI};

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;

use super::intel::{GuardContact, GuardIntel, IntelSource};
use super::pilot::{AttackRole, GuardOrder, GuardPilot};
use super::{GuardArrivals, GuardConfig, GuardRole, GuardShip, formation_slot};
use crate::SimTick;
use crate::ai::AiConfig;
use crate::arena::ArenaConfig;
use crate::asteroid::{Asteroid, AsteroidShape};
use crate::light::{LightConfig, Sight};
use crate::match_loop::MatchState;
use crate::noise::Noises;
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive};
use crate::transport::{Transport, TransportState};

/// A squad of GuardShips: who is in it and what it is up to. Authoritative only.
#[derive(Component, Reflect, Debug, Clone)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct GuardSquad {
    /// Its ships still flying, the leader first.
    pub members: Vec<Entity>,
    pub task: SquadTask,
    /// Where it came in at the edge.
    pub entry: Vec2,
    pub next_think_tick: u64,
    /// The contact it went for last, so it doesn't go back to one it searched already.
    pub checked: Option<(Entity, u64)>,
}

impl GuardSquad {
    pub(crate) fn new(
        members: Vec<Entity>,
        entry: Vec2,
        inward: Vec2,
        config: &GuardConfig,
        tick: u64,
    ) -> Self {
        Self {
            members,
            task: SquadTask::Roam {
                waypoint: entry + inward * config.roam_leg,
            },
            entry,
            next_think_tick: tick,
            checked: None,
        }
    }
}

/// What a squad is up to.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub enum SquadTask {
    /// No intel: sweep inwards, line abreast, towards `waypoint`.
    Roam { waypoint: Vec2 },
    /// Go for a ship the Guards know of, in a wedge.
    Hunt { contact: GuardContact },
    /// Fight `target`, which a member sees.
    Engage { target: Entity },
    /// Shoot down `transport`, which is within reach: it is always visible.
    Raid { transport: Entity },
    /// Lost `target`: search apart around `around`, where it could have gone (`heading`),
    /// until `until_tick`.
    Search {
        target: Entity,
        around: Vec2,
        heading: Vec2,
        until_tick: u64,
    },
    /// Lost a ship: pull back together at `point` until `until_tick`.
    Regroup { point: Vec2, until_tick: u64 },
}

/// What the Guards see and hear goes into their shared [`GuardIntel`]; what is too old, or
/// of a ship that is out, is forgotten.
pub(crate) fn gather_intel(
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    noises: Res<Noises>,
    mut intel: ResMut<GuardIntel>,
    guards: Query<(Entity, &Position, &Sight), (With<GuardShip>, Without<ShipInactive>)>,
    ships: Query<
        (&Position, &LinearVelocity),
        (With<Ship>, Without<GuardShip>, Without<ShipInactive>),
    >,
) {
    intel.forget(tick.0, config.intel_memory_ticks as u64, |ship| {
        ships.contains(ship)
    });
    for (guard, position, sight) in &guards {
        for &seen in &sight.visible {
            if let Ok((ship_position, velocity)) = ships.get(seen) {
                intel.report(GuardContact {
                    ship: seen,
                    position: ship_position.0,
                    velocity: velocity.0,
                    tick: tick.0,
                    source: IntelSource::Sighted { by: guard },
                });
            }
        }
        // A fellow Guard's noise tells nothing; a ship's tells where it was.
        if let Some(noise) = noises.heard_where(
            guard,
            position.0,
            sight,
            tick.0.saturating_sub(1)..tick.0,
            |source| ships.contains(source),
        ) {
            intel.report(GuardContact {
                ship: noise.source,
                position: noise.position,
                velocity: Vec2::ZERO,
                tick: noise.tick,
                source: IntelSource::Heard { by: guard },
            });
        }
    }
}

/// A member as its squad sees it this think.
struct Member {
    entity: Entity,
    position: Vec2,
    order: GuardOrder,
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn think_squads(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<GuardConfig>,
    ai_config: Res<AiConfig>,
    light_config: Res<LightConfig>,
    arena: Res<ArenaConfig>,
    intel: Res<GuardIntel>,
    mut rng: ResMut<SimRng>,
    mut arrivals: ResMut<GuardArrivals>,
    spatial: SpatialQuery,
    mut squads: Query<(Entity, &mut GuardSquad)>,
    mut guards: Query<(&mut GuardPilot, &mut GuardShip, &Position, &Sight), Without<ShipInactive>>,
    ships: Query<&Position, (With<Ship>, Without<GuardShip>, Without<ShipInactive>)>,
    transports: Query<(Entity, &Transport, &Position), Without<Ship>>,
    rocks: Query<(&Position, &AsteroidShape), With<Asteroid>>,
) {
    for (squad_entity, mut squad) in &mut squads {
        if tick.0 < squad.next_think_tick {
            continue;
        }
        squad.next_think_tick = tick.0 + config.think_interval_ticks as u64;

        let strength = squad.members.len();
        squad.members.retain(|&member| guards.contains(member));
        if squad.members.is_empty() {
            // Wiped out: another squad comes in after a while.
            commands.entity(squad_entity).despawn();
            arrivals.next_tick = arrivals
                .next_tick
                .max(tick.0 + config.arrival_interval_ticks as u64);
            continue;
        }
        let members: Vec<Member> = squad
            .members
            .iter()
            .filter_map(|&entity| {
                let (pilot, _, position, _) = guards.get(entity).ok()?;
                Some(Member {
                    entity,
                    position: position.0,
                    order: pilot.order,
                })
            })
            .collect();
        let centroid =
            members.iter().map(|member| member.position).sum::<Vec2>() / members.len() as f32;

        // The ships some member sees, and the nearest one within reach to engage.
        let seen: Vec<(Entity, Vec2)> = members
            .iter()
            .filter_map(|member| guards.get(member.entity).ok())
            .flat_map(|(.., sight)| sight.visible.iter().copied())
            .filter_map(|ship| ships.get(ship).ok().map(|position| (ship, position.0)))
            .collect();
        let sees = |ship: Entity| seen.iter().any(|&(seen, _)| seen == ship);
        let in_reach = seen
            .iter()
            .filter(|(_, position)| {
                members
                    .iter()
                    .any(|member| member.position.distance(*position) <= config.engage_range)
            })
            .min_by(|a, b| a.1.distance(centroid).total_cmp(&b.1.distance(centroid)))
            .map(|&(ship, _)| ship);
        // A transport within reach of a member that would get away with someone's haul: the
        // one it raids already, else the nearest.
        let raidable: Vec<(Entity, Vec2)> = transports
            .iter()
            .filter(|(_, transport, position)| {
                carries_extraction(transport.state)
                    && members
                        .iter()
                        .any(|member| member.position.distance(position.0) <= config.engage_range)
            })
            .map(|(entity, _, position)| (entity, position.0))
            .collect();
        let raid = match squad.task {
            SquadTask::Raid { transport }
                if raidable.iter().any(|&(raided, _)| raided == transport) =>
            {
                Some(transport)
            }
            SquadTask::Roam { .. }
            | SquadTask::Hunt { .. }
            | SquadTask::Engage { .. }
            | SquadTask::Raid { .. }
            | SquadTask::Search { .. }
            | SquadTask::Regroup { .. } => raidable
                .iter()
                .min_by(|a, b| a.1.distance(centroid).total_cmp(&b.1.distance(centroid)))
                .map(|&(transport, _)| transport),
        };
        let fresh_contact = intel
            .freshest()
            .filter(|contact| {
                squad
                    .checked
                    .is_none_or(|(ship, checked)| contact.ship != ship || contact.tick > checked)
            })
            .copied();
        let searching_for = |target: Entity, from: Vec2| {
            let (around, heading) = match intel.contact(target) {
                Some(contact) => (
                    contact.position + contact.velocity * light_config.contact_lead_secs,
                    contact.velocity,
                ),
                None => (from, from - centroid),
            };
            SquadTask::Search {
                target,
                around,
                heading,
                until_tick: tick.0 + config.search_ticks as u64,
            }
        };

        squad.task = if members.len() < strength {
            SquadTask::Regroup {
                point: centroid,
                until_tick: tick.0 + config.regroup_ticks as u64,
            }
        } else {
            match squad.task {
                SquadTask::Regroup { until_tick, .. } if tick.0 < until_tick => squad.task,
                SquadTask::Engage { target } if sees(target) => squad.task,
                task => match (in_reach, raid, task) {
                    (Some(target), ..) => SquadTask::Engage { target },
                    (None, Some(transport), _) => SquadTask::Raid { transport },
                    // Lost, not destroyed or gone: look for it.
                    (None, None, SquadTask::Engage { target }) if ships.contains(target) => {
                        let last_seen = intel
                            .contact(target)
                            .map_or(centroid, |contact| contact.position);
                        searching_for(target, last_seen)
                    }
                    (None, None, SquadTask::Search { until_tick, .. }) if tick.0 < until_tick => {
                        task
                    }
                    (None, None, SquadTask::Hunt { contact }) if ships.contains(contact.ship) => {
                        let point =
                            contact.position + contact.velocity * light_config.contact_lead_secs;
                        let fresher = fresh_contact.filter(|fresh| fresh.tick > contact.tick);
                        if let Some(fresh) = fresher {
                            SquadTask::Hunt { contact: fresh }
                        } else if members[0].position.distance(point) < config.search_spread {
                            // There, and nothing in sight: look around.
                            searching_for(contact.ship, point)
                        } else {
                            task
                        }
                    }
                    (None, None, _) => match fresh_contact {
                        Some(contact) => SquadTask::Hunt { contact },
                        None => roam(&squad, task, members[0].position, &config, &arena, &mut rng),
                    },
                },
            }
        };
        // What it goes for or searches now, it won't go for again unless it is heard of anew.
        if let SquadTask::Search { target, .. }
        | SquadTask::Hunt {
            contact: GuardContact { ship: target, .. },
        } = squad.task
            && let Some(contact) = intel.contact(target)
        {
            squad.checked = Some((target, contact.tick));
        }

        let orders = orders_for(
            squad.task,
            &members,
            centroid,
            tick.0,
            &config,
            &ai_config,
            &light_config,
            &spatial,
            &ships,
            &transports,
            &rocks,
        );
        for (member, order) in members.iter().zip(orders) {
            if let Ok((mut pilot, mut guard, ..)) = guards.get_mut(member.entity) {
                pilot.order = order;
                pilot.aim_error = rng.random_range(-ai_config.aim_error..=ai_config.aim_error);
                guard.set_if_neq(GuardShip {
                    role: order.role(),
                    ..*guard
                });
            }
        }
    }
}

/// Roaming: keep sweeping towards the waypoint until the leader is there, then pick the
/// next one further in, within 60° of straight at the middle.
fn roam(
    squad: &GuardSquad,
    task: SquadTask,
    leader: Vec2,
    config: &GuardConfig,
    arena: &ArenaConfig,
    rng: &mut SimRng,
) -> SquadTask {
    match task {
        SquadTask::Roam { waypoint }
            if waypoint.distance(leader) > config.formation_spacing * 2.0 =>
        {
            task
        }
        SquadTask::Roam { .. }
        | SquadTask::Hunt { .. }
        | SquadTask::Engage { .. }
        | SquadTask::Raid { .. }
        | SquadTask::Search { .. }
        | SquadTask::Regroup { .. } => {
            // Near the middle, the way in is any way: sweep across it.
            let inward = (-leader)
                .try_normalize()
                .unwrap_or_else(|| (leader - squad.entry).try_normalize().unwrap_or(Vec2::Y));
            let heading = Rot2::radians(rng.random_range(-PI / 3.0..PI / 3.0)) * inward;
            SquadTask::Roam {
                waypoint: (leader + heading * config.roam_leg)
                    .clamp_length_max(arena.radius * 0.85),
            }
        }
    }
}

/// Each member's order for `task`, in the order of `members`.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn orders_for(
    task: SquadTask,
    members: &[Member],
    centroid: Vec2,
    tick: u64,
    config: &GuardConfig,
    ai_config: &AiConfig,
    light_config: &LightConfig,
    spatial: &SpatialQuery,
    ships: &Query<&Position, (With<Ship>, Without<GuardShip>, Without<ShipInactive>)>,
    transports: &Query<(Entity, &Transport, &Position), Without<Ship>>,
    rocks: &Query<(&Position, &AsteroidShape), With<Asteroid>>,
) -> Vec<GuardOrder> {
    let leader = &members[0];
    let formation = |point: Vec2, speed: f32, wedge: bool| -> Vec<GuardOrder> {
        let heading = Dir2::new(point - leader.position).unwrap_or(Dir2::Y);
        members
            .iter()
            .enumerate()
            .map(|(index, _)| match index {
                0 => GuardOrder::Lead { point, speed },
                _ => {
                    let slot = formation_slot(index, config);
                    GuardOrder::Follow {
                        leader: leader.entity,
                        offset: if wedge { slot } else { Vec2::new(slot.x, 0.0) },
                        heading,
                    }
                }
            })
            .collect()
    };
    match task {
        SquadTask::Roam { waypoint } => formation(waypoint, config.roam_speed, false),
        SquadTask::Hunt { contact } => formation(
            contact.position + contact.velocity * light_config.contact_lead_secs,
            config.hunt_speed,
            true,
        ),
        SquadTask::Regroup { point, .. } => formation(point, config.roam_speed, true),
        SquadTask::Search {
            around, heading, ..
        } => {
            // Apart: one where it is expected, the others ahead to either side and behind.
            let heading = heading.try_normalize().unwrap_or(Vec2::Y);
            let spread = [0.0, 0.9, -0.9, PI];
            members
                .iter()
                .enumerate()
                .map(|(index, _)| GuardOrder::Search {
                    point: match index {
                        0 => around,
                        _ => {
                            around
                                + Rot2::radians(spread[index % spread.len()])
                                    * heading
                                    * config.search_spread
                        }
                    },
                })
                .collect()
        }
        SquadTask::Engage { target } => {
            let Ok(target_position) = ships.get(target).map(|position| position.0) else {
                return members.iter().map(|member| member.order).collect();
            };
            let escape = ship_escape(target_position, centroid, config, ai_config, rocks);
            attack_orders(
                target,
                target_position,
                escape,
                members,
                tick,
                config,
                ai_config,
                spatial,
                rocks,
            )
        }
        SquadTask::Raid { transport } => {
            let Ok((_, _, position)) = transports.get(transport) else {
                return members.iter().map(|member| member.order).collect();
            };
            // It leaves straight away from the arena centre: the cutters wait there.
            let escape = Dir2::new(position.0).unwrap_or(Dir2::Y);
            attack_orders(
                transport, position.0, escape, members, tick, config, ai_config, spatial, rocks,
            )
        }
    }
}

/// Whether a transport in `state` would take someone's haul (or someone) out of the arena:
/// what the Guards shoot down. Not one in hyperspace, nor one leaving empty.
fn carries_extraction(state: TransportState) -> bool {
    match state {
        TransportState::Waiting { .. }
        | TransportState::Loading { .. }
        | TransportState::Departing { .. }
        | TransportState::Hauling { .. } => true,
        TransportState::WarpingIn { .. }
        | TransportState::Aborted { .. }
        | TransportState::LeavingEmpty { .. } => false,
    }
}

/// A ship's way out of a fight at `target`: towards the nearest cover, otherwise away from
/// the squad at `centroid`.
fn ship_escape(
    target: Vec2,
    centroid: Vec2,
    config: &GuardConfig,
    ai_config: &AiConfig,
    rocks: &Query<(&Position, &AsteroidShape), With<Asteroid>>,
) -> Dir2 {
    let cover = rocks
        .iter()
        .filter(|(_, shape)| bounding_radius(shape) >= ai_config.cover_radius)
        .map(|(position, _)| position.0)
        .filter(|rock| rock.distance(target) <= config.cover_range)
        .min_by(|a, b| a.distance(target).total_cmp(&b.distance(target)));
    let escape = cover.map(|rock| rock - target).unwrap_or(target - centroid);
    Dir2::new(escape).unwrap_or(Dir2::Y)
}

/// Roles against `target`: the anchor, the flanker and the cutters (on its way out,
/// `escape`) keep their parts while they live; new parts go to the nearest free ship,
/// anchor first.
#[allow(clippy::too_many_arguments)]
fn attack_orders(
    target: Entity,
    target_position: Vec2,
    escape: Dir2,
    members: &[Member],
    tick: u64,
    config: &GuardConfig,
    ai_config: &AiConfig,
    spatial: &SpatialQuery,
    rocks: &Query<(&Position, &AsteroidShape), With<Asteroid>>,
) -> Vec<GuardOrder> {
    let previous = |member: &Member| match member.order {
        GuardOrder::Attack {
            target: attacked,
            role,
            fire_from_tick,
        } if attacked == target => Some((role, fire_from_tick)),
        GuardOrder::Attack { .. }
        | GuardOrder::Lead { .. }
        | GuardOrder::Follow { .. }
        | GuardOrder::Search { .. } => None,
    };
    let by_distance = |indices: &mut Vec<usize>| {
        indices.sort_by(|&a, &b| {
            members[a]
                .position
                .distance(target_position)
                .total_cmp(&members[b].position.distance(target_position))
        });
    };
    let mut free: Vec<usize> = (0..members.len()).collect();
    by_distance(&mut free);
    let mut take = |is_role: &dyn Fn(AttackRole) -> bool| -> Option<usize> {
        let kept = free
            .iter()
            .position(|&index| previous(&members[index]).is_some_and(|(role, _)| is_role(role)));
        let at = kept.or((!free.is_empty()).then_some(0))?;
        Some(free.remove(at))
    };
    let anchor = take(&|role| matches!(role, AttackRole::Anchor));
    let flanker = take(&|role| matches!(role, AttackRole::Flanker { .. }));
    let cutters: Vec<usize> =
        std::iter::from_fn(|| take(&|role| matches!(role, AttackRole::Cutter { .. }))).collect();

    let mut roles: Vec<Option<AttackRole>> = vec![None; members.len()];
    if let Some(anchor) = anchor {
        roles[anchor] = Some(AttackRole::Anchor);
        if let Some(flanker) = flanker {
            let from_anchor = members[anchor].position - target_position;
            // Keep the side it went round on, or take the one it is on.
            let side = match previous(&members[flanker]) {
                Some((AttackRole::Flanker { angle, .. }, _)) => angle.signum(),
                _ => {
                    if from_anchor.perp_dot(members[flanker].position - target_position) >= 0.0 {
                        1.0
                    } else {
                        -1.0
                    }
                }
            };
            let angle = flank_angle(target_position, from_anchor, side, config, spatial, rocks);
            roles[flanker] = Some(AttackRole::Flanker {
                anchor: members[anchor].entity,
                angle,
            });
        }
    }
    let fans = [0.0, 0.6, -0.6];
    for (number, &cutter) in cutters.iter().enumerate() {
        roles[cutter] = Some(AttackRole::Cutter {
            escape: Rot2::radians(fans[number % fans.len()]) * escape,
        });
    }

    members
        .iter()
        .zip(roles)
        .map(|(member, role)| GuardOrder::Attack {
            target,
            role: role.unwrap_or(AttackRole::Anchor),
            // A ship new to the fight takes its reaction time to open fire.
            fire_from_tick: previous(member)
                .map_or(tick + ai_config.reaction_ticks as u64, |(_, from)| from),
        })
        .collect()
}

/// The angle (rad, signed by `side`) from the anchor's side of the target at which the
/// flanker sees it: about 90°, or as near to that as a rock allows.
fn flank_angle(
    target: Vec2,
    from_anchor: Vec2,
    side: f32,
    config: &GuardConfig,
    spatial: &SpatialQuery,
    rocks: &Query<(&Position, &AsteroidShape), With<Asteroid>>,
) -> f32 {
    let anchor_direction = from_anchor.try_normalize().unwrap_or(Vec2::Y);
    let candidates = [0.0, 0.35, -0.35, 0.7, -0.7].map(|offset| side * (FRAC_PI_2 + offset));
    let clear = |angle: f32| {
        let direction = Dir2::new(Rot2::radians(angle) * anchor_direction).unwrap_or(Dir2::Y);
        spatial
            .cast_ray_predicate(
                target,
                direction,
                config.flank_range,
                true,
                &SpatialQueryFilter::default(),
                &|entity| rocks.contains(entity),
            )
            .is_none()
    };
    candidates
        .into_iter()
        .find(|&angle| clear(angle))
        .unwrap_or(candidates[0])
}

fn bounding_radius(shape: &AsteroidShape) -> f32 {
    shape
        .vertices
        .iter()
        .map(|vertex| vertex.length())
        .fold(0.0, f32::max)
}

impl GuardOrder {
    /// The part this order plays in the squad, as everyone sees it.
    pub fn role(&self) -> GuardRole {
        match self {
            GuardOrder::Lead { .. } | GuardOrder::Follow { .. } => GuardRole::Formation,
            GuardOrder::Search { .. } => GuardRole::Searching,
            GuardOrder::Attack { role, .. } => match role {
                AttackRole::Anchor => GuardRole::Anchor,
                AttackRole::Flanker { .. } => GuardRole::Flanker,
                AttackRole::Cutter { .. } => GuardRole::Cutter,
            },
        }
    }
}
