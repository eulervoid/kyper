//! Light, shadow and visibility (PLAN §7). Gameplay logic, not just rendering.
//!
//! - The star shines at a low elevation, so every solid body (asteroids, derelicts) casts
//!   a long shadow: its [`StarFootprint`](crate::slice::StarFootprint), derived from the
//!   part of its mesh above the plane ([`ShadowCaster`]).
//! - Ships can switch on their own lights (a small pool plus a headlight cone), and
//!   sentries sweep a searchlight. Both are a [`LightSource`] and light anything they reach.
//! - Firing, using the beam, hard thrust and a breaking shield *expose* a ship for a moment.
//! - Ship B is visible to ship A if A has line of sight to it (a body's
//!   [`CrossSection`] blocks both light and sight) and A's [`Optics`] beat B's concealment at that distance (darkness, fog and
//!   exposure, [`crate::concealment`]), or if B is within A's short-range sensor. The same
//!   rule holds for hazards that look for ships (seekers, sentries, grapplers), each with
//!   its own optics.
//! - Observers remember for a few seconds where they lost sight of a ship, or where a
//!   probe pinged one ([`Contact`]).

use std::cell::OnceCell;

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::concealment::{Cover, Optics, Surroundings, clarity};
use crate::health::ShieldBroken;
use crate::input::ShipInput;
use crate::ship::{Propulsion, Ship, ShipInactive, Turret};
use crate::slice::{CrossSection, ShadowCaster};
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

    /// Unit vector towards the star, above the plane.
    pub fn star_vector(&self, tick: SimTick) -> Vec3 {
        (self.star_direction(tick) * self.star_elevation.cos()).extend(self.star_elevation.sin())
    }
}

/// Things subject to the visibility rule (ships, canisters). Asteroids, substances and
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
    /// Ships that dropped out of `visible` or that a probe tracks
    /// ([`crate::probe`]), oldest first, at most one per ship. A ship leaves this list
    /// when it is seen again, is destroyed or extracted, or after
    /// [`LightConfig::contact_memory_ticks`].
    pub contacts: Vec<Contact>,
    /// Ships (or decoys) one of the observer's probes pinged, which it knows where they are
    /// until the track runs out, seen or not ([`crate::probe::follow_tracks`]).
    pub tracks: Vec<Track>,
}

/// A ship a probe pinged, followed until `until_tick`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Track {
    pub ship: Entity,
    pub until_tick: u64,
}

/// A target an observer glimpses, and how clearly (between 0 and 1, both excluded).
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Glimpse {
    pub entity: Entity,
    pub clarity: f32,
}

/// Where and how fast a ship the observer doesn't see was moving when it last knew of it:
/// when it lost sight of the ship (a lost contact), or when one of its probes pinged it.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Contact {
    /// The ship, or a decoy a probe took for one ([`crate::decoy`]).
    pub ship: Entity,
    pub position: Vec2,
    pub velocity: Vec2,
    /// When the ship was there: the first tick it was no longer visible, or the ping's.
    pub tick: u64,
    pub kind: ContactKind,
}

