//! Light, shadow and visibility (PLAN §7). Gameplay logic, not just rendering.
//!
//! - The star shines at a low elevation, so every [`Occluder`] (asteroids and any other
//!   solid body) casts a shadow whose length follows from its height (the renderer's real
//!   shadows match this).
//! - Ships can switch on their own lights (a small pool plus a headlight cone), and
//!   sentries sweep a searchlight. Both are a [`LightSource`] and light anything they reach.
//! - Firing, using the beam, hard thrust and a breaking shield *expose* a ship for a moment.
//! - Ship B is visible to ship A if A has line of sight to it (occluders block both light
//!   and sight) and A's [`Optics`] beat B's concealment at that distance (darkness, fog and
//!   exposure, [`crate::concealment`]), or if B is within A's short-range sensor. The same
//!   rule holds for hazards that look for ships (seekers, sentries, grapplers), each with
//!   its own optics.
//! - Observers remember for a few seconds where they lost sight of a ship, or where a
//!   radar ping found one ([`Contact`]).

use std::cell::OnceCell;

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::concealment::{Cover, Optics, Surroundings, clarity};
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
    /// Ships' [`Optics::range`] (m): how far they see a ship in plain view, safely beyond
    /// the corner of a view (about 60 m on a 16:9 screen, 74 m on 21:9, 47 m on a
    /// split-screen half).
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
    /// Targets in line of sight just beyond the reach, in the glimpse band
    /// ([`ConcealmentConfig::glimpse_band`](crate::concealment::ConcealmentConfig)): not
    /// seen, so nothing in the game reacts to them, but a player's client draws them
    /// faintly. Only ships glimpse, as players look through them.
    pub glimpsed: Vec<Glimpse>,
    /// Ships that dropped out of `visible` or that a radar ping found
    /// ([`crate::radar`]), oldest first, at most one per ship. A ship leaves this list
    /// when it is seen again, is destroyed or extracted, or after
    /// [`LightConfig::contact_memory_ticks`].
    pub contacts: Vec<Contact>,
}

