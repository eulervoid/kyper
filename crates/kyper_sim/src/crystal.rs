//! Crystals: the extraction resource (`docs/PLAN.md` §6.2).
//!
//! A few rocks hold a [`CrystalDeposit`]: a reserve of one [`CrystalKind`], which runs
//! through the whole rock. Ships drill it out anywhere on the rock (see [`crate::drill`]),
//! or set a mining rig on it ([`crate::rig`]). Shooting chips off a rock or breaking it
//! spills a little as [`Pickup`]s; a broken rock's fragments share what is left by area.
//! Ships collect pickups into their hold (see [`crate::pickup`]).
//!
//! No way of mining gets out all of the reserve it uses up. Its **efficiency** is the share
//! it does: blasting's is the lowest ([`CrystalConfig::blasting_efficiency`]), a ship's
//! drill does better ([`crate::drill::DrillConfig::efficiency`]) and a rig best
//! ([`crate::rig::RigConfig::efficiency`]).

use std::f32::consts::TAU;
use std::ops::RangeInclusive;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, ArenaPart};
use crate::asteroid::Asteroid;
use crate::health::Destroyed;
use crate::pickup::{Pickup, PickupConfig, pickup_physics};
use crate::rng::SimRng;
use crate::{SimSet, is_authoritative};

/// The kinds of crystal, by worth: the same weight, but a rare unit sells for 4 common
/// ones and an exotic one for 12. A rock holds one kind.
#[derive(
    Reflect,
    Debug,
    Default,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Hash,
    PartialOrd,
    Ord,
    Serialize,
    Deserialize,
)]
pub enum CrystalKind {
    #[default]
    Common,
    Rare,
    Exotic,
}

impl CrystalKind {
    /// From the most valuable down.
    pub const BY_WORTH: [CrystalKind; 3] =
        [CrystalKind::Exotic, CrystalKind::Rare, CrystalKind::Common];

    /// Credits a unit sells for at the base station: the one source of its value, which
    /// `kyper_profile::price` follows.
    pub fn credits(self) -> u32 {
        match self {
            CrystalKind::Common => 1,
            CrystalKind::Rare => 4,
            CrystalKind::Exotic => 12,
        }
    }
}

/// Crystal units by kind: what a hold, canister, transport, nest or haul holds.
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Crystals {
    common: u32,
    rare: u32,
    exotic: u32,
}

impl Crystals {
    pub const NONE: Crystals = Crystals {
        common: 0,
        rare: 0,
        exotic: 0,
    };

    /// `units` of `kind`.
    pub fn of(kind: CrystalKind, units: u32) -> Self {
        let mut crystals = Self::NONE;
        *crystals.units_mut(kind) = units;
        crystals
    }

    /// Units of `kind`.
    pub fn units_of(&self, kind: CrystalKind) -> u32 {
        match kind {
            CrystalKind::Common => self.common,
            CrystalKind::Rare => self.rare,
            CrystalKind::Exotic => self.exotic,
        }
    }

    fn units_mut(&mut self, kind: CrystalKind) -> &mut u32 {
        match kind {
            CrystalKind::Common => &mut self.common,
            CrystalKind::Rare => &mut self.rare,
            CrystalKind::Exotic => &mut self.exotic,
        }
    }

    /// Units of every kind together.
    pub fn units(&self) -> u32 {
        self.common + self.rare + self.exotic
    }

    pub fn is_empty(&self) -> bool {
        self.units() == 0
    }

    /// Credits they sell for.
    pub fn credits(&self) -> u32 {
        CrystalKind::BY_WORTH
            .into_iter()
            .map(|kind| self.units_of(kind) * kind.credits())
            .sum()
    }

