//! Substances: what is mined out of rocks and what machines make of it (`docs/PLAN.md` §6.2),
//! whatever state it is in: minerals, crystals and liquids so far, but not gas, which can't be
//! carried like them ([`crate::gas`]). Unlike materials
//! ([`crate::material`]), which are salvaged piece by piece, they come by the hundred, are drilled
//! and poured into canisters.
//!
//! A few rocks hold a [`SubstanceDeposit`] of one [`DepositKind`], which runs through the whole
//! rock and never runs dry. Its **richness** is how many units a second the rock yields at
//! most, shared by all that drill it ([`crate::drill`]): ships, anywhere on the rock, and
//! mining rigs ([`crate::rig`]). A **motherlode** is a big rock rich enough for several of them.
//!
//! Shooting chips off a rock or breaking it knocks a little out as [`Pickup`]s, and takes the
//! share of its richness that turned to dust with it. Its fragments share the rest by area, so
//! splitting a rock never makes it yield more. Spilled substances lie about in chunks of several
//! units, which ships take into their hold like any other pickup ([`crate::inventory`]).
//!
//! Some rich deposits are [`HiddenVein`]s: the rock looks bare until it is cut open or a
//! prospector finds what is in it ([`crate::survey`]).

use std::f32::consts::TAU;
use std::ops::RangeInclusive;

use avian2d::prelude::*;
use bevy::ecs::query::QueryData;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, ArenaPart};
use crate::asteroid::Asteroid;
use crate::drill::DrillConfig;
use crate::gas::GasPocket;
use crate::health::Destroyed;
use crate::pickup::{Pickup, PickupConfig, spawn_pickup};
use crate::rng::SimRng;
use crate::survey::Finding;
use crate::{SimSet, is_authoritative};

/// The kinds of substance. A unit of each weighs the same, but they differ in worth
/// ([`SubstanceKind::credits`]). Brack, Halcene and Morvane are mined ([`DepositKind`]); the
/// pressed and the fused kind are compact: made by machines out of those, far lighter for their
/// worth. What players call them is only in the client's `ui::substance_name`; the two compact
/// kinds are called after how they are made here, as their names may still change.
///
/// The aliases are what saved profiles called them when they were all crystals.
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
pub enum SubstanceKind {
    /// A mineral: seams of a greyish teal metal.
    #[default]
    #[serde(alias = "Common")]
    Brack,
    /// A crystal: almost white shards, with a hint of amber.
    #[serde(alias = "Rare")]
    Halcene,
    /// A liquid: dark and metallic like a ferrofluid, with a hint of violet.
    #[serde(alias = "Exotic")]
    Morvane,
    /// Brack pressed by a compressing rig ([`crate::rig`]).
    #[serde(alias = "Condensed")]
    Pressed,
    /// Made of Brack and Halcene by a synthesizer ([`crate::synthesizer`]).
    Fused,
}

impl SubstanceKind {
    /// From the most valuable down.
    pub const BY_WORTH: [SubstanceKind; 5] = [
        SubstanceKind::Fused,
        SubstanceKind::Morvane,
        SubstanceKind::Pressed,
        SubstanceKind::Halcene,
        SubstanceKind::Brack,
    ];

    /// Credits a unit sells for at the base station: the one source of its value, which
    /// `kyper_profile::price` follows.
    pub fn credits(self) -> u32 {
        match self {
            SubstanceKind::Brack => 1,
            SubstanceKind::Halcene => 4,
            SubstanceKind::Pressed => 6,
            SubstanceKind::Fused => 16,
            SubstanceKind::Morvane => 12,
        }
    }
}

/// The kinds of substance that run through rocks, one per rock, and so can be mined.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DepositKind {
    Brack,
    Halcene,
    Morvane,
}

impl DepositKind {
    /// From the most valuable down.
    pub const BY_WORTH: [DepositKind; 3] = [
        DepositKind::Morvane,
        DepositKind::Halcene,
        DepositKind::Brack,
    ];

    /// The substances that come out of it.
    pub fn substance(self) -> SubstanceKind {
        match self {
            DepositKind::Brack => SubstanceKind::Brack,
            DepositKind::Halcene => SubstanceKind::Halcene,
            DepositKind::Morvane => SubstanceKind::Morvane,
        }
    }

    /// Credits a unit out of it sells for.
    pub fn credits(self) -> u32 {
        self.substance().credits()
    }
}

