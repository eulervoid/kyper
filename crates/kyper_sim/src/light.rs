//! Light, shadow and visibility (PLAN §7). Gameplay logic, not just rendering.
//!
//! - The star shines at a low elevation, so every [`Occluder`] (asteroids and any other
//!   solid body) casts a shadow whose length follows from its height (the renderer's real
//!   shadows match this).
//! - Ships can switch on their own lights (a small pool plus a headlight cone), and
//!   sentries sweep a searchlight. Both are a [`LightSource`] and light anything they reach.
//! - Firing, using the beam, hard thrust and a breaking shield *expose* a ship for a moment.
//! - Ship B is visible to ship A if B is lit (or exposed) and A has line of sight to it
//!   (occluders block both light and sight) within A's [`SightRange`], or if B is within
//!   A's short-range sensor. The same rule holds for hazards that look for ships (seekers,
//!   sentries, grapplers), each with its own range.
//! - Observers remember for a few seconds where they lost sight of a ship, or where a
//!   radar ping found one ([`Contact`]).

use std::cell::OnceCell;

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::health::ShieldBroken;
use crate::input::ShipInput;
use crate::ship::{Propulsion, Ship, ShipInactive, Turret};
use crate::{SimSet, SimTick, TICK_HZ};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct LightConfig {
    /// Angle of the star above the plane (rad). Lower = longer shadows.
    pub star_elevation: f32,
    /// Direction towards the star in the plane at tick 0 (rad).
    pub star_azimuth: f32,
    /// Star movement (rad/s). 0 = fixed; otherwise shadows sweep around the rocks.
    pub star_rotation_speed: f32,
    /// Radius (m) of the light pool around a ship with lights on.
    pub ship_light_radius: f32,
    pub headlight_range: f32,
    /// Half opening angle (rad) of the headlight cone.
    pub headlight_half_angle: f32,
    /// Ships see everything within this distance (m), lit or not, through rocks.
    pub sensor_radius: f32,
    /// Ships see nothing farther away than this (m): safely beyond the corner of a view
    /// (about 60 m on a 16:9 screen, 74 m on 21:9, 47 m on a split-screen half).
    pub ship_sight_range: f32,
    /// How long (ticks) firing, beam use, hard thrust or a shield break keep a ship exposed.
    pub exposure_ticks: u32,
    /// Thrust above this (0..1) exposes a ship.
    pub exposure_thrust: f32,
    /// How long (ticks) an observer remembers a [`Contact`].
    pub contact_memory_ticks: u32,
    /// Observers that search for a ship they know of look this far ahead (s) along its last
    /// velocity ([`Contact::search_point`]).
    pub contact_lead_secs: f32,
}

impl Default for LightConfig {
    fn default() -> Self {
        Self {
            star_elevation: 0.12,
            star_azimuth: 2.5,
            star_rotation_speed: 0.0,
            ship_light_radius: 6.0,
            headlight_range: 28.0,
            headlight_half_angle: 0.45,
            sensor_radius: 8.0,
            ship_sight_range: 100.0,
            exposure_ticks: 64,
            exposure_thrust: 0.8,
            contact_memory_ticks: 4 * TICK_HZ as u32,
            contact_lead_secs: 0.5,
        }
    }
}

impl LightConfig {
    /// Unit vector in the plane pointing towards the star.
    pub fn star_direction(&self, tick: SimTick) -> Vec2 {
        let secs = tick.0 as f32 / TICK_HZ as f32;
        Vec2::from_angle(self.star_azimuth + self.star_rotation_speed * secs)
    }

    /// Length of the shadow an object of this height (centred on the plane) casts onto
    /// things in the plane.
    pub fn shadow_length(&self, height: f32) -> f32 {
        height * 0.5 / self.star_elevation.tan()
    }
}

/// A vertical prism that blocks light and sight and casts a star shadow. Asteroids get one
/// from their [`AsteroidShape`](crate::asteroid::AsteroidShape); any other body can add one.
/// The sim's ray tests hit the entity's collider; the renderer draws `vertices`.
#[derive(Component, Reflect, Debug, Clone, PartialEq)]
#[reflect(Component)]
pub struct Occluder {
    /// Convex outline in local space, counter-clockwise.
    vertices: Vec<Vec2>,
    /// Vertical extent (m), centred on the plane. At most [`Occluder::MAX_HEIGHT`].
    height: f32,
}

