//! Crystals: the extraction resource.
//!
//! Crystals grow on asteroid surfaces ([`CrystalDeposit`]), fed from a finite reserve inside
//! the rock. Shooting a grown crystal knocks it off as a [`Pickup`]; every chip a hit cuts
//! off spills the crystals on it plus part of its share of the reserve, and breaking the
//! asteroid spills all surface crystals plus part of the reserve. Ships collect pickups
//! into their [`Cargo`] (see [`crate::pickup`]).

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::asteroid::Asteroid;
use crate::geometry::polygon_area;
use crate::health::{Damage, Destroyed};
use crate::pickup::{Pickup, PickupConfig, pickup_physics};
use crate::rng::SimRng;
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct CrystalConfig {
    /// Crystal slots per metre of asteroid perimeter (at least one per asteroid).
    pub slots_per_metre: f32,
    /// Units a single slot grows to.
    pub slot_capacity: f32,
    /// Growth per slot (units/s), drawn from the asteroid's reserve.
    pub growth_rate: f32,
    /// Growth and extraction happen in steps of this many ticks rather than every tick:
    /// whole-unit increments and far fewer network updates for deposits.
    pub step_ticks: u32,
    /// Reserve inside an asteroid per m² of area.
    pub reserve_per_area: f32,
    /// Share of the reserve that spills out when an asteroid breaks; the rest is split
    /// between the fragments by area.
    pub break_release: f32,
    /// How close (m) a hit must land to a crystal to knock it off.
    pub knock_radius: f32,
    /// Speed (m/s) at which knocked-off crystals leave the surface.
    pub knock_speed: f32,
    /// Maximum units per pickup; larger amounts are split into several.
    pub units_per_pickup: u32,
    /// Default cargo capacity of a ship (units).
    pub cargo_capacity: u32,
    /// Mass (kg) of one unit of crystal in a ship's hold: a full hold is a heavier,
    /// slower ship.
    pub unit_mass: f32,
}

impl Default for CrystalConfig {
    fn default() -> Self {
        Self {
            slots_per_metre: 0.25,
            slot_capacity: 5.0,
            growth_rate: 0.1,
            step_ticks: 128,
            reserve_per_area: 1.0,
            break_release: 0.3,
            knock_radius: 1.2,
            knock_speed: 3.0,
            units_per_pickup: 5,
            cargo_capacity: 60,
            // A full hold (60 units) adds about 80% to an empty ship's 2.4 kg.
            unit_mass: 0.032,
        }
    }
}

impl CrystalConfig {
    /// Whether growth/extraction steps on this tick.
    pub fn is_step(&self, tick: SimTick) -> bool {
        tick.0.is_multiple_of(self.step_ticks.max(1) as u64)
    }

    pub fn step_secs(&self) -> f32 {
        self.step_ticks as f32 / crate::TICK_HZ as f32
    }
}

/// Crystals on an asteroid's surface plus the reserve inside it.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct CrystalDeposit {
    pub slots: Vec<CrystalSlot>,
    /// Units left inside the asteroid. Feeds growth and extraction.
    pub reserve: f32,
}

#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CrystalSlot {
    /// On the asteroid outline, in the asteroid's local space.
    pub local_position: Vec2,
    pub amount: f32,
}

impl CrystalDeposit {
    /// Slots spread evenly (with jitter) along the outline. With `pre_grown`, slots start
    /// partly grown, paid for from the reserve.
    pub fn generate(
        rng: &mut SimRng,
        outline: &[Vec2],
        mut reserve: f32,
        config: &CrystalConfig,
        pre_grown: bool,
    ) -> Self {
        let edges: Vec<(Vec2, Vec2)> = (0..outline.len())
            .map(|i| (outline[i], outline[(i + 1) % outline.len()]))
            .collect();
        let perimeter: f32 = edges.iter().map(|(a, b)| a.distance(*b)).sum();
        let count = ((perimeter * config.slots_per_metre).round() as usize).max(1);

        let slots = (0..count)
            .map(|i| {
                let mut along = (i as f32 + rng.random_range(0.2..0.8)) / count as f32 * perimeter;
                let mut local_position = outline[0];
                for (a, b) in &edges {
                    let length = a.distance(*b);
                    if along <= length {
                        local_position = a.lerp(*b, along / length.max(1e-6));
                        break;
                    }
                    along -= length;
                }
                let amount = if pre_grown {
                    let grown = rng.random_range(0.0..config.slot_capacity).min(reserve);
                    reserve -= grown;
                    grown
                } else {
                    0.0
                };
                CrystalSlot { local_position, amount }
            })
            .collect();
        Self { slots, reserve }
    }

