//! What damage does to a ship's parts (`docs/PLAN.md` §3.3). Past the shield, a hit lands on
//! the part it strikes ([`damage_parts`]):
//!
//! - The **main parts** (bow, core, frames, cargo pods, stern) share one sum, the ship's
//!   [`Health`]: once it is used up, the ship is destroyed, wherever the hits landed.
//! - **Engines and jets** absorb hits themselves until they break. The rest of the hit that
//!   breaks one, and every later hit on it, goes on to the main parts, so nothing soaks up
//!   damage for free.
//! - **Cargo pods** are both: a hit damages the pod and counts towards the ship's end.
//!
//! A damaged part gives less thrust, turning or room, and a broken one none
//! ([`ShipStats::output`]). What no longer fits the hold spills out. Repair kits mend what
//! is damaged ([`mend_parts`]), never what is broken.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Deserializer, Serialize, de::Error};

use crate::fitting::Module;
use crate::geometry::convex_distance;
use crate::health::{Damage, Health, HitArea};
use crate::hold::{Hold, HoldConfig};
use crate::ionization::{Ionization, IonizationConfig};
use crate::loadout::Gear;
use crate::pickup::{Pickup, PickupConfig, spawn_pickup};
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive};
use crate::ship_stats::{Durability, ModuleConfig, ShipOutput, ShipStats};
use crate::substance::{Spill, SubstanceConfig, spawn_substance_pickups};
use crate::{SimSet, is_authoritative};

/// The condition of each part of a ship that can break, in the order of
/// [`ShipStats::breakable_parts`]. A part whose health is gone is broken for good.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct PartConditions(Vec<Health>);

impl PartConditions {
    /// Every part whole.
    pub fn whole(stats: &ShipStats) -> Self {
        let parts = stats.breakable_parts.iter();
        Self(parts.map(|part| Health::new(part.strength)).collect())
    }

    /// Every part as it was before the match.
    pub fn of_fitted(stats: &ShipStats, fitted: &FittedConditions) -> Self {
        let mut conditions = Self::whole(stats);
        for (part, condition) in conditions.0.iter_mut().enumerate() {
            condition.current = condition.max * f32::from(fitted.get(part).percent()) / 100.0;
        }
        conditions
    }

    pub fn get(&self, part: usize) -> Option<&Health> {
        self.0.get(part)
    }

    pub fn iter(&self) -> impl Iterator<Item = &Health> {
        self.0.iter()
    }

    /// The damaged parts that aren't broken, which a repair kit helps.
    pub fn mendable(&self) -> impl Iterator<Item = &Health> {
        self.iter()
            .filter(|condition| !condition.is_gone() && condition.damage() > 0.0)
    }

    /// Every part takes `factor` times the damage before it breaks; a new ship's, for ships
    /// tougher or weaker than others.
    pub fn scale(&mut self, factor: f32) {
        for condition in &mut self.0 {
            *condition = Health {
                current: condition.current * factor,
                max: condition.max * factor,
            };
        }
    }

    pub fn restore_all(&mut self) {
        for condition in &mut self.0 {
            condition.current = condition.max;
        }
    }

    /// Leaves the parts at `shares` of their strength, in order; those without one as they
    /// are. For tests and debugging.
    pub fn set_shares(&mut self, shares: &[f32]) {
        for (condition, share) in self.0.iter_mut().zip(shares) {
            condition.current = condition.max * share;
        }
    }

    /// Damages `part`.
    fn damage(&mut self, part: usize, amount: f32) -> PartHit {
        let Some(condition) = self.0.get_mut(part).filter(|part| !part.is_gone()) else {
            return PartHit {
                broke: false,
                left_over: amount,
            };
        };
        let left_over = (amount - condition.current).max(0.0);
        condition.current = (condition.current - amount).max(0.0);
        PartHit {
            broke: condition.is_gone(),
            left_over,
        }
    }
}

/// What is left of a part that can break, in percent (1 to 100): its condition between
/// matches, which loadouts, hauls and stashes keep. In a match a part has a [`Health`]
/// ([`PartConditions`]). Whole percents, so that damaged parts can be counted and priced
/// exactly.
#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct ConditionPercent(#[serde(deserialize_with = "deserialize_percent")] u8);

/// Rejects a percent no part can have: it may come from another player or an edited file.
fn deserialize_percent<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u8, D::Error> {
    let percent = u8::deserialize(deserializer)?;
    if !(1..=100).contains(&percent) {
        return Err(D::Error::custom(format!(
            "a part's condition is 1 to 100 percent, not {percent}"
        )));
    }
    Ok(percent)
}