/// Substance units by kind: what a hold, canister, transport, nest or haul holds.
#[derive(Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Substances {
    #[serde(alias = "common")]
    brack: u32,
    #[serde(alias = "rare")]
    halcene: u32,
    #[serde(alias = "exotic")]
    morvane: u32,
    #[serde(alias = "condensed")]
    pressed: u32,
    fused: u32,
}

impl Substances {
    pub const NONE: Substances = Substances {
        brack: 0,
        halcene: 0,
        morvane: 0,
        pressed: 0,
        fused: 0,
    };

    /// `units` of `kind`.
    pub fn of(kind: SubstanceKind, units: u32) -> Self {
        let mut substances = Self::NONE;
        *substances.units_mut(kind) = units;
        substances
    }

    /// Units of `kind`.
    pub fn units_of(&self, kind: SubstanceKind) -> u32 {
        match kind {
            SubstanceKind::Brack => self.brack,
            SubstanceKind::Halcene => self.halcene,
            SubstanceKind::Morvane => self.morvane,
            SubstanceKind::Pressed => self.pressed,
            SubstanceKind::Fused => self.fused,
        }
    }

    fn units_mut(&mut self, kind: SubstanceKind) -> &mut u32 {
        match kind {
            SubstanceKind::Brack => &mut self.brack,
            SubstanceKind::Halcene => &mut self.halcene,
            SubstanceKind::Morvane => &mut self.morvane,
            SubstanceKind::Pressed => &mut self.pressed,
            SubstanceKind::Fused => &mut self.fused,
        }
    }

    /// Units of every kind together.
    pub fn units(&self) -> u32 {
        SubstanceKind::BY_WORTH
            .into_iter()
            .map(|kind| self.units_of(kind))
            .sum()
    }

    pub fn is_empty(&self) -> bool {
        self.units() == 0
    }

    /// Credits they sell for.
    pub fn credits(&self) -> u32 {
        SubstanceKind::BY_WORTH
            .into_iter()
            .map(|kind| self.units_of(kind) * kind.credits())
            .sum()
    }