    /// The kinds it has, most valuable first, with their units.
    pub fn kinds(&self) -> impl Iterator<Item = (CrystalKind, u32)> + '_ {
        CrystalKind::BY_WORTH
            .into_iter()
            .map(|kind| (kind, self.units_of(kind)))
            .filter(|(_, units)| *units > 0)
    }

    /// The most valuable kind it has.
    pub fn best_kind(&self) -> Option<CrystalKind> {
        self.kinds().next().map(|(kind, _)| kind)
    }

    pub fn add(&mut self, other: Crystals) {
        for kind in CrystalKind::BY_WORTH {
            *self.units_mut(kind) += other.units_of(kind);
        }
    }

    /// Takes out up to `units` of `kind`; returns them.
    pub fn take_of(&mut self, kind: CrystalKind, units: u32) -> Crystals {
        let count = self.units_mut(kind);
        let taken = units.min(*count);
        *count -= taken;
        Crystals::of(kind, taken)
    }

    /// Takes out up to `units`, the most valuable first; returns them.
    pub fn take(&mut self, units: u32) -> Crystals {
        let mut taken = Crystals::NONE;
        let mut left = units;
        for kind in CrystalKind::BY_WORTH {
            let count = self.units_mut(kind);
            let take = left.min(*count);
            *count -= take;
            *taken.units_mut(kind) += take;
            left -= take;
        }
        taken
    }
}

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct CrystalConfig {
    /// Rocks with a deposit of each kind in a match, the rarer ones further out.
    pub common_deposits: usize,
    pub rare_deposits: usize,
    pub exotic_deposits: usize,
    /// Only rocks within this far (m) of the asteroid field's edge hold rare and exotic
    /// crystals.
    pub rare_max_depth: f32,
    pub exotic_max_depth: f32,
    /// Rocks smaller than this radius (m) hold no deposit: they break too easily.
    pub min_deposit_radius: f32,
    /// Units in a deposit of each kind, both inclusive: the rarer, the fewer, but each worth
    /// more in all. Mining gets out only a share of them (its efficiency).
    pub common_reserve: RangeInclusive<u32>,
    pub rare_reserve: RangeInclusive<u32>,
    pub exotic_reserve: RangeInclusive<u32>,
    /// Share of the reserve that shots and explosions blast out when a rock breaks; the rest
    /// is shared between the fragments by area.
    pub break_release: f32,
    /// Share of the reserve blasted out, by a break or in a chip that turns to dust, that
    /// spills as pickups; the rest is lost.
    pub blasting_efficiency: f32,
    /// Speed (m/s) at which spilled crystals fly off.
    pub spill_speed: f32,
    /// Maximum units per pickup; larger amounts are split into several.
    pub units_per_pickup: u32,
}

impl Default for CrystalConfig {
    fn default() -> Self {
        Self {
            common_deposits: 6,
            rare_deposits: 3,
            exotic_deposits: 2,
            // 88 % and 64 % of the default field's area.
            rare_max_depth: 130.0,
            exotic_max_depth: 80.0,
            min_deposit_radius: 4.0,
            common_reserve: 160..=280,
            rare_reserve: 72..=120,
            exotic_reserve: 32..=56,
            break_release: 0.15,
            blasting_efficiency: 0.2,
            spill_speed: 3.0,
            units_per_pickup: 5,
        }
    }
}

impl CrystalConfig {
    /// How many rocks get a deposit of `kind`.
    pub fn deposits(&self, kind: CrystalKind) -> usize {
        match kind {
            CrystalKind::Common => self.common_deposits,
            CrystalKind::Rare => self.rare_deposits,
            CrystalKind::Exotic => self.exotic_deposits,
        }
    }

    /// How far (m) from the asteroid field's edge a rock may lie at most to hold `kind`.
    pub fn max_depth(&self, kind: CrystalKind) -> f32 {
        match kind {
            CrystalKind::Common => f32::INFINITY,
            CrystalKind::Rare => self.rare_max_depth,
            CrystalKind::Exotic => self.exotic_max_depth,
        }
    }

    /// The units a deposit of `kind` starts with.
    pub fn reserve(&self, kind: CrystalKind) -> RangeInclusive<u32> {
        match kind {
            CrystalKind::Common => self.common_reserve.clone(),
            CrystalKind::Rare => self.rare_reserve.clone(),
            CrystalKind::Exotic => self.exotic_reserve.clone(),
        }
    }
}

/// The crystals that run through a rock.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct CrystalDeposit {
    pub kind: CrystalKind,
    /// Units left inside; 0 once the rock is mined dry.
    pub reserve: u32,
}