    pub fn surface_total(&self) -> f32 {
        self.slots.iter().map(|slot| slot.amount).sum()
    }

    /// Takes what a chip off the `-normal` side of the line through `point` (local space)
    /// carries away: the slots on it, and `share` of the reserve.
    pub(crate) fn take_chip(&mut self, point: Vec2, normal: Vec2, share: f32) -> ChippedCrystals {
        let mut surface = 0;
        self.slots.retain(|slot| {
            let on_chip = (slot.local_position - point).dot(normal) < 0.0;
            if on_chip {
                surface += slot.amount.floor() as u32;
            }
            !on_chip
        });
        let reserve = self.reserve * share.clamp(0.0, 1.0);
        self.reserve -= reserve;
        ChippedCrystals { surface, reserve }
    }
}

/// Crystals a chip took off an asteroid ([`CrystalDeposit::take_chip`]).
pub(crate) struct ChippedCrystals {
    /// Whole units of the surface crystals on the chip; fractions are lost with it.
    pub surface: u32,
    /// The chip's share of the reserve.
    pub reserve: f32,
}

/// Rounds `amount` to whole units, up with the probability of its fraction: small chips
/// spill nothing most of the time, but on average every chip spills its exact share.
pub(crate) fn whole_units(rng: &mut SimRng, amount: f32) -> u32 {
    let amount = amount.max(0.0);
    amount.floor() as u32 + u32::from(rng.random_range(0.0..1.0f32) < amount.fract())
}

/// Crystals carried by a ship.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Cargo {
    pub units: u32,
    /// Upgradable later.
    pub capacity: u32,
}

impl Default for Cargo {
    fn default() -> Self {
        Self {
            units: 0,
            capacity: CrystalConfig::default().cargo_capacity,
        }
    }
}