impl ConditionPercent {
    pub const WHOLE: Self = Self(100);

    /// `percent`, or the nearest one a part that isn't broken can have.
    pub fn new(percent: u8) -> Self {
        Self(percent.clamp(1, 100))
    }

    /// `None` if the part is broken.
    pub fn of(condition: &Health) -> Option<Self> {
        let percent = (condition.fraction() * 100.0).round() as u8;
        (!condition.is_gone()).then(|| Self::new(percent))
    }

    pub fn percent(self) -> u8 {
        self.0
    }

    pub fn is_whole(self) -> bool {
        self == Self::WHOLE
    }
}

/// A part that needs repair. It is a thing of its own, not a [`Module`], which is whole, so
/// that nothing takes one for the other.
#[derive(
    Reflect, Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize,
)]
pub struct DamagedPart {
    pub module: Module,
    /// Less than whole ([`Thing::of_module`](crate::hold::Thing::of_module)).
    pub condition: ConditionPercent,
}

/// The condition of each part that can break of a ship before its match, in the order of
/// [`Spine::breakable_modules`](crate::fitting::Spine::breakable_modules). Parts beyond the
/// list are whole, and it never ends on a whole one, so equal ships have equal lists.
#[derive(Reflect, Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FittedConditions(Vec<ConditionPercent>);

impl FittedConditions {
    pub fn new(conditions: impl IntoIterator<Item = ConditionPercent>) -> Self {
        let mut conditions: Vec<_> = conditions.into_iter().collect();
        while conditions.last().is_some_and(|last| last.is_whole()) {
            conditions.pop();
        }
        Self(conditions)
    }

    pub fn get(&self, part: usize) -> ConditionPercent {
        self.0.get(part).copied().unwrap_or(ConditionPercent::WHOLE)
    }
}

/// What became of damage to one part.
struct PartHit {
    /// Whether it broke the part just now.
    broke: bool,
    /// What the part didn't absorb.
    left_over: f32,
}

/// A hit on a ship, in the ship's frame.
pub(crate) struct ShipHit {
    pub ship: Entity,
    amount: f32,
    point: Vec2,
    direction: Vec2,
    area: HitArea,
}

impl ShipHit {
    pub fn new(hit: &Damage, position: &Position, rotation: &Rotation) -> Self {
        let to_ship = rotation.inverse();
        Self {
            ship: hit.target,
            amount: hit.past_shield(),
            point: to_ship * (hit.point - position.0),
            direction: to_ship * hit.direction,
            area: match hit.area {
                HitArea::Point => HitArea::Point,
                HitArea::Blast { centre, radius } => HitArea::Blast {
                    centre: to_ship * (centre - position.0),
                    radius,
                },
            },
        }
    }
}

/// What a hit strikes, by what comes of it. Parts by their index in
/// [`ShipStats::breakable_parts`].
#[derive(Debug, Clone, Copy, PartialEq)]
enum Struck {
    Main,
    Breakable(usize),
    MainBreakable(usize),
}

/// Lands `hit` on the part it strikes, or shares it among all parts a blast reaches, the
/// nearer ones taking more. Returns the parts it broke.
pub(crate) fn damage_parts(
    hit: &ShipHit,
    stats: &ShipStats,
    config: &ModuleConfig,
    conditions: &mut PartConditions,
    main: &mut Health,
) -> Vec<usize> {
    let shares = match hit.area {
        HitArea::Point => vec![(struck_at(stats, config, hit.point, hit.direction), 1.0)],
        HitArea::Blast { centre, radius } => {
            let reached = parts_in_reach(stats, config, centre, radius);
            if reached.is_empty() {
                vec![(struck_at(stats, config, hit.point, hit.direction), 1.0)]
            } else {
                reached
            }
        }
    };
    let mut broken = Vec::new();
    for (struck, share) in shares {
        let amount = hit.amount * share;
        let (part, to_main) = match struck {
            Struck::Main => (None, amount),
            Struck::Breakable(part) => {
                let part_hit = conditions.damage(part, amount);
                (part_hit.broke.then_some(part), part_hit.left_over)
            }
            Struck::MainBreakable(part) => (
                conditions.damage(part, amount).broke.then_some(part),
                amount,
            ),
        };
        main.current -= to_main;
        broken.extend(part);
    }
    broken
}