/// A target an observer glimpses, and how clearly (between 0 and 1, both excluded).
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Glimpse {
    pub entity: Entity,
    pub clarity: f32,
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

impl Sight {
    /// How clearly the observer makes out `entity` (PLAN §7.3): 1 if it sees it, less in
    /// the glimpse band, 0 if it is hidden.
    pub fn clarity(&self, entity: Entity) -> f32 {
        if self.visible.contains(&entity) {
            return 1.0;
        }
        self.glimpsed
            .iter()
            .find(|glimpse| glimpse.entity == entity)
            .map_or(0.0, |glimpse| glimpse.clarity)
    }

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
        .register_type::<Glimpse>()
        .register_type::<Contact>()
        .register_type::<LightSource>()
        .init_resource::<LightConfig>()
        .add_observer(set_ship_optics)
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

fn set_ship_optics(trigger: On<Add<Ship>>, config: Res<LightConfig>, mut commands: Commands) {
    commands.entity(trigger.entity).insert(Optics {
        range: config.ship_sight_range,
    });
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
    /// Brightness at which a point counts as fully lit (PLAN §7.3): the pool's at its
    /// source, so a light always lights its owner fully.
    pub const FULL_BRIGHTNESS: f32 = POOL_BRIGHTNESS;
    /// Brightness below which a light adds nothing, and takes no ray.
    pub const MIN_BRIGHTNESS: f32 = 1e-3;

    /// How bright this light at `origin` is at `point`, ignoring rocks: the shape the
    /// client's light pass draws (`light_field.wesl`, which mirrors these constants), so
    /// what looks lit is as lit in the sim. The pool peaks at the source and falls off
    /// like a point light; the cone has soft sides. Both fade out smoothly a little past
    /// their nominal range.
    pub fn brightness_at(&self, origin: Vec2, point: Vec2) -> f32 {
        let offset = point - origin;
        let distance = offset.length();
        let mut brightness = 0.0;
        if self.pool_radius > 0.0 {
            let core = POOL_CORE * self.pool_radius;
            let pool_shape = 1.0 / (1.0 + (distance * distance) / (core * core));
            brightness += POOL_BRIGHTNESS
                * pool_shape
                * falloff(distance, self.pool_radius * POOL_FADE_FACTOR);
        }
        if self.cone_range > 0.0 {
            // Not `angle_to`, which is NaN at the source.
            let angle = self
                .cone_direction
                .perp_dot(offset)
                .atan2(self.cone_direction.dot(offset))
                .abs();
            let across = 1.0
                - smoothstep(
                    CONE_CORE * self.cone_half_angle,
                    CONE_EDGE * self.cone_half_angle,
                    angle,
                );
            let emerging = smoothstep(0.0, CONE_EMERGE, distance);
            brightness += CONE_BRIGHTNESS
                * across
                * emerging
                * falloff(distance, self.cone_range * CONE_FADE_FACTOR);
        }
        brightness
    }
}

/// How far past its nominal range (as a multiple of it) a light fades out.
const POOL_FADE_FACTOR: f32 = 1.6;
const POOL_BRIGHTNESS: f32 = 0.6;
/// Share of the pool radius within which the pool stays near full brightness.
const POOL_CORE: f32 = 0.5;
const CONE_FADE_FACTOR: f32 = 1.8;
/// The cone's sides soften from this share of its half angle to past it.
const CONE_CORE: f32 = 0.5;
const CONE_EDGE: f32 = 1.3;
const CONE_BRIGHTNESS: f32 = 1.5;
/// Distance (m) over which a cone builds up, so it doesn't add to the pool at the source.
const CONE_EMERGE: f32 = 3.0;

/// Smooth falloff from 1 at the light to 0 at `fade_distance`, flat near the light.
fn falloff(distance: f32, fade_distance: f32) -> f32 {
    let x = (distance / fade_distance).clamp(0.0, 1.0);
    let window = 1.0 - x * x;
    window * window
}

/// WGSL's `smoothstep`.
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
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
    cover: OnceCell<Cover>,
}

impl SightTarget {
    fn filter(&self) -> &SpatialQueryFilter {
        self.filter
            .get_or_init(|| SpatialQueryFilter::from_excluded_entities([self.entity]))
    }

    fn cover(&self, surroundings: &Surroundings) -> &Cover {
        self.cover
            .get_or_init(|| surroundings.cover(self.position, self.exposed, self.filter()))
    }
}

/// Fills the `Sight` of every observer: ships, and hazards that hunt ships (PLAN §7.3).
/// An observer sees a target in line of sight within its optics' reach for the target's
/// concealment against it, or within the sensor radius. One it saw last tick it keeps a
/// little farther ([`ConcealmentConfig::hysteresis`](crate::concealment::ConcealmentConfig)).
/// Ships also glimpse targets in line of sight in the band beyond their reach
/// ([`Sight::glimpsed`]). Ships that dropped out of view since last tick become lost
/// contacts, recorded where they are now (one tick past the last sighting).
///
/// Distance comes first: a target beyond an observer's [`Optics::range`] (times the band,
/// for ships) takes nothing more. What hides a target wherever it is seen from ([`Cover`]:
/// its light, the fog around it, its exposure) is worked out the first time it is in some
/// observer's range, so targets nobody is near cost nothing; the line-of-sight ray comes
/// last.
pub(crate) fn update_sight(
    tick: Res<SimTick>,
    config: Res<LightConfig>,
    surroundings: Surroundings,
    targets: Query<
        (Entity, &Position, Option<&Exposure>),
        (With<Observable>, Without<ShipInactive>),
    >,
    ships: Query<(&Position, &LinearVelocity), (With<Ship>, Without<ShipInactive>)>,
    mut observers: Query<(
        Entity,
        &Position,
        &Optics,
        &mut Sight,
        Has<Ship>,
        Has<ShipInactive>,
    )>,
) {
    let targets: Vec<SightTarget> = targets
        .iter()
        .map(|(entity, position, exposure)| SightTarget {
            entity,
            position: position.0,
            exposed: exposure.is_some_and(|exposure| tick.0 < exposure.until_tick),
            filter: OnceCell::new(),
            cover: OnceCell::new(),
        })
        .collect();
    let sensor_squared = config.sensor_radius * config.sensor_radius;
    let keep_stretch = 1.0 + surroundings.config.hysteresis;

    let mut previously_visible = Vec::new();
    for (observer, position, optics, mut sight, is_ship, inactive) in &mut observers {
        let Sight {
            visible,
            glimpsed,
            contacts,
        } = &mut *sight;
        previously_visible.clear();
        previously_visible.append(visible);
        glimpsed.clear();
        if inactive {
            contacts.clear();
            continue;
        }
        let band = if is_ship {
            surroundings.config.glimpse_band.max(1.0)
        } else {
            1.0
        };
        let here = position.0;
        for target in &targets {
            if target.entity == observer {
                continue;
            }
            let stretch = if previously_visible.contains(&target.entity) {
                keep_stretch
            } else {
                1.0
            };
            let distance_squared = target.position.distance_squared(here);
            if distance_squared <= sensor_squared {
                visible.push(target.entity);
                continue;
            }
            let range = optics.range * stretch.max(band);
            if distance_squared > range * range {
                continue;
            }
            let concealment =
                surroundings.concealment(target.cover(&surroundings), here, target.position);
            let reach = optics.reach(concealment);
            let distance = distance_squared.sqrt();
            let seen = distance <= reach * stretch;
            let clarity = if seen {
                1.0
            } else {
                clarity(reach, band, distance)
            };
            if clarity <= 0.0 || surroundings.blocked(here, target.position, target.filter()) {
                continue;
            }
            if seen {
                visible.push(target.entity);
            } else {
                glimpsed.push(Glimpse {
                    entity: target.entity,
                    clarity,
                });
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ship_light_lights_its_ship_and_its_cone_fully_then_fades() {
        let config = LightConfig::default();
        let light = LightSource {
            pool_radius: config.ship_light_radius,
            cone_direction: Vec2::X,
            cone_range: config.headlight_range,
            cone_half_angle: config.headlight_half_angle,
        };
        let lit =
            |point: Vec2| light.brightness_at(Vec2::ZERO, point) / LightSource::FULL_BRIGHTNESS;
        assert!(lit(Vec2::ZERO) >= 1.0, "its own ship");
        assert!(
            lit(Vec2::X * config.headlight_range) >= 1.0,
            "the cone's end"
        );
        let dim = lit(Vec2::X * 40.0);
        assert!(dim > 0.1 && dim < 0.6, "past the cone: {dim}");
        assert_eq!(lit(Vec2::X * 55.0), 0.0, "faded out");
        assert!(lit(Vec2::Y * 20.0) < 0.01, "beside the cone");
    }
}