impl CrystalDeposit {
    /// Takes the `share` of the reserve that a chip carries away, rounded with `rng` so that
    /// on average every chip takes its exact share.
    pub(crate) fn take_chip(&mut self, rng: &mut SimRng, share: f32) -> CrystalDeposit {
        let taken = whole_units(rng, self.reserve as f32 * share.clamp(0.0, 1.0)).min(self.reserve);
        self.reserve -= taken;
        CrystalDeposit {
            kind: self.kind,
            reserve: taken,
        }
    }

    /// Mines one unit, if any is left, and uses up as much of the reserve as that takes at
    /// `efficiency` (above 0, at most 1): 2 units at 0.5. Where that isn't a whole number it
    /// varies from unit to unit, so that a deposit mined dry gives its exact share, rounded up.
    pub fn mine_unit(&mut self, efficiency: f32) -> Crystals {
        if self.reserve == 0 {
            return Crystals::NONE;
        }
        let units_left = (self.reserve as f32 * efficiency).ceil();
        let reserve_after = ((units_left - 1.0) / efficiency) as u32;
        self.reserve = reserve_after.min(self.reserve - 1);
        Crystals::of(self.kind, 1)
    }
}

/// Rounds `amount` to whole units, up with the probability of its fraction: small shares
/// come to nothing most of the time, but on average every share is exact.
pub(crate) fn whole_units(rng: &mut SimRng, amount: f32) -> u32 {
    let amount = amount.max(0.0);
    amount.floor() as u32 + u32::from(rng.random_range(0.0..1.0f32) < amount.fract())
}

/// Picks the rocks that hold deposits among `rocks` (position and radius, in spawn order):
/// for each kind, rarest first, random ones far enough out and big enough. Returns the
/// index of each chosen rock and its kind.
pub(crate) fn choose_deposit_rocks(
    rng: &mut SimRng,
    rocks: &[(Vec2, f32)],
    arena: &ArenaConfig,
    config: &CrystalConfig,
) -> Vec<(usize, CrystalKind)> {
    let mut chosen: Vec<(usize, CrystalKind)> = Vec::new();
    for kind in CrystalKind::BY_WORTH {
        let max_depth = config.max_depth(kind);
        let mut candidates: Vec<usize> = (0..rocks.len())
            .filter(|&index| {
                let (position, radius) = rocks[index];
                radius >= config.min_deposit_radius
                    && arena.distance_to_edge(ArenaPart::Field, position) <= max_depth
                    && chosen.iter().all(|(taken, _)| *taken != index)
            })
            .collect();
        for _ in 0..config.deposits(kind) {
            if candidates.is_empty() {
                break;
            }
            let index = candidates.swap_remove(rng.random_range(0..candidates.len()));
            chosen.push((index, kind));
        }
    }
    chosen
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<CrystalConfig>()
        .register_type::<CrystalDeposit>()
        .init_resource::<CrystalConfig>()
        .add_systems(
            FixedUpdate,
            // Before `split_asteroids` despawns the broken asteroid.
            spill_broken_deposits
                .in_set(SimSet::Destruction)
                .after(crate::explosion::apply_blasts)
                .before(crate::asteroid::split_asteroids)
                .run_if(is_authoritative),
        );
}

/// Crystals released at one spot.
pub(crate) struct Spill {
    pub crystals: Crystals,
    pub origin: Vec2,
    /// Velocity of the source (rock surface, ship, canister).
    pub velocity: Vec2,
    /// Main direction to fly off in; `Vec2::ZERO` scatters in all directions.
    pub direction: Vec2,
}