/// What sits at module `index` of `stats`.
fn struck_module(stats: &ShipStats, config: &ModuleConfig, index: usize) -> Struck {
    let placed = &stats.modules[index];
    let part = || stats.breakable_part_at(placed.module, placed.centre);
    match config.spec(placed.module).durability {
        Durability::Main { .. } => Struck::Main,
        Durability::Breakable { .. } => part().map_or(Struck::Main, Struck::Breakable),
        Durability::MainBreakable { .. } => part().map_or(Struck::Main, Struck::MainBreakable),
    }
}

/// The jets on module `index`, if it carries any: the bow's and the stern's.
fn jets_on(stats: &ShipStats, index: usize) -> Option<usize> {
    let host = &stats.modules[index];
    if !matches!(host.module, Module::Bow(_) | Module::Stern) {
        return None;
    }
    stats
        .breakable_parts
        .iter()
        .position(|part| matches!(part.module, Module::Jets(_)) && part.centre == host.centre)
}

/// What a hit at `point` flying along `direction` strikes (ship-local): the module there, an
/// engine also on its wing. The jets cover the flanks of the bow and the stern, so only hits
/// on the nose and on the stern's back get past them.
fn struck_at(stats: &ShipStats, config: &ModuleConfig, point: Vec2, direction: Vec2) -> Struck {
    /// Hit points lie on the outline, which neighbours share: look this far (m) further in.
    const INTO_PART: f32 = 0.05;
    let inside = point + direction.normalize_or_zero() * INTO_PART;
    let modules = stats
        .modules
        .iter()
        .enumerate()
        .map(|(index, placed)| (index, convex_distance(&placed.outline(config), inside)));
    let wings = stats.engine_wings.iter().filter_map(|wing| {
        let engine = stats
            .modules
            .iter()
            .position(|placed| placed.centre == wing.tip)?;
        Some((engine, convex_distance(&wing.outline(), inside)))
    });
    let Some((index, _)) = modules.chain(wings).min_by(|a, b| a.1.total_cmp(&b.1)) else {
        return Struck::Main;
    };
    let placed = &stats.modules[index];
    let on_flank = (point.y - placed.centre.y).abs() < placed.size.y / 2.0 - INTO_PART;
    match jets_on(stats, index) {
        Some(jets) if on_flank => Struck::Breakable(jets),
        Some(_) | None => struck_module(stats, config, index),
    }
}

/// The parts a blast of `radius` round `centre` (ship-local) reaches, each with its share of
/// the damage: they add up to 1.
fn parts_in_reach(
    stats: &ShipStats,
    config: &ModuleConfig,
    centre: Vec2,
    radius: f32,
) -> Vec<(Struck, f32)> {
    let mut reached: Vec<(Struck, f32)> = (0..stats.modules.len())
        .flat_map(|index| {
            let weight = 1.0 - stats.modules[index].centre.distance(centre) / radius.max(1e-3);
            let jets = jets_on(stats, index).map(Struck::Breakable);
            [Some(struck_module(stats, config, index)), jets]
                .into_iter()
                .flatten()
                .map(move |struck| (struck, weight))
        })
        .filter(|(_, weight)| *weight > 0.0)
        .collect();
    let sum: f32 = reached.iter().map(|(_, weight)| weight).sum();
    for (_, weight) in &mut reached {
        *weight /= sum;
    }
    reached
}

/// Takes `amount` of damage off the ship: off its main parts and its damaged parts, each in
/// proportion to its damage. Broken parts stay broken.
pub(crate) fn mend_parts(amount: f32, main: &mut Health, conditions: &mut PartConditions) {
    let damage = main.damage() + conditions.mendable().map(Health::damage).sum::<f32>();
    if damage <= 0.0 {
        return;
    }
    let share = (amount / damage).min(1.0);
    let parts = conditions.0.iter_mut().filter(|part| !part.is_gone());
    for health in std::iter::once(main).chain(parts) {
        health.current += health.damage() * share;
    }
}

/// What no longer fits a ship's hold after a hit on a cargo pod.
#[derive(Message, Clone, Debug)]
pub(crate) struct HoldSpilled {
    ship: Entity,
    gear: Gear,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<PartConditions>()
        .register_type::<ShipOutput>()
        .add_message::<HoldSpilled>()
        .add_systems(
            FixedUpdate,
            (follow_part_conditions, spill_holds.run_if(is_authoritative))
                .chain()
                .in_set(SimSet::Control)
                .after(crate::ship::rebuild_ships)
                .before(crate::clamp::press_clamps),
        );
}

