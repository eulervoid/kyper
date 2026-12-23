//! Seekers: a hazard that hunts ships (PLAN §6.6).
//!
//! A seeker drifts until it sees an active ship within `acquire_range`, by the same rule
//! as ships (PLAN §7.3), so going dark and hiding in shadow hide a ship from it, and
//! firing, hard thrust and the beam draw it. It prefers exposed ships, then the nearest, and
//! sticks with its target for as long as it sees it. While hunting it thrusts towards
//! the point where it meets the target, burning fuel; once the fuel is gone it is a dud.
//! When it loses sight of its target, it searches: it thrusts, slower, towards where it
//! expects the target ([`Contact::search_point`](crate::light::Contact::search_point))
//! and drifts again once there. A seeker that hears a noise whose source it can't see
//! searches there the same way (PLAN §7.5).
//!
//! A hunting or searching seeker explodes when it touches a ship or a rock, so it can be outrun or
//! baited into rocks and rivals. Shooting one sets it off in any state. It is a small
//! dynamic body, so the tractor beam can grab and sling it.

use avian2d::prelude::*;
use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, ArenaPart};
use crate::asteroid::{Asteroid, AsteroidFieldConfig, AsteroidShape};
use crate::concealment::Optics;
use crate::explosion::{Blast, Burst, spawn_explosion};
use crate::extraction_zone::ExtractionZone;
use crate::health::{Destroyed, Health};
use crate::light::{Exposure, LightConfig, Sight};
use crate::match_loop::MatchState;
use crate::megastructure::MegastructureFootprint;
use crate::mine::{Harm, Mine, Prey, hazard_spots};
use crate::noise::Noises;
use crate::rng::SimRng;
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct SeekerConfig {
    /// Seekers scattered at the start of a match.
    pub count: usize,
    pub radius: f32,
    pub density: f32,
    pub max_health: f32,
    /// A drifting seeker picks a target among the ships it sees within this distance (m).
    pub acquire_range: f32,
    /// A seeker sees a ship in plain view this far (m, its `Optics`): a hunting one keeps
    /// its target while it sees it, so
    /// until the target gets this far away or out of sight. Above `acquire_range`.
    pub sight_range: f32,
    /// Speed (m/s) at which a hunting seeker closes in on its target.
    pub approach_speed: f32,
    /// Thrust cap (N).
    pub thrust_force: f32,
    /// Speed (m/s) at which a searching seeker heads for where it lost its target. Slower
    /// than hunting, so a searching seeker reads as one.
    pub search_speed: f32,
    /// A searching seeker slows down this far (m) from where it lost its target, and
    /// drifts again once it is half as close.
    pub search_arrival_radius: f32,
    /// How fast (1/s) the seeker corrects its velocity towards the one it wants, before
    /// the thrust cap.
    pub steering_rate: f32,
    /// Ticks of hunting a seeker's fuel lasts (64 ticks = 1 s).
    pub fuel_ticks: u32,
    pub blast: Blast,
}

impl Default for SeekerConfig {
    fn default() -> Self {
        Self {
            count: 8,
            radius: 0.4,
            density: 500.0,
            max_health: 5.0,
            acquire_range: 30.0,
            sight_range: 45.0,
            approach_speed: 14.0,
            search_speed: 8.0,
            search_arrival_radius: 4.0,
            thrust_force: 4000.0,
            steering_rate: 4.0,
            fuel_ticks: 320,
            blast: Blast {
                radius: 6.0,
                damage: 60.0,
                impulse: 5000.0,
            },
        }
    }
}

#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[require(Sight, Exposure, crate::light::Observable, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub enum Seeker {
    /// Looking for a ship; `fuel` is the hunting ticks left.
    Drifting { fuel: u32 },
    /// Thrusting towards `target`.
    Hunting { target: Entity, fuel: u32 },
    /// Lost sight of its target: thrusting towards `point`, where it expects it.
    Searching { point: Vec2, fuel: u32 },
    /// Out of fuel: an inert body that only goes off when shot.
    Spent,
}