impl Cargo {
    pub fn free(&self) -> u32 {
        self.capacity.saturating_sub(self.units)
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<CrystalConfig>()
        .register_type::<CrystalDeposit>()
        .register_type::<Cargo>()
        .init_resource::<CrystalConfig>()
        .add_systems(
            FixedUpdate,
            (
                // Before `split_asteroids` despawns the broken asteroid.
                spill_broken_deposits
                    .in_set(SimSet::Destruction)
                    .after(crate::explosion::apply_explosions)
                    .before(crate::asteroid::split_asteroids)
                    .run_if(is_authoritative),
                (grow_crystals, knock_off_crystals.run_if(is_authoritative))
                    .chain()
                    .in_set(SimSet::Gameplay),
            ),
        );
}

/// Crystals released at one spot.
pub(crate) struct Spill {
    pub units: u32,
    pub origin: Vec2,
    /// Velocity of the source (rock surface, ship, canister).
    pub velocity: Vec2,
    /// Main direction to fly off in; `Vec2::ZERO` scatters in all directions.
    pub direction: Vec2,
}

/// Spawn a spill as pickups of at most `units_per_pickup` each.
pub(crate) fn spawn_crystal_pickups(
    commands: &mut Commands,
    rng: &mut SimRng,
    pickup_config: &PickupConfig,
    config: &CrystalConfig,
    spill: Spill,
) {
    let mut remaining = spill.units;
    while remaining > 0 {
        let chunk = remaining.min(config.units_per_pickup.max(1));
        remaining -= chunk;
        let heading = if spill.direction == Vec2::ZERO {
            Vec2::from_angle(rng.random_range(0.0..TAU))
        } else {
            Vec2::from_angle(rng.random_range(-0.6..0.6)).rotate(spill.direction.normalize())
        };
        let jitter = Vec2::from_angle(rng.random_range(0.0..TAU)) * rng.random_range(0.0..0.4);
        let position = spill.origin + jitter;
        let speed = config.knock_speed * rng.random_range(0.5..1.0);
        commands.spawn((
            Name::new("Crystal"),
            Pickup::Crystals { units: chunk },
            pickup_physics(pickup_config),
            Position(position),
            Rotation::IDENTITY,
            Transform::from_translation(position.extend(0.0)),
            LinearVelocity(spill.velocity + heading * speed),
        ));
    }
}

fn grow_crystals(
    tick: Res<SimTick>,
    config: Res<CrystalConfig>,
    mut deposits: Query<&mut CrystalDeposit>,
) {
    if !config.is_step(*tick) {
        return;
    }
    let growth = config.growth_rate * config.step_secs();
    for mut deposit in &mut deposits {
        let deposit = &mut *deposit;
        for slot in &mut deposit.slots {
            if deposit.reserve <= 0.0 {
                break;
            }
            let grown = growth
                .min(config.slot_capacity - slot.amount)
                .min(deposit.reserve)
                .max(0.0);
            slot.amount += grown;
            deposit.reserve -= grown;
        }
    }
}

/// A hit close to a grown crystal knocks off its whole units; the fraction stays.
pub(crate) fn knock_off_crystals(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    config: Res<CrystalConfig>,
    mut hits: MessageReader<Damage>,
    mut asteroids: Query<(&mut CrystalDeposit, &Position, &Rotation, &LinearVelocity, &AngularVelocity)>,
) {
    for hit in hits.read() {
        let Ok((mut deposit, position, rotation, lin_vel, ang_vel)) = asteroids.get_mut(hit.target)
        else {
            continue;
        };
        let nearest = deposit
            .slots
            .iter_mut()
            .filter(|slot| slot.amount >= 1.0)
            .map(|slot| {
                let world = position.0 + *rotation * slot.local_position;
                (world.distance(hit.point), world, slot)
            })
            .filter(|(distance, ..)| *distance <= config.knock_radius)
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((_, world, slot)) = nearest else {
            continue;
        };
        let units = slot.amount.floor();
        slot.amount -= units;

        let outward = (world - position.0).normalize_or(-hit.direction);
        let surface_velocity = lin_vel.0 + ang_vel.0 * (world - position.0).perp();
        spawn_crystal_pickups(&mut commands, &mut rng, &pickup_config, &config, Spill {
            units: units as u32,
            origin: world + outward * (pickup_config.radius + 0.1),
            velocity: surface_velocity,
            direction: outward,
        });
    }
}

/// Breaking an asteroid spills all surface crystals and part of the reserve (from the
/// crack, on the side the killing shot came from). Fragments get the rest of the reserve
/// in `split_asteroids`.
fn spill_broken_deposits(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    config: Res<CrystalConfig>,
    mut destroyed: MessageReader<Destroyed>,
    asteroids: Query<(&CrystalDeposit, &Position, &Rotation, &LinearVelocity, &AngularVelocity), With<Asteroid>>,
) {
    for event in destroyed.read() {
        let Ok((deposit, position, rotation, lin_vel, ang_vel)) = asteroids.get(event.entity) else {
            continue;
        };
        for slot in &deposit.slots {
            let units = slot.amount.floor() as u32;
            if units == 0 {
                continue;
            }
            let offset = *rotation * slot.local_position;
            let outward = offset.normalize_or(Vec2::X);
            spawn_crystal_pickups(&mut commands, &mut rng, &pickup_config, &config, Spill {
                units,
                origin: position.0 + offset + outward * (pickup_config.radius + 0.1),
                velocity: lin_vel.0 + ang_vel.0 * offset.perp(),
                direction: outward,
            });
        }
        let inside = (deposit.reserve * config.break_release).floor() as u32;
        let back = -event.direction.normalize_or(Vec2::X);
        spawn_crystal_pickups(&mut commands, &mut rng, &pickup_config, &config, Spill {
            units: inside,
            origin: event.point + back * (pickup_config.radius + 0.3),
            velocity: lin_vel.0,
            direction: back,
        });
    }
}

/// Reserve of a freshly generated asteroid with this outline.
pub fn initial_reserve(outline: &[Vec2], config: &CrystalConfig) -> f32 {
    polygon_area(outline) * config.reserve_per_area
}