impl Occluder {
    /// Height of the tallest occluder. Bounds the shadow search in the sim and the
    /// renderer's shadow rays.
    pub const MAX_HEIGHT: f32 = 6.0;

    /// Taller bodies are capped at [`Occluder::MAX_HEIGHT`], so they cast slightly short
    /// shadows.
    pub fn new(vertices: Vec<Vec2>, height: f32) -> Self {
        Self {
            vertices,
            height: height.min(Self::MAX_HEIGHT),
        }
    }

    pub fn vertices(&self) -> &[Vec2] {
        &self.vertices
    }

    pub fn height(&self) -> f32 {
        self.height
    }
}

/// Things subject to the visibility rule (ships, canisters). Asteroids, crystals and
/// transports are always visible.
#[derive(Component, Reflect, Debug, Default, Clone)]
#[reflect(Component)]
pub struct Observable;

/// Until when a ship is exposed by its own actions.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Exposure {
    pub until_tick: u64,
}

/// What an observer can currently see (other than itself and the always-visible world),
/// and the ships it knows of but doesn't see. Any entity with `Sight` and a `Position` is an
/// observer: ships, and hazards that hunt ships. Everyone sees by the same rule and has
/// their own memory (PLAN §7.3).
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq)]
#[reflect(Component)]
pub struct Sight {
    pub visible: Vec<Entity>,
    /// Ships that dropped out of `visible` or that a radar ping found
    /// ([`crate::radar`]), oldest first, at most one per ship. A ship leaves this list
    /// when it is seen again, is destroyed or extracted, or after
    /// [`LightConfig::contact_memory_ticks`].
    pub contacts: Vec<Contact>,
}

/// Where and how fast a ship the observer doesn't see was moving when it last knew of it:
/// when it lost sight of the ship (a lost contact), or when a radar ping found it.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    pub ship: Entity,
    pub position: Vec2,
    pub velocity: Vec2,
    /// When the ship was there: the first tick it was no longer visible, or the ping's.
    pub tick: u64,
}

impl Contact {
    /// Where to look for the ship: a little ahead of where it was, along its velocity.
    pub fn search_point(&self, config: &LightConfig) -> Vec2 {
        self.position + self.velocity * config.contact_lead_secs
    }
}

/// How far (m) an observer sees lit things (PLAN §7.3); its sensor sees within
/// [`LightConfig::sensor_radius`] regardless. Every observer kind sets it from its config
/// when it is added: ships from [`LightConfig::ship_sight_range`], hazards as far as they
/// use their `Sight`. An entity with `Sight` but no `SightRange` sees nothing.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct SightRange(pub f32);

impl Sight {
    /// The contact for `ship`, if the observer knew of it recently.
    pub fn contact(&self, ship: Entity) -> Option<&Contact> {
        self.contacts.iter().find(|contact| contact.ship == ship)
    }