/// The target is an entity reference, which differs between server and client worlds.
impl MapEntities for Seeker {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match self {
            Seeker::Hunting { target, .. } => *target = mapper.get_mapped(*target),
            Seeker::Drifting { .. } | Seeker::Searching { .. } | Seeker::Spent => {}
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<SeekerConfig>()
        .register_type::<Seeker>()
        .init_resource::<SeekerConfig>()
        .add_observer(set_optics)
        .add_systems(
            FixedUpdate,
            (choose_targets.run_if(is_authoritative), steer_seekers)
                .chain()
                .in_set(SimSet::Hazards)
                .after(crate::sentry::point_searchlights),
        )
        .add_systems(
            FixedUpdate,
            detonate_seekers
                .in_set(SimSet::Destruction)
                .run_if(is_authoritative),
        );
}

fn set_optics(trigger: On<Add<Seeker>>, config: Res<SeekerConfig>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(Optics {
        range: config.sight_range,
    });
}

/// Physics of a seeker. Network clients add this to replicated seekers.
pub fn seeker_physics(config: &SeekerConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::circle(config.radius),
        ColliderDensity(config.density),
    )
}

pub fn seeker_bundle(config: &SeekerConfig, position: Vec2) -> impl Bundle + use<> {
    (
        Name::new("Seeker"),
        Seeker::Drifting {
            fuel: config.fuel_ticks,
        },
        seeker_physics(config),
        Health::new(config.max_health),
        Position(position),
        Rotation::IDENTITY,
        Transform::from_translation(position.extend(0.0)),
    )
}

/// Seekers at random spots in the field, clear of the mines. Authoritative; runs when a
/// match starts, after the asteroid field and the mines exist.
pub(crate) fn scatter_seekers(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<SeekerConfig>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    asteroids: Query<(&Position, &AsteroidShape)>,
    footprint: Res<MegastructureFootprint>,
    zones: Query<&ExtractionZone>,
    mines: Query<&Position, With<Mine>>,
) {
    let mines: Vec<Vec2> = mines.iter().map(|position| position.0).collect();
    let spots = hazard_spots(
        &mut rng,
        &arena,
        ArenaPart::Field,
        &field,
        &asteroids,
        &footprint,
        &zones,
        Harm::Harmful { ships: &[] },
        &mines,
        config.count,
        config.radius,
        config.blast.radius,
    );
    for spot in spots {
        commands.spawn(seeker_bundle(&config, spot));
    }
}