/// How the observer came to know of a ship it doesn't see.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ContactKind {
    /// It lost sight of the ship.
    LostSight,
    /// One of its probes pinged the ship, and it is tracked: the contact follows it, a
    /// new one every tick, until the track runs out (PLAN §7.6).
    Tracked,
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

    /// Tracks `ship` until `until_tick`, or longer if it is tracked longer already.
    pub fn track(&mut self, ship: Entity, until_tick: u64) {
        match self.tracks.iter_mut().find(|track| track.ship == ship) {
            Some(track) => track.until_tick = track.until_tick.max(until_tick),
            None => self.tracks.push(Track { ship, until_tick }),
        }
    }

    /// Remembers `contact`, in place of an older one for the same ship.
    pub fn remember(&mut self, contact: Contact) {
        self.contacts.retain(|known| known.ship != contact.ship);
        self.contacts.push(contact);
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<LightConfig>()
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

pub(crate) fn update_exposure(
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
pub(crate) fn expose_broken_shields(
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
    /// Brightness at which a point counts as fully lit (PLAN §7.3): the cone's at its
    /// nominal range, on its axis. The pool is twice as bright at its source, so a light
    /// always lights its owner fully.
    pub const FULL_BRIGHTNESS: f32 = 0.3;
    /// Brightness below which a light adds nothing, and takes no ray.
    pub const MIN_BRIGHTNESS: f32 = 1e-3;

    /// How bright this light at `origin` is at `point`, ignoring rocks: its pool's and its
    /// cone's lamps, as the client's Bevy lights shine them (falloff and cone, PLAN §7.4),
    /// so what looks lit is as lit in the sim.
    pub fn brightness_at(&self, origin: Vec2, point: Vec2) -> f32 {
        let offset = point - origin;
        let pool = self.pool().map_or(0.0, |pool| pool.brightness_at(offset));
        let cone = self.cone().map_or(0.0, |cone| cone.brightness_at(offset));
        pool + cone
    }

    /// The pool, a point light: as bright as a [`Lamp::pool`] of `pool_radius`.
    pub fn pool(&self) -> Option<Lamp> {
        (self.pool_radius > 0.0).then(|| Lamp::pool(self.pool_radius, 1.0))
    }

    /// The cone, a spotlight along `cone_direction`: as bright as [`FULL_BRIGHTNESS`] on
    /// its axis at `cone_range`, fading out a little past it, with soft sides.
    ///
    /// [`FULL_BRIGHTNESS`]: Self::FULL_BRIGHTNESS
    pub fn cone(&self) -> Option<ConeLamp> {
        if self.cone_range <= 0.0 {
            return None;
        }
        let mut cone = ConeLamp {
            lamp: Lamp {
                softening: CONE_SOFTENING,
                intensity: 1.0,
                range: self.cone_range * CONE_FADE_FACTOR,
            },
            direction: self.cone_direction,
            inner_angle: CONE_CORE * self.cone_half_angle,
            outer_angle: CONE_EDGE * self.cone_half_angle,
        };
        let at_range = cone.brightness_at(self.cone_direction * self.cone_range);
        cone.lamp.intensity = CONE_REACH_MARGIN * Self::FULL_BRIGHTNESS / at_range.max(1e-9);
        Some(cone)
    }

    /// Spots this light at `origin` lights when nothing is in the way, spread over its pool
    /// and its cone, to tell whether an observer sees any of it
    /// ([`Surroundings::light_shows`]).
    pub(crate) fn lit_spots(&self, origin: Vec2) -> impl Iterator<Item = Vec2> {
        let light = *self;
        let pool = (0..LIT_POOL_SPOTS).map(move |index| {
            let angle = std::f32::consts::TAU * index as f32 / LIT_POOL_SPOTS as f32;
            Vec2::from_angle(angle) * light.pool_radius
        });
        let cone = LIT_CONE_ANGLES.into_iter().flat_map(move |angle| {
            let direction =
                Vec2::from_angle(angle * light.cone_half_angle).rotate(light.cone_direction);
            LIT_CONE_DISTANCES
                .into_iter()
                .map(move |distance| direction * distance * light.cone_range)
        });
        pool.chain(cone)
            .map(move |offset| origin + offset)
            .filter(move |&spot| light.brightness_at(origin, spot) > LIT_SPOT_BRIGHTNESS)
    }
}

/// How many spots of a pool [`LightSource::lit_spots`] takes, around its rim.
const LIT_POOL_SPOTS: usize = 6;
/// Where in a cone they lie: shares of its half angle and of its range.
const LIT_CONE_ANGLES: [f32; 5] = [-1.0, -0.5, 0.0, 0.5, 1.0];
const LIT_CONE_DISTANCES: [f32; 6] = [0.15, 0.35, 0.6, 0.85, 1.1, 1.4];
/// Spots dimmer than this are left out: hardly anything to see.
const LIT_SPOT_BRIGHTNESS: f32 = 0.05 * LightSource::FULL_BRIGHTNESS;

/// A light that shines from a point in the plane, as the client's Bevy point lights do
/// (PLAN §7.4): inverse square, softened near its source (`1 / (d² + softening²)`), and
/// windowed to nothing at `range` (Bevy's `getDistanceAttenuation`). Brightness is how
/// bright it draws a white surface facing it, on the scale the client's colours are tuned
/// on (the star's light is `STAR_COLOR`, about 1.9).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lamp {
    /// Distance (m) within which it brightens no further: it is as bright at its source as
    /// a lamp this far away would be, so it doesn't blow out what is next to it.
    pub softening: f32,
    /// Brightness 1 m from it (brightness × m²).
    pub intensity: f32,
    /// Distance (m) at which it has faded to nothing.
    pub range: f32,
}

impl Lamp {
    /// A pool of light around a point in the plane, `radius` (m) across in effect and
    /// `brightness` times as bright as a ship light's pool. Softened over half its radius,
    /// so it falls off gently near its source (`1 / (1 + d² / s²)`) and like a point light
    /// further out, and fades out a little past its radius.
    pub fn pool(radius: f32, brightness: f32) -> Self {
        let softening = POOL_CORE * radius;
        Self {
            softening,
            intensity: POOL_BRIGHTNESS * brightness * softening * softening,
            range: radius * POOL_FADE_FACTOR,
        }
    }

    /// How bright it is at `offset` from it.
    pub fn brightness_at(&self, offset: Vec2) -> f32 {
        let distance_squared = offset.length_squared();
        self.intensity * range_window(distance_squared, self.range)
            / (distance_squared + self.softening * self.softening).max(1e-4)
    }
}

/// A spotlight: a [`Lamp`] that shines only along `direction` (in the plane), fully within
/// `inner_angle` of it and fading to nothing at `outer_angle` (Bevy's spot attenuation).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ConeLamp {
    pub lamp: Lamp,
    /// World-space unit vector.
    pub direction: Vec2,
    /// Half angles (rad).
    pub inner_angle: f32,
    pub outer_angle: f32,
}