    /// The kinds it has, most valuable first, with their units.
    pub fn kinds(&self) -> impl Iterator<Item = (SubstanceKind, u32)> + '_ {
        SubstanceKind::BY_WORTH
            .into_iter()
            .map(|kind| (kind, self.units_of(kind)))
            .filter(|(_, units)| *units > 0)
    }

    /// The most valuable kind it has.
    pub fn best_kind(&self) -> Option<SubstanceKind> {
        self.kinds().next().map(|(kind, _)| kind)
    }

    pub fn add(&mut self, other: Substances) {
        for kind in SubstanceKind::BY_WORTH {
            *self.units_mut(kind) += other.units_of(kind);
        }
    }

    /// Takes out up to `units` of `kind`; returns them.
    pub fn take_of(&mut self, kind: SubstanceKind, units: u32) -> Substances {
        let count = self.units_mut(kind);
        let taken = units.min(*count);
        *count -= taken;
        Substances::of(kind, taken)
    }

    /// Takes out up to `units`, the most valuable first; returns them.
    pub fn take(&mut self, units: u32) -> Substances {
        let mut taken = Substances::NONE;
        let mut left = units;
        for kind in SubstanceKind::BY_WORTH {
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
pub struct SubstanceConfig {
    /// Rocks with a deposit of each kind in a match, the rarer ones further out.
    pub brack_deposits: usize,
    pub halcene_deposits: usize,
    pub morvane_deposits: usize,
    /// Only rocks within this far (m) of the asteroid field's edge hold rare and exotic
    /// substances.
    pub halcene_max_depth: f32,
    pub morvane_max_depth: f32,
    /// Hidden veins of each kind in a match, on top of the other deposits, as far out as those.
    pub halcene_hidden_veins: usize,
    pub morvane_hidden_veins: usize,
    /// Rocks smaller than this radius (m) hold no deposit: they break too easily.
    pub min_deposit_radius: f32,
    /// Motherlodes in a match, on top of the other deposits, both inclusive.
    pub motherlodes: RangeInclusive<usize>,
    pub motherlode_kind: DepositKind,
    /// How big they are (m), both inclusive.
    pub motherlode_radius: RangeInclusive<f32>,
    /// How rich deposits are, both inclusive: how many ships' drills
    /// ([`DrillConfig::rate`]) a rock keeps busy. The rarer the kind, the fewer units a
    /// second that is.
    pub drills_fed: RangeInclusive<f32>,
    pub drills_fed_by_motherlode: RangeInclusive<f32>,
    pub drills_fed_by_hidden_vein: RangeInclusive<f32>,
    /// A rock that keeps this many ships' drills busy counts as a motherlode: three rigs and a
    /// bit, so one that lost a chip still does.
    pub motherlode_from: f32,
    /// Share of a rock's richness that shots and explosions blast out when it breaks; the
    /// rest is shared between the fragments by area.
    pub break_release: f32,
    /// Richness blasted out, by a break or in a chip that turns to dust, spills as much as it
    /// would have yielded in this long (s). So a rock blasted to dust gives that much at most.
    /// Less than it takes to blast one, so drilling gets more in the same time.
    pub blasted_secs: f32,
    /// Speed (m/s) at which spilled substances fly off.
    pub spill_speed: f32,
    /// Units in a chunk of spilled substances, both inclusive. What a shot knocks off a rock is a
    /// chunk like that or nothing.
    pub chunk_units: RangeInclusive<u32>,
    /// A bigger spill has bigger chunks: it comes in about this many at most, of each kind.
    pub chunks_per_spill: u32,
}

impl Default for SubstanceConfig {
    fn default() -> Self {
        Self {
            brack_deposits: 6,
            halcene_deposits: 3,
            morvane_deposits: 2,
            halcene_hidden_veins: 2,
            morvane_hidden_veins: 2,
            // 88 % and 64 % of the default field's area.
            halcene_max_depth: 130.0,
            morvane_max_depth: 80.0,
            min_deposit_radius: 4.0,
            motherlodes: 1..=2,
            motherlode_kind: DepositKind::Halcene,
            // The biggest rocks there are.
            motherlode_radius: 10.5..=12.0,
            drills_fed: 0.6..=1.2,
            drills_fed_by_motherlode: 2.0..=2.4,
            // Richer than what shows, short of a motherlode.
            drills_fed_by_hidden_vein: 1.2..=1.5,
            motherlode_from: 1.6,
            break_release: 0.15,
            blasted_secs: 2.5,
            spill_speed: 3.0,
            chunk_units: 2..=6,
            chunks_per_spill: 8,
        }
    }
}

impl SubstanceConfig {
    /// How many rocks get a deposit of `kind`.
    pub fn deposits(&self, kind: DepositKind) -> usize {
        match kind {
            DepositKind::Brack => self.brack_deposits,
            DepositKind::Halcene => self.halcene_deposits,
            DepositKind::Morvane => self.morvane_deposits,
        }
    }

    /// How many rocks hide a vein of `kind`.
    pub fn hidden_veins(&self, kind: DepositKind) -> usize {
        match kind {
            DepositKind::Brack => 0,
            DepositKind::Halcene => self.halcene_hidden_veins,
            DepositKind::Morvane => self.morvane_hidden_veins,
        }
    }

    /// How far (m) from the asteroid field's edge a rock may lie at most to hold `kind`.
    pub fn max_depth(&self, kind: DepositKind) -> f32 {
        match kind {
            DepositKind::Brack => f32::INFINITY,
            DepositKind::Halcene => self.halcene_max_depth,
            DepositKind::Morvane => self.morvane_max_depth,
        }
    }

    /// Whether `deposit` is a motherlode's.
    pub fn is_motherlode(&self, deposit: &SubstanceDeposit, drill_config: &DrillConfig) -> bool {
        deposit.drills_fed(drill_config) >= self.motherlode_from
    }
}

/// The substances that run through a rock.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct SubstanceDeposit {
    pub kind: DepositKind,
    /// The most units a second the rock yields, to all that drill it together.
    pub richness: f32,
}

impl SubstanceDeposit {
    /// A deposit of `kind` that keeps `drills` ships' drills busy.
    pub fn feeding(kind: DepositKind, drills: f32, drill_config: &DrillConfig) -> Self {
        Self {
            kind,
            richness: drills * drill_config.rate(kind),
        }
    }

    /// How many ships' drills it keeps busy: its richness, whatever its kind.
    pub fn drills_fed(&self, drill_config: &DrillConfig) -> f32 {
        self.richness / drill_config.rate(self.kind).max(1e-6)
    }

    /// The units a second that go to a drill which could take `rate`, if all on the rock could
    /// take `total_rate`, its own included. If that is more than the rock yields, each gets its share.
    pub fn yield_to(&self, rate: f32, total_rate: f32) -> f32 {
        rate * (self.richness / total_rate.max(1e-6)).min(1.0)
    }

    /// Splits off the `share` (0..1) of the richness that a piece of the rock takes along.
    pub(crate) fn split_off(&mut self, share: f32) -> SubstanceDeposit {
        let piece = self.piece(share.clamp(0.0, 1.0));
        self.richness -= piece.richness;
        piece
    }

    /// The deposit of a piece with `share` (0..1) of the richness.
    pub(crate) fn piece(&self, share: f32) -> SubstanceDeposit {
        SubstanceDeposit {
            kind: self.kind,
            richness: self.richness * share,
        }
    }

    /// The substances that spill as this much of a rock is blasted to dust: whole chunks of a
    /// random size, their number rounded with `rng` so that the units are exact on average. So
    /// most shots knock nothing off, and now and then one a chunk worth taking.
    pub(crate) fn blasted(&self, rng: &mut SimRng, config: &SubstanceConfig) -> Substances {
        let chunk = rng.random_range(config.chunk_units.clone()).max(1);
        let chunks = whole_number(rng, self.richness * config.blasted_secs / chunk as f32);
        Substances::of(self.kind.substance(), chunks * chunk)
    }

    /// What of a broken rock's deposit is blasted out, and what its fragments share by area.
    pub(crate) fn broken(&self, config: &SubstanceConfig) -> BrokenDeposit {
        BrokenDeposit {
            blasted: self.piece(config.break_release),
            kept: self.piece(1.0 - config.break_release),
        }
    }
}

/// A deposit in a rock that looks bare. Only the authority knows of it: it is never sent to
/// clients, and nothing that shows tells such a rock from a bare one. It becomes an ordinary
/// [`SubstanceDeposit`], for everyone to see, once the rock is cut open: it breaks, loses a piece
/// big enough to fly off as a rock, or a drill bites into it ([`crate::drill`]). Gun chips only
/// scratch it.
///
/// Until then a ship only knows of it from its own prospectors ([`crate::survey::Survey`]).
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq)]
#[reflect(Component)]
pub struct HiddenVein(pub SubstanceDeposit);