/// A ship gives what its parts can in the condition they are in, its engines less while an ion
/// shot slows them, and its hold takes as much.
/// Set every tick, so a rollback that restores the conditions restores the output with them.
pub(crate) fn follow_part_conditions(
    config: Res<ModuleConfig>,
    hold_config: Res<HoldConfig>,
    ionization_config: Res<IonizationConfig>,
    mut ships: Query<
        (
            Entity,
            &ShipStats,
            &PartConditions,
            &Ionization,
            &mut ShipOutput,
            Option<&mut Hold>,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
    mut spilled: MessageWriter<HoldSpilled>,
) {
    for (ship, stats, conditions, ionization, mut output, hold) in &mut ships {
        let thrust_share = ionization.thrust_share(&ionization_config);
        output.set_if_neq(
            stats
                .output(conditions, &config)
                .with_thrust_scaled(thrust_share),
        );
        let Some(mut hold) = hold else {
            continue;
        };
        let capacity = output.hold_capacity_grams;
        let shrank = capacity < hold.capacity_grams();
        if capacity != hold.capacity_grams() {
            hold.set_capacity(capacity);
        }
        if shrank {
            let gear = hold.take_overflow(&hold_config);
            if !gear.is_empty() {
                spilled.write(HoldSpilled { ship, gear });
            }
        }
    }
}

fn spill_holds(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    substance_config: Res<SubstanceConfig>,
    mut spilled: MessageReader<HoldSpilled>,
    ships: Query<(&Position, &LinearVelocity)>,
) {
    for spill in spilled.read() {
        let Ok((position, velocity)) = ships.get(spill.ship) else {
            continue;
        };
        // Substances scatter in chunks, everything else comes out one by one.
        let mut gear = spill.gear.clone();
        let substances = std::mem::take(&mut gear.substances);
        for thing in gear.things() {
            let heading = Vec2::from_angle(rng.random_range(0.0..TAU));
            let motion = velocity.0 + heading * pickup_config.drop_speed;
            let pickup = Pickup::from(thing);
            spawn_pickup(
                &mut commands,
                &pickup_config,
                pickup,
                position.0 + heading,
                motion,
            );
        }
        spawn_substance_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &substance_config,
            Spill {
                substances,
                origin: position.0,
                velocity: velocity.0,
                direction: Vec2::ZERO,
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fitting::StockFitting;

    #[test]
    fn a_condition_out_of_range_does_not_deserialize() {
        for percent in [1, 40, 100] {
            let bytes = postcard::to_allocvec(&ConditionPercent::new(percent)).unwrap();
            assert_eq!(bytes, [percent]);
            let read: ConditionPercent = postcard::from_bytes(&bytes).unwrap();
            assert_eq!(read.percent(), percent);
        }
        for percent in [0, 101, 255] {
            assert!(postcard::from_bytes::<ConditionPercent>(&[percent]).is_err());
        }
    }

    /// A stock ship and its parts, to land hits on.
    struct Target {
        stats: ShipStats,
        config: ModuleConfig,
        conditions: PartConditions,
        main: Health,
    }

    impl Target {
        fn new(stock: StockFitting) -> Self {
            let config = ModuleConfig::default();
            let stats = ShipStats::new(&stock.fitting(), &config);
            Self {
                conditions: PartConditions::whole(&stats),
                main: Health::new(stats.main_strength),
                stats,
                config,
            }
        }

        fn hit(&mut self, amount: f32, point: Vec2, direction: Vec2, area: HitArea) {
            let hit = ShipHit {
                ship: Entity::PLACEHOLDER,
                amount,
                point,
                direction,
                area,
            };
            damage_parts(
                &hit,
                &self.stats,
                &self.config,
                &mut self.conditions,
                &mut self.main,
            );
        }

        /// Damage to the main parts, and to the parts `wanted` picks.
        fn damage(&self, wanted: impl Fn(Module) -> bool) -> (f32, f32) {
            let parts = self
                .stats
                .breakable_parts
                .iter()
                .zip(self.conditions.iter());
            let parts = parts
                .filter(|(part, _)| wanted(part.module))
                .map(|(_, condition)| condition.damage())
                .sum();
            (self.main.damage(), parts)
        }
    }

    fn is_engine(module: Module) -> bool {
        matches!(module, Module::Engine(_))
    }

    #[test]
    fn hits_land_on_the_part_they_strike() {
        let bounds = Target::new(StockFitting::Medium).stats.bounds();
        let point = HitArea::Point;
        // From behind: the engine takes it all.
        let mut ship = Target::new(StockFitting::Medium);
        ship.hit(10.0, Vec2::new(0.0, bounds.min.y), Vec2::Y, point);
        assert_eq!(ship.damage(is_engine), (0.0, 10.0));
        // On the nose: a main part.
        let mut ship = Target::new(StockFitting::Medium);
        ship.hit(10.0, Vec2::new(0.0, bounds.max.y), Vec2::NEG_Y, point);
        assert_eq!(ship.damage(|_| true), (10.0, 0.0));
        // On the stern's flank: its jets.
        let mut ship = Target::new(StockFitting::Medium);
        let stern = ship.stats.jet_mounts[1];
        let flank = stern.centre + Vec2::X * stern.width / 2.0;
        ship.hit(10.0, flank, Vec2::NEG_X, point);
        let jets = |module| matches!(module, Module::Jets(_));
        assert_eq!(ship.damage(jets), (0.0, 10.0));
        // On the cargo pod: both.
        let mut ship = Target::new(StockFitting::Medium);
        let pod = Vec2::new(0.75, -0.9);
        ship.hit(10.0, pod, Vec2::NEG_X, point);
        assert_eq!(
            ship.damage(|module| module == Module::CargoPod),
            (10.0, 10.0)
        );
    }

    /// A flank engine is hit on its wing, too.
    #[test]
    fn a_hit_on_a_wing_damages_its_engine() {
        let mut ship = Target::new(StockFitting::Heavy);
        let wing = ship.stats.engine_wings[0];
        let middle = (wing.root + wing.tip) / 2.0;
        ship.hit(10.0, middle, Vec2::NEG_Y, HitArea::Point);
        assert_eq!(ship.damage(is_engine), (0.0, 10.0));
    }

    /// No part soaks up damage for free: a broken engine passes everything on.
    #[test]
    fn a_broken_engine_passes_hits_on_to_the_main_parts() {
        let mut ship = Target::new(StockFitting::Medium);
        let engine = Vec2::new(0.0, ship.stats.bounds().min.y);
        ship.hit(30.0, engine, Vec2::Y, HitArea::Point);
        assert_eq!(ship.damage(is_engine), (5.0, 25.0));
        ship.hit(10.0, engine, Vec2::Y, HitArea::Point);
        assert_eq!(ship.damage(is_engine), (15.0, 25.0));
    }

    /// A blast shares its damage among the parts, none of it lost or counted twice.
    #[test]
    fn a_blast_shares_its_damage_among_the_parts() {
        let mut ship = Target::new(StockFitting::Medium);
        let centre = Vec2::new(0.0, ship.stats.bounds().min.y - 0.5);
        let blast = HitArea::Blast {
            centre,
            radius: 6.0,
        };
        ship.hit(20.0, centre, Vec2::Y, blast);
        let (main, absorbed) = ship.damage(|module| module != Module::CargoPod);
        assert!((main + absorbed - 20.0).abs() < 1e-3, "{main} {absorbed}");
        let hurt = ship.conditions.mendable().count();
        assert_eq!(hurt, ship.stats.breakable_parts.len());
        let [bow, stern] = [0, 1].map(|mount| {
            let jets = ship.stats.breakable_parts.len() - 2 + mount;
            ship.conditions.get(jets).unwrap().damage()
        });
        assert!(stern > bow, "the nearer jets take more: {stern} {bow}");
    }

    #[test]
    fn a_kit_mends_by_a_limited_amount_and_nothing_broken() {
        let mut ship = Target::new(StockFitting::Medium);
        ship.main.current -= 30.0;
        ship.conditions.damage(0, 10.0);
        ship.conditions.damage(1, 1000.0);
        mend_parts(20.0, &mut ship.main, &mut ship.conditions);
        assert!((ship.main.damage() - 15.0).abs() < 1e-4);
        assert!((ship.conditions.get(0).unwrap().damage() - 5.0).abs() < 1e-4);
        assert!(ship.conditions.get(1).unwrap().is_gone());
        mend_parts(1000.0, &mut ship.main, &mut ship.conditions);
        assert_eq!(ship.main.damage(), 0.0);
        assert_eq!(ship.conditions.get(0).unwrap().damage(), 0.0);
        assert!(ship.conditions.get(1).unwrap().is_gone());
    }
}