/// Spawn a spill as pickups of one kind and at most `units_per_pickup` each.
pub(crate) fn spawn_crystal_pickups(
    commands: &mut Commands,
    rng: &mut SimRng,
    pickup_config: &PickupConfig,
    config: &CrystalConfig,
    spill: Spill,
) {
    let chunks = spill.crystals.kinds().flat_map(|(kind, units)| {
        let per_pickup = config.units_per_pickup.max(1);
        (0..units.div_ceil(per_pickup))
            .map(move |index| (kind, (units - index * per_pickup).min(per_pickup)))
    });
    let chunks: Vec<(CrystalKind, u32)> = chunks.collect();
    for (kind, chunk) in chunks {
        let heading = if spill.direction == Vec2::ZERO {
            Vec2::from_angle(rng.random_range(0.0..TAU))
        } else {
            Vec2::from_angle(rng.random_range(-0.6..0.6)).rotate(spill.direction.normalize())
        };
        let jitter = Vec2::from_angle(rng.random_range(0.0..TAU)) * rng.random_range(0.0..0.4);
        let position = spill.origin + jitter;
        let speed = config.spill_speed * rng.random_range(0.5..1.0);
        commands.spawn((
            Name::new("Crystal"),
            Pickup::Crystals { kind, units: chunk },
            pickup_physics(pickup_config),
            Position(position),
            Rotation::IDENTITY,
            Transform::from_translation(position.extend(0.0)),
            LinearVelocity(spill.velocity + heading * speed),
        ));
    }
}

/// Breaking a rock blasts out part of its reserve (`break_release`) and spills what blasting
/// gets out of that, from the crack on the side the killing shot came from. Fragments get the
/// rest in `split_asteroids`.
fn spill_broken_deposits(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    config: Res<CrystalConfig>,
    mut destroyed: MessageReader<Destroyed>,
    asteroids: Query<(&CrystalDeposit, &LinearVelocity), With<Asteroid>>,
) {
    for event in destroyed.read() {
        let Ok((deposit, lin_vel)) = asteroids.get(event.entity) else {
            continue;
        };
        let spilled = whole_units(
            &mut rng,
            deposit.reserve as f32 * config.break_release * config.blasting_efficiency,
        );
        let back = -event.direction.normalize_or(Vec2::X);
        spawn_crystal_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &config,
            Spill {
                crystals: Crystals::of(deposit.kind, spilled),
                origin: event.point + back * (pickup_config.radius + 0.3),
                velocity: lin_vel.0,
                direction: back,
            },
        );
    }
}

/// The units a broken rock's fragments share: what wasn't blasted out.
pub(crate) fn kept_after_break(deposit: &CrystalDeposit, config: &CrystalConfig) -> f32 {
    deposit.reserve as f32 * (1.0 - config.break_release)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Mined dry, a deposit gives the share of its reserve that the efficiency says.
    #[test]
    fn a_deposit_mined_dry_gives_its_efficiencys_share() {
        for (efficiency, reserve, expected) in
            [(0.5, 100, 50), (0.8, 100, 80), (0.8, 7, 6), (1.0, 9, 9)]
        {
            let mut deposit = CrystalDeposit {
                kind: CrystalKind::Rare,
                reserve,
            };
            let mut mined = Crystals::NONE;
            while deposit.reserve > 0 {
                mined.add(deposit.mine_unit(efficiency));
            }
            assert_eq!(
                mined,
                Crystals::of(CrystalKind::Rare, expected),
                "{reserve} at {efficiency}"
            );
        }
    }

    /// Rare and exotic deposits lie far enough out, and every rock holds one kind at most.
    #[test]
    fn rarer_deposits_lie_further_out() {
        let (config, arena) = (CrystalConfig::default(), ArenaConfig::default());
        let mut rng = SimRng::from_seed(5);
        let rocks: Vec<(Vec2, f32)> = (0..60)
            .map(|index| {
                let angle = index as f32 * 0.7;
                (
                    Vec2::from_angle(angle) * (10.0 + index as f32 * 3.0),
                    4.0 + (index % 5) as f32,
                )
            })
            .collect();
        let chosen = choose_deposit_rocks(&mut rng, &rocks, &arena, &config);
        assert_eq!(
            chosen.len(),
            config.common_deposits + config.rare_deposits + config.exotic_deposits
        );
        for (index, kind) in &chosen {
            let depth = arena.distance_to_edge(ArenaPart::Field, rocks[*index].0);
            assert!(depth <= config.max_depth(*kind));
            assert_eq!(chosen.iter().filter(|(other, _)| other == index).count(), 1);
        }
    }
}