impl HiddenVein {
    /// Lays the vein in `rock` bare.
    pub(crate) fn open(self, rock: &mut EntityCommands) {
        rock.remove::<HiddenVein>().insert(self.0);
    }
}

/// What is in a rock, whether it shows or not. Only the authority sees hidden veins and gas.
#[derive(QueryData)]
pub(crate) struct RockContents {
    deposit: Option<&'static SubstanceDeposit>,
    vein: Option<&'static HiddenVein>,
    gas: Option<&'static GasPocket>,
}

impl RockContentsItem<'_, '_> {
    pub fn deposit(&self) -> Option<&SubstanceDeposit> {
        self.deposit.or(self.vein.map(|vein| &vein.0))
    }

    /// What a ship that takes a close look finds.
    pub fn finding(&self) -> Option<Finding> {
        let substances = self.deposit().copied().map(Finding::Substances);
        substances.or_else(|| self.gas.copied().map(Finding::Gas))
    }
}

pub(crate) struct BrokenDeposit {
    pub blasted: SubstanceDeposit,
    pub kept: SubstanceDeposit,
}

/// Rounds `amount` to a whole number, up with the probability of its fraction: small shares
/// come to nothing most of the time, but on average every share is exact.
fn whole_number(rng: &mut SimRng, amount: f32) -> u32 {
    let amount = amount.max(0.0);
    amount.floor() as u32 + u32::from(rng.random_range(0.0..1.0f32) < amount.fract())
}