/// Seekers keep a target they still see, otherwise pick the best one they see: exposed
/// ships first, then the nearest. A hunting seeker that sees none searches where it lost
/// its target; otherwise, a seeker that hears a noise it can't see the source of searches
/// there (PLAN §7.5). Reads last tick's `Sight`. Authoritative; clients get the choice through
/// replication.
fn choose_targets(
    tick: Res<SimTick>,
    config: Res<SeekerConfig>,
    light_config: Res<LightConfig>,
    noises: Res<Noises>,
    mut seekers: Query<(Entity, &mut Seeker, &Position, &Sight)>,
    ships: Query<(&Position, &Exposure), Prey>,
) {
    for (entity, mut seeker, position, sight) in &mut seekers {
        let fuel = match *seeker {
            Seeker::Hunting { target, .. } if sight.visible.contains(&target) => continue,
            Seeker::Drifting { fuel }
            | Seeker::Hunting { fuel, .. }
            | Seeker::Searching { fuel, .. } => fuel,
            Seeker::Spent => continue,
        };
        let best = sight
            .visible
            .iter()
            .filter_map(|&ship| {
                let (ship_position, exposure) = ships.get(ship).ok()?;
                let distance = ship_position.0.distance(position.0);
                let exposed = tick.0 < exposure.until_tick;
                (distance <= config.acquire_range).then_some((ship, !exposed, distance))
            })
            .min_by(|a, b| {
                (a.1, a.2)
                    .partial_cmp(&(b.1, b.2))
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        let heard = noises
            .heard_last_tick(entity, position.0, sight, *tick)
            .map(|noise| Seeker::Searching {
                point: noise.position,
                fuel,
            });
        let next = match (best, *seeker) {
            (Some((target, ..)), _) => Seeker::Hunting { target, fuel },
            (None, Seeker::Hunting { target, .. }) => match sight.contact(target) {
                Some(contact) => Seeker::Searching {
                    point: contact.search_point(&light_config),
                    fuel,
                },
                None => heard.unwrap_or(Seeker::Drifting { fuel }),
            },
            (None, current @ (Seeker::Searching { .. } | Seeker::Drifting { .. })) => {
                heard.unwrap_or(current)
            }
            (None, Seeker::Spent) => Seeker::Drifting { fuel },
        };
        seeker.set_if_neq(next);
    }
}

/// Hunting and searching seekers thrust and burn fuel; a searching one drifts again once
/// it gets where it expected its target. Runs on every role, because the `Seeker` state is
/// predicted.
///
/// A hunting seeker wants the target's velocity plus `approach_speed` towards it. That
/// closes in on the point where the two meet rather than chasing where the target is now.
pub(crate) fn steer_seekers(
    tick: Res<SimTick>,
    config: Res<SeekerConfig>,
    mut seekers: Query<(&mut Seeker, &Position, &ComputedMass, &mut Exposure, Forces)>,
    targets: Query<(&Position, &LinearVelocity), Without<Seeker>>,
) {
    for (mut seeker, position, mass, mut exposure, mut forces) in &mut seekers {
        let wanted = match *seeker {
            Seeker::Hunting { target, fuel } => {
                *seeker = match fuel.saturating_sub(1) {
                    0 => Seeker::Spent,
                    left => Seeker::Hunting { target, fuel: left },
                };
                let Ok((target_position, target_velocity)) = targets.get(target) else {
                    continue;
                };
                let towards = (target_position.0 - position.0).normalize_or_zero();
                target_velocity.0 + towards * config.approach_speed
            }
            Seeker::Searching { point, fuel } => {
                let offset = point - position.0;
                let distance = offset.length();
                *seeker = match fuel.saturating_sub(1) {
                    0 => Seeker::Spent,
                    left if distance <= config.search_arrival_radius * 0.5 => {
                        Seeker::Drifting { fuel: left }
                    }
                    left => Seeker::Searching { point, fuel: left },
                };
                // Slow down on arrival, so it drifts on gently.
                let speed =
                    config.search_speed * (distance / config.search_arrival_radius).min(1.0);
                offset.normalize_or_zero() * speed
            }
            Seeker::Drifting { .. } | Seeker::Spent => continue,
        };
        // The flame lights it up.
        exposure.until_tick = tick.0 + 1;
        let force = (wanted - forces.linear_velocity()) * config.steering_rate * mass.value();
        forces.apply_force(force.clamp_length_max(config.thrust_force));
    }
}

/// Hunting and searching seekers that touch a ship or a rock, and seekers that were shot,
/// explode.
pub(crate) fn detonate_seekers(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<SeekerConfig>,
    collisions: Collisions,
    mut destroyed: MessageReader<Destroyed>,
    seekers: Query<(Entity, &Seeker, &Position)>,
    obstacles: Query<(), Or<(With<Asteroid>, Prey)>>,
) {
    let shot: Vec<Entity> = destroyed.read().map(|event| event.entity).collect();
    for (entity, seeker, position) in &seekers {
        let hit = match seeker {
            Seeker::Hunting { .. } | Seeker::Searching { .. } => collisions
                .collisions_with(entity)
                .filter(|pair| pair.is_touching())
                .any(|pair| {
                    let other = if pair.collider1 == entity {
                        pair.collider2
                    } else {
                        pair.collider1
                    };
                    obstacles.contains(other)
                }),
            Seeker::Drifting { .. } | Seeker::Spent => false,
        };
        if hit || shot.contains(&entity) {
            commands.entity(entity).despawn();
            spawn_explosion(
                &mut commands,
                *tick,
                Burst::Blast(config.blast),
                position.0,
                None,
            );
        }
    }
}