    /// Remembers `contact`, in place of an older one for the same ship.
    pub fn remember(&mut self, contact: Contact) {
        self.contacts.retain(|known| known.ship != contact.ship);
        self.contacts.push(contact);
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<LightConfig>()
        .register_type::<Occluder>()
        .register_type::<Observable>()
        .register_type::<Exposure>()
        .register_type::<Sight>()
        .register_type::<Contact>()
        .register_type::<LightSource>()
        .register_type::<SightRange>()
        .init_resource::<LightConfig>()
        .add_observer(set_ship_sight_range)
        .add_systems(
            FixedUpdate,
            (
                update_exposure
                    .after(crate::transport::charge_beacons)
                    .after(crate::ship::fly_ships),
                switch_ship_lights.after(crate::ship::turn_turrets),
            )
                .in_set(SimSet::Control),
        )
        .add_systems(
            FixedUpdate,
            expose_broken_shields.in_set(SimSet::Destruction),
        )
        // Last, so it sees this tick's spawns, deaths and extractions.
        .add_systems(
            FixedUpdate,
            update_sight
                .in_set(SimSet::Gameplay)
                .after(crate::transport::collect_canisters)
                .after(crate::arena::soft_boundary),
        );
}

fn set_ship_sight_range(trigger: On<Add<Ship>>, config: Res<LightConfig>, mut commands: Commands) {
    commands
        .entity(trigger.entity)
        .insert(SightRange(config.ship_sight_range));
}

fn update_exposure(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    mut ships: Query<(&ShipInput, &Propulsion, &mut Exposure), (With<Ship>, Without<ShipInactive>)>,
) {
    for (input, propulsion, mut exposure) in &mut ships {
        // `Propulsion` includes the brake, so a hard brake exposes like hard thrust.
        if input.fire || input.beam || propulsion.linear.length() > config.exposure_thrust {
            exposure.until_tick = tick.0 + config.exposure_ticks as u64;
        }
    }
}

/// Active ships with their lights on carry a [`LightSource`] whose cone follows the turret.
fn switch_ship_lights(
    mut commands: Commands,
    config: Res<LightConfig>,
    mut ships: Query<
        (
            Entity,
            &ShipInput,
            &Turret,
            Has<ShipInactive>,
            Option<&mut LightSource>,
        ),
        With<Ship>,
    >,
) {
    for (ship, input, turret, inactive, light) in &mut ships {
        if !input.lights || inactive {
            if light.is_some() {
                commands.entity(ship).remove::<LightSource>();
            }
            continue;
        }
        let wanted = LightSource {
            pool_radius: config.ship_light_radius,
            cone_direction: turret.direction(),
            cone_range: config.headlight_range,
            cone_half_angle: config.headlight_half_angle,
        };
        match light {
            Some(mut light) => {
                light.set_if_neq(wanted);
            }
            None => {
                commands.entity(ship).insert(wanted);
            }
        }
    }
}

/// The flash of a breaking shield gives the ship away.
fn expose_broken_shields(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    mut broken: MessageReader<ShieldBroken>,
    mut exposures: Query<&mut Exposure>,
) {
    for event in broken.read() {
        if let Ok(mut exposure) = exposures.get_mut(event.entity) {
            exposure.until_tick = exposure
                .until_tick
                .max(tick.0 + config.exposure_ticks as u64);
        }
    }
}

/// A light an entity gives off: a pool around it plus a cone (PLAN §7.1). Ships carry one
/// while their lights are on (the headlight cone sits on the turret, so it shows where the
/// ship aims), sentries while their searchlight works. Present only while the light is on;
/// its owner derives it every tick, so it is not networked.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct LightSource {
    pub pool_radius: f32,
    /// World-space unit vector along the cone.
    pub cone_direction: Vec2,
    pub cone_range: f32,
    /// Half opening angle (rad) of the cone.
    pub cone_half_angle: f32,
}

impl LightSource {
    /// Whether `point` lies in the pool or cone of this light at `origin` (ignoring rocks).
    pub fn covers(&self, origin: Vec2, point: Vec2) -> bool {
        let offset = point - origin;
        let distance = offset.length();
        let in_pool = distance <= self.pool_radius;
        let in_cone = distance <= self.cone_range
            && self.cone_direction.angle_to(offset).abs() <= self.cone_half_angle;
        in_pool || in_cone
    }
}

/// Whether the star's light is blocked before reaching `point` (PLAN §7.2): the ray
/// towards the star hits an occluder within that occluder's shadow length. `filter`
/// usually excludes the thing at `point`.
pub fn in_star_shadow(
    spatial: &SpatialQuery,
    occluders: &Query<&Occluder>,
    config: &LightConfig,
    star: Dir2,
    point: Vec2,
    filter: &SpatialQueryFilter,
) -> bool {
    spatial
        .ray_hits(
            point,
            star,
            config.shadow_length(Occluder::MAX_HEIGHT),
            8,
            true,
            filter,
        )
        .iter()
        .any(|hit| {
            occluders
                .get(hit.entity)
                .is_ok_and(|occluder| hit.distance <= config.shadow_length(occluder.height))
        })
}

/// Whether a straight line between two points is blocked by an occluder that `filter`
/// lets through (it usually excludes the thing at `to`).
pub fn blocked_by_occluder(
    spatial: &SpatialQuery,
    occluders: &Query<&Occluder>,
    from: Vec2,
    to: Vec2,
    filter: &SpatialQueryFilter,
) -> bool {
    let offset = to - from;
    let Ok(direction) = Dir2::new(offset) else {
        return false;
    };
    spatial
        .cast_ray_predicate(from, direction, offset.length(), true, filter, &|e| {
            occluders.contains(e)
        })
        .is_some()
}