impl ConeLamp {
    /// How bright it is at `offset` from it.
    pub fn brightness_at(&self, offset: Vec2) -> f32 {
        let Some(towards) = offset.try_normalize() else {
            return 0.0;
        };
        let cos_angle = towards.dot(self.direction);
        self.lamp.brightness_at(offset) * self.attenuation(cos_angle)
    }

    /// Bevy's spot attenuation (Filament's): smooth between the cone's inner and outer
    /// angle, by the cosine of the angle from its axis.
    fn attenuation(&self, cos_angle: f32) -> f32 {
        let cos_outer = self.outer_angle.cos();
        let scale = 1.0 / (self.inner_angle.cos() - cos_outer).max(1e-4);
        let attenuation = ((cos_angle - cos_outer) * scale).clamp(0.0, 1.0);
        attenuation * attenuation
    }
}

/// The window of Bevy's `getDistanceAttenuation`: 1 at the source, smoothly 0 at `range`.
/// (Bevy divides it by the distance squared; [`Lamp`] by the softened one.)
fn range_window(distance_squared: f32, range: f32) -> f32 {
    let factor = distance_squared / (range * range);
    let window = (1.0 - factor * factor).clamp(0.0, 1.0);
    window * window
}

/// How far past its radius (as a multiple of it) a pool fades out.
const POOL_FADE_FACTOR: f32 = 1.6;
/// A ship light's pool at its source: twice what lights a point fully.
const POOL_BRIGHTNESS: f32 = 2.0 * LightSource::FULL_BRIGHTNESS;
/// Share of the pool radius it is softened over.
const POOL_CORE: f32 = 0.5;
/// How far past its nominal range (as a multiple of it) a cone fades out.
const CONE_FADE_FACTOR: f32 = 1.8;
/// The cone's sides soften from this share of its half angle to past it.
const CONE_CORE: f32 = 0.5;
const CONE_EDGE: f32 = 1.3;
/// Distance (m) a cone is softened over.
const CONE_SOFTENING: f32 = 1.0;
/// A cone is a little brighter than full at its range, so it lights a point there fully.
const CONE_REACH_MARGIN: f32 = 1.02;

/// Whether the star's light is blocked before reaching `point` (PLAN §7.2): it lies in a
/// body's star footprint. `star` points towards the star ([`LightConfig::star_vector`]).
pub fn in_star_shadow(
    casters: &Query<(&Position, &Rotation, &ShadowCaster)>,
    star: Vec3,
    point: Vec2,
) -> bool {
    casters.iter().any(|(position, rotation, caster)| {
        let to_local = rotation.inverse();
        let local_star = (to_local * star.truncate()).extend(star.z);
        caster.shades(to_local * (point - position.0), local_star)
    })
}

/// Whether a straight line between two points is blocked by a body's cross-section that
/// `filter` lets through (it usually excludes the thing at `to`). The cross-section is the
/// body's collider, so this is a ray cast.
pub fn blocked_by_cross_section(
    spatial: &SpatialQuery,
    sections: &Query<(), With<CrossSection>>,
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
            sections.contains(e)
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
    decoys: Query<(), With<crate::decoy::Decoy>>,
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
            tracks: _,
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
                && (ships.contains(contact.ship) || decoys.contains(contact.ship))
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
                    kind: ContactKind::LostSight,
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

    #[test]
    fn a_pool_lights_its_source_fully_falls_off_gently_and_fades_past_its_radius() {
        let pool = Lamp::pool(6.0, 1.0);
        let at = |distance: f32| pool.brightness_at(Vec2::X * distance);
        assert!(at(0.0) > 1.9 * LightSource::FULL_BRIGHTNESS, "{}", at(0.0));
        // `1 / (1 + d² / h²)` near the source, h = 3 m, a little less for the window.
        let half_height = at(3.0) / at(0.0);
        assert!(half_height > 0.42 && half_height <= 0.5, "{half_height}");
        assert_eq!(at(6.0 * 1.6), 0.0);
    }
}