/// Picks the rocks that hold deposits among `rocks` (position and radius, in spawn order):
/// for each kind, rarest first, `count_of` random ones far enough out, big enough and not
/// `taken`. Returns the index of each chosen rock and its kind.
pub(crate) fn choose_deposit_rocks(
    rng: &mut SimRng,
    rocks: &[(Vec2, f32)],
    arena: &ArenaConfig,
    config: &SubstanceConfig,
    taken: &[usize],
    count_of: impl Fn(DepositKind) -> usize,
) -> Vec<(usize, DepositKind)> {
    let mut chosen: Vec<(usize, DepositKind)> = Vec::new();
    for kind in DepositKind::BY_WORTH {
        let max_depth = config.max_depth(kind);
        let mut candidates: Vec<usize> = (0..rocks.len())
            .filter(|&index| {
                let (position, radius) = rocks[index];
                radius >= config.min_deposit_radius
                    && arena.distance_to_edge(ArenaPart::Field, position) <= max_depth
                    && !taken.contains(&index)
                    && chosen.iter().all(|(other, _)| *other != index)
            })
            .collect();
        for _ in 0..count_of(kind) {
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
    app.register_type::<SubstanceConfig>()
        .register_type::<SubstanceDeposit>()
        .register_type::<HiddenVein>()
        .init_resource::<SubstanceConfig>()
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

/// Substances released at one spot.
pub(crate) struct Spill {
    pub substances: Substances,
    pub origin: Vec2,
    /// Velocity of the source (rock surface, ship, canister).
    pub velocity: Vec2,
    /// Main direction to fly off in; `Vec2::ZERO` scatters in all directions.
    pub direction: Vec2,
}

/// Splits `units` of one kind into chunks of random sizes ([`SubstanceConfig::chunk_units`], and
/// more in a big spill), the last one of what is left.
fn chunks_of(rng: &mut SimRng, units: u32, config: &SubstanceConfig) -> Vec<u32> {
    let (smallest, biggest) = config.chunk_units.clone().into_inner();
    let mean_units = (smallest + biggest) as f32 / 2.0;
    let scale = (units as f32 / (mean_units * config.chunks_per_spill as f32)).max(1.0);
    let scaled = |units: u32| ((units as f32 * scale).round() as u32).max(1);
    let (smallest, biggest) = (scaled(smallest), scaled(biggest));
    let mut left = units;
    let mut chunks = Vec::new();
    while left > biggest {
        let chunk = rng.random_range(smallest..=biggest);
        chunks.push(chunk);
        left -= chunk;
    }
    chunks.extend((left > 0).then_some(left));
    chunks
}

/// Spawns a spill as pickups, each a chunk of one kind.
pub(crate) fn spawn_substance_pickups(
    commands: &mut Commands,
    rng: &mut SimRng,
    pickup_config: &PickupConfig,
    config: &SubstanceConfig,
    spill: Spill,
) {
    let mut chunks: Vec<Pickup> = Vec::new();
    for (kind, units) in spill.substances.kinds() {
        let sizes = chunks_of(rng, units, config).into_iter();
        chunks.extend(sizes.map(|units| Pickup::Substances { kind, units }));
    }
    for chunk in chunks {
        let heading = if spill.direction == Vec2::ZERO {
            Vec2::from_angle(rng.random_range(0.0..TAU))
        } else {
            Vec2::from_angle(rng.random_range(-0.6..0.6)).rotate(spill.direction.normalize())
        };
        let jitter = Vec2::from_angle(rng.random_range(0.0..TAU)) * rng.random_range(0.0..0.4);
        let position = spill.origin + jitter;
        let speed = config.spill_speed * rng.random_range(0.5..1.0);
        let velocity = spill.velocity + heading * speed;
        spawn_pickup(commands, pickup_config, chunk, position, velocity);
    }
}

/// Breaking a rock blasts out part of its richness (`break_release`), which spills from the crack on the side the killing shot came from. Fragments get the
/// rest in `split_asteroids`.
fn spill_broken_deposits(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    config: Res<SubstanceConfig>,
    mut destroyed: MessageReader<Destroyed>,
    asteroids: Query<(RockContents, &LinearVelocity), With<Asteroid>>,
) {
    for event in destroyed.read() {
        let Ok((contents, lin_vel)) = asteroids.get(event.entity) else {
            continue;
        };
        let Some(deposit) = contents.deposit() else {
            continue;
        };
        let substances = deposit.broken(&config).blasted.blasted(&mut rng, &config);
        let back = -event.direction.normalize_or(Vec2::X);
        spawn_substance_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &config,
            Spill {
                substances,
                origin: event.point + back * (pickup_config.radius + 0.3),
                velocity: lin_vel.0,
                direction: back,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Whatever counts substances does so by [`SubstanceKind::BY_WORTH`]: all kinds are in it, the
    /// most valuable first, and none is lost on the way from one store to another.
    #[test]
    fn every_kind_is_counted() {
        assert!(SubstanceKind::BY_WORTH.is_sorted_by_key(|kind| std::cmp::Reverse(kind.credits())));
        let mut substances = Substances::NONE;
        for (index, kind) in SubstanceKind::BY_WORTH.into_iter().enumerate() {
            substances.add(Substances::of(kind, index as u32 + 1));
        }
        assert_eq!(substances.units(), 15);
        assert_eq!(substances.credits(), 16 + 2 * 12 + 3 * 6 + 4 * 4 + 5);
        assert_eq!(substances.kinds().count(), 5);

        let taken = substances.take(4);
        let kinds: Vec<_> = taken.kinds().collect();
        assert_eq!(
            kinds,
            [
                (SubstanceKind::Fused, 1),
                (SubstanceKind::Morvane, 2),
                (SubstanceKind::Pressed, 1)
            ]
        );
        assert_eq!(substances.units(), 11);
    }

    /// A spill comes in a few chunks of different sizes, however big it is, and loses nothing.
    #[test]
    fn a_spill_comes_in_a_few_chunks_of_different_sizes() {
        let config = SubstanceConfig::default();
        let mut rng = SimRng::from_seed(3);
        for units in [0, 1, 6, 20, 34, 80, 204] {
            let chunks = chunks_of(&mut rng, units, &config);
            assert_eq!(chunks.iter().sum::<u32>(), units);
            assert!(chunks.len() <= 15, "{units}: {chunks:?}");
            if units >= 20 {
                assert!(chunks.len() >= 4, "{units}: {chunks:?}");
                assert!(chunks.iter().any(|chunk| *chunk != chunks[0]), "{chunks:?}");
            } else {
                assert!(chunks.len() <= 1, "{units}: {chunks:?}");
            }
        }
    }

    /// What is blasted out comes in chunks, and as much of it as if it came unit by unit.
    #[test]
    fn blasted_substances_come_in_chunks_and_are_exact_on_average() {
        let config = SubstanceConfig::default();
        let mut rng = SimRng::from_seed(3);
        for per_blast in [0.05, 0.4, 2.5] {
            let deposit = SubstanceDeposit {
                kind: DepositKind::Brack,
                richness: per_blast / config.blasted_secs,
            };
            let blasts = 40_000;
            let mut total = 0;
            for _ in 0..blasts {
                let units = deposit.blasted(&mut rng, &config).units();
                assert!(units == 0 || units >= *config.chunk_units.start());
                total += units;
            }
            let average = total as f32 / blasts as f32;
            assert!(
                (average / per_blast - 1.0).abs() < 0.1,
                "{average} units instead of {per_blast}"
            );
        }
    }

    /// Drills on a rock get what they can take while it yields enough, and share it when it
    /// doesn't.
    #[test]
    fn drills_share_what_a_rock_yields() {
        let deposit = SubstanceDeposit {
            kind: DepositKind::Brack,
            richness: 1.0,
        };
        for (rates, expected) in [
            (vec![0.5], vec![0.5]),
            (vec![0.5, 0.5], vec![0.5, 0.5]),
            (vec![1.5, 0.5], vec![0.75, 0.25]),
            (vec![0.5; 4], vec![0.25; 4]),
        ] {
            let total = rates.iter().sum();
            let yields: Vec<f32> = rates
                .iter()
                .map(|&rate| deposit.yield_to(rate, total))
                .collect();
            assert_eq!(yields, expected, "{rates:?}");
        }
    }

    /// Rare and exotic deposits lie far enough out, and every rock holds one kind at most.
    #[test]
    fn rarer_deposits_lie_further_out() {
        let (config, arena) = (SubstanceConfig::default(), ArenaConfig::default());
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
        let chosen = choose_deposit_rocks(&mut rng, &rocks, &arena, &config, &[3], |kind| {
            config.deposits(kind)
        });
        assert_eq!(
            chosen.len(),
            config.brack_deposits + config.halcene_deposits + config.morvane_deposits
        );
        for (index, kind) in &chosen {
            assert_ne!(*index, 3, "taken");
            let depth = arena.distance_to_edge(ArenaPart::Field, rocks[*index].0);
            assert!(depth <= config.max_depth(*kind));
            assert_eq!(chosen.iter().filter(|(other, _)| other == index).count(), 1);
        }
    }
}