/// An observable as `update_sight` sees it this tick. What takes rays is worked out only
/// once an observer has it in range, and then only once.
struct SightTarget {
    entity: Entity,
    position: Vec2,
    exposed: bool,
    /// Excludes the target itself from the rays that end at it.
    filter: OnceCell<SpatialQueryFilter>,
    lit: OnceCell<bool>,
}

impl SightTarget {
    fn filter(&self) -> &SpatialQueryFilter {
        self.filter
            .get_or_init(|| SpatialQueryFilter::from_excluded_entities([self.entity]))
    }
}

/// Fills the `Sight` of every observer: ships, and hazards that hunt ships. Lights come
/// from every [`LightSource`]: ships and sentries. Ships that dropped out of view since
/// last tick become lost contacts, recorded where they are now (one tick past the last
/// sighting).
///
/// Distance comes first: a target beyond an observer's [`SightRange`] takes no ray, and
/// whether a target is lit (star shadow, light sources) is worked out the first time it is
/// in some observer's range, so targets nobody is near cost nothing.
pub(crate) fn update_sight(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    spatial: SpatialQuery,
    occluders: Query<&Occluder>,
    targets: Query<
        (Entity, &Position, Option<&Exposure>),
        (With<Observable>, Without<ShipInactive>),
    >,
    light_sources: Query<(&Position, &LightSource)>,
    ships: Query<(&Position, &LinearVelocity), (With<Ship>, Without<ShipInactive>)>,
    mut observers: Query<(
        Entity,
        &Position,
        &SightRange,
        &mut Sight,
        Has<ShipInactive>,
    )>,
) {
    let star = Dir2::new(config.star_direction(*tick)).unwrap_or(Dir2::X);
    let lights: Vec<(Vec2, LightSource)> = light_sources
        .iter()
        .map(|(position, light)| (position.0, *light))
        .collect();
    let targets: Vec<SightTarget> = targets
        .iter()
        .map(|(entity, position, exposure)| SightTarget {
            entity,
            position: position.0,
            exposed: exposure.is_some_and(|exposure| tick.0 < exposure.until_tick),
            filter: OnceCell::new(),
            lit: OnceCell::new(),
        })
        .collect();
    let is_lit = |target: &SightTarget| {
        *target.lit.get_or_init(|| {
            let point = target.position;
            let filter = target.filter();
            target.exposed
                || !in_star_shadow(&spatial, &occluders, &config, star, point, filter)
                || lights.iter().any(|(origin, light)| {
                    light.covers(*origin, point)
                        && !blocked_by_occluder(&spatial, &occluders, *origin, point, filter)
                })
        })
    };
    let sensor_squared = config.sensor_radius * config.sensor_radius;

    let mut previously_visible = Vec::new();
    for (observer, position, range, mut sight, inactive) in &mut observers {
        let Sight { visible, contacts } = &mut *sight;
        previously_visible.clear();
        previously_visible.append(visible);
        if inactive {
            contacts.clear();
            continue;
        }
        let here = position.0;
        let range_squared = range.0 * range.0;
        for target in &targets {
            if target.entity == observer {
                continue;
            }
            let distance_squared = target.position.distance_squared(here);
            let seen = distance_squared <= sensor_squared
                || (distance_squared <= range_squared
                    && is_lit(target)
                    && !blocked_by_occluder(
                        &spatial,
                        &occluders,
                        here,
                        target.position,
                        target.filter(),
                    ));
            if seen {
                visible.push(target.entity);
            }
        }

        contacts.retain(|contact| {
            tick.0 < contact.tick + config.contact_memory_ticks as u64
                && !visible.contains(&contact.ship)
                && ships.contains(contact.ship)
        });
        for &target in &previously_visible {
            if visible.contains(&target) {
                continue;
            }
            if let Ok((ship_position, velocity)) = ships.get(target) {
                contacts.push(Contact {
                    ship: target,
                    position: ship_position.0,
                    velocity: velocity.0,
                    tick: tick.0,
                });
            }
        }
    }
}
