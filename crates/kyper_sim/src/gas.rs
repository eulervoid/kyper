//! Ethrine (`docs/PLAN.md` §6.2): a gas in a few rocks that look like any other. It is no
//! [`SubstanceKind`](crate::substance::SubstanceKind): what is one can lie loose, be drilled and go
//! into holds and canisters, and gas can do none of that.
//!
//! A rock with a [`GasPocket`] gives itself away in two ways: every now and then a puff seeps out
//! of it somewhere, and a prospector or a ship that clamps on notes it in the ship's
//! [`Survey`](crate::survey::Survey). Cut open, by a hit hard enough to chip it or one that breaks
//! it, it vents all its gas in one big plume, and the gas is lost.
//!
//! Puffs and vented gas are the same thing in different amounts, [`GasPlume`]s: clouds that hide
//! what is in them like any fog ([`crate::fog`]). Everything here is the authority's; clients see
//! the clouds, and what their own ships found.

use std::f32::consts::TAU;
use std::ops::RangeInclusive;

use avian2d::prelude::*;
use bevy::ecs::entity::EntityHashSet;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::asteroid::{Asteroid, AsteroidFieldConfig, AsteroidShape};
use crate::clamp::Clamp;
use crate::fog::{FogBlob, FogCloud, FogKind};
use crate::health::{Damage, Destroyed};
use crate::match_loop::MatchState;
use crate::rng::SimRng;
use crate::slice::CrossSection;
use crate::survey::{Finding, Survey};
use crate::{SimSet, SimTick, TICK_HZ, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct GasConfig {
    /// Rocks with gas in a match, none of which holds substances.
    pub gas_rocks: usize,
    /// Units of gas in a rock, both inclusive.
    pub pocket_units: RangeInclusive<u32>,
    /// Time (s) from one puff out of a rock to the next, both inclusive.
    pub puff_gap_secs: RangeInclusive<f32>,
    /// Units in a puff. So few that they don't count against the pocket.
    pub puff_units: u32,
    /// How far (m) from its middle a plume of one unit reaches once it has spread. It spreads
    /// in the plane, so this grows with the square root of the units.
    pub plume_reach: f32,
    /// How long (s) a plume of one unit lasts, likewise.
    pub plume_secs: f32,
}

impl Default for GasConfig {
    fn default() -> Self {
        Self {
            gas_rocks: 3,
            pocket_units: 60..=120,
            puff_gap_secs: 20.0..=40.0,
            puff_units: 6,
            // A puff reaches 4.4 m, its thin rim included, and lasts 4 s; a pocket's gas 14–20 m and
            // 12–17 s.
            plume_reach: 1.8,
            plume_secs: 1.6,
        }
    }
}

/// Gas in a rock. Only the authority knows of it: like a
/// [`HiddenVein`](crate::substance::HiddenVein), it is never sent to clients.
#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct GasPocket {
    pub units: u32,
}

/// When the next puff seeps out of a rock with gas.
#[derive(Component, Reflect, Debug, Clone, Copy)]
#[reflect(Component)]
struct NextPuff {
    tick: u64,
}

/// Gas that got out of a rock: a cloud that drifts off, spreads and thins out until it is gone.
#[derive(Component, Reflect, Debug, Clone)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct GasPlume {
    pub units: u32,
    vented_tick: u64,
    /// Where it came out of the rock, and the way it went.
    origin: Vec2,
    outward: Vec2,
    /// Velocity of the rock's surface there, which the gas keeps.
    velocity: Vec2,
    /// Its blobs round its middle, as [`FogKind::blobs`] makes them: about 1 m in reach.
    blobs: Vec<FogBlob>,
}

/// Share of a plume's lifetime in which it comes out of the rock.
const PLUME_RISE: f32 = 0.12;
/// How big a plume is as it comes out, as a share of its full size.
const PLUME_START_SIZE: f32 = 0.25;

/// How far the middle of a plume is from where it came out, as a share of its reach: near enough
/// that it still touches the rock.
const PLUME_DRIFT: f32 = 0.6;

impl GasPlume {
    fn new(units: u32, tick: u64, leak: Leak, rng: &mut SimRng) -> Self {
        Self {
            units,
            vented_tick: tick,
            origin: leak.point,
            outward: leak.outward,
            velocity: leak.velocity,
            blobs: FogKind::Gas.blobs(rng, Vec2::ZERO),
        }
    }

    /// How long (s) it lasts.
    fn secs(&self, config: &GasConfig) -> f32 {
        config.plume_secs * (self.units as f32).sqrt()
    }

    /// Its cloud at `tick`, or `None` once it is gone.
    fn cloud(&self, tick: u64, config: &GasConfig) -> Option<FogCloud> {
        let secs = tick.saturating_sub(self.vented_tick) as f32 / TICK_HZ as f32;
        let age = secs / self.secs(config).max(1e-3);
        if age >= 1.0 {
            return None;
        }
        // Fast at first, then ever slower.
        let spread = 1.0 - (1.0 - age).powi(3);
        let full_reach = config.plume_reach * (self.units as f32).sqrt();
        let reach = full_reach * (PLUME_START_SIZE + (1.0 - PLUME_START_SIZE) * spread);
        let strength = (age / PLUME_RISE).min(1.0) * (1.0 - age * age);
        let middle = self.origin + self.outward * reach * PLUME_DRIFT + self.velocity * secs;
        let blobs = self
            .blobs
            .iter()
            .map(|blob| FogBlob {
                center: middle + blob.center * reach,
                radius: blob.radius * reach,
                density: blob.density * strength,
            })
            .collect();
        Some(FogCloud::new(FogKind::Gas, blobs))
    }
}

/// Where gas gets out of a rock.
#[derive(Clone, Copy)]
struct Leak {
    point: Vec2,
    /// Away from the rock.
    outward: Vec2,
    /// Of the rock's surface there.
    velocity: Vec2,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<GasConfig>()
        .register_type::<GasPocket>()
        .register_type::<NextPuff>()
        .register_type::<GasPlume>()
        .init_resource::<GasConfig>()
        .add_systems(
            FixedUpdate,
            // While the rock is as the hit found it.
            vent_opened_rocks
                .in_set(SimSet::Destruction)
                .before(crate::asteroid::chip_asteroids)
                .before(crate::asteroid::split_asteroids)
                .run_if(is_authoritative),
        )
        .add_systems(
            FixedUpdate,
            (seep_puffs, spread_plumes, notice_gas_under_clamps)
                .chain()
                .in_set(SimSet::Gameplay)
                .before(crate::light::update_sight)
                .run_if(is_authoritative),
        );
}

/// Picks the rocks that hold gas among `candidates`, anywhere in the field, with how much.
pub(crate) fn choose_gas_rocks(
    rng: &mut SimRng,
    mut candidates: Vec<usize>,
    config: &GasConfig,
) -> Vec<(usize, GasPocket)> {
    (0..config.gas_rocks.min(candidates.len()))
        .map(|_| {
            let index = candidates.swap_remove(rng.random_range(0..candidates.len()));
            let units = rng.random_range(config.pocket_units.clone());
            (index, GasPocket { units })
        })
        .collect()
}

fn spawn_plume(
    commands: &mut Commands,
    rng: &mut SimRng,
    units: u32,
    leak: Leak,
    tick: u64,
    config: &GasConfig,
) {
    let plume = GasPlume::new(units, tick, leak, rng);
    if let Some(cloud) = plume.cloud(tick, config) {
        commands.spawn((Name::new("Gas plume"), cloud, plume));
    }
}

/// Every now and then a puff comes out of each rock with gas, somewhere on its surface.
fn seep_puffs(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<GasConfig>,
    mut rocks: Query<
        (
            Entity,
            &CrossSection,
            &AsteroidShape,
            &Position,
            &Rotation,
            &LinearVelocity,
            &AngularVelocity,
            Option<&mut NextPuff>,
        ),
        With<GasPocket>,
    >,
) {
    for (rock, section, shape, position, rotation, lin_vel, ang_vel, next_puff) in &mut rocks {
        // Its own seed, so puffs take nothing from the match's random numbers.
        let own_rng = || SimRng::from_seed(tick.0 ^ rock.to_bits().rotate_left(32));
        let ticks = |secs: f32| (secs * TICK_HZ as f32) as u64;
        let Some(mut next_puff) = next_puff else {
            // Not all rocks at once.
            let wait = own_rng().random_range(0.0..=*config.puff_gap_secs.end());
            let next_puff = NextPuff {
                tick: tick.0 + ticks(wait),
            };
            commands.entity(rock).insert(next_puff);
            continue;
        };
        if tick.0 < next_puff.tick {
            continue;
        }
        let mut rng = own_rng();
        next_puff.tick = tick.0 + ticks(rng.random_range(config.puff_gap_secs.clone()));
        let around = Vec2::from_angle(rng.random_range(0.0..TAU)) * shape.reach();
        let Some((spot, normal)) = section.nearest_surface(shape.centroid() + around) else {
            continue;
        };
        let offset = *rotation * (spot - shape.centroid());
        let leak = Leak {
            point: position.0 + *rotation * spot,
            outward: *rotation * normal,
            velocity: lin_vel.0 + ang_vel.0 * offset.perp(),
        };
        let units = config.puff_units;
        spawn_plume(&mut commands, &mut rng, units, leak, tick.0, &config);
    }
}

/// A hit that chips a rock with gas or breaks it lets all of it out where it landed. One too weak
/// to chip does nothing.
fn vent_opened_rocks(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<GasConfig>,
    field: Res<AsteroidFieldConfig>,
    mut hits: MessageReader<Damage>,
    mut destroyed: MessageReader<Destroyed>,
    rocks: Query<
        (
            &GasPocket,
            &AsteroidShape,
            &Position,
            &Rotation,
            &LinearVelocity,
            &AngularVelocity,
        ),
        With<Asteroid>,
    >,
) {
    let breaks = destroyed.read().map(|event| (event.entity, event.point));
    let chips = hits.read().filter_map(|hit| {
        let (_, shape, position, rotation, ..) = rocks.get(hit.target).ok()?;
        let local_hit = rotation.inverse() * (hit.point - position.0);
        field.chip_line(shape, local_hit, hit.past_shield())?;
        Some((hit.target, hit.point))
    });
    let mut vented = EntityHashSet::default();
    for (rock, point) in breaks.chain(chips) {
        let Ok((pocket, shape, position, rotation, lin_vel, ang_vel)) = rocks.get(rock) else {
            continue;
        };
        if !vented.insert(rock) {
            continue;
        }
        let offset = point - (position.0 + *rotation * shape.centroid());
        let leak = Leak {
            point,
            outward: offset.normalize_or(Vec2::Y),
            velocity: lin_vel.0 + ang_vel.0 * offset.perp(),
        };
        let mut rng = SimRng::from_seed(tick.0 ^ rock.to_bits().rotate_left(32));
        spawn_plume(&mut commands, &mut rng, pocket.units, leak, tick.0, &config);
        commands.entity(rock).remove::<(GasPocket, NextPuff)>();
    }
}

fn spread_plumes(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<GasConfig>,
    mut plumes: Query<(Entity, &GasPlume, &mut FogCloud)>,
) {
    for (entity, plume, mut cloud) in &mut plumes {
        match plume.cloud(tick.0, &config) {
            Some(spread) => *cloud = spread,
            None => commands.entity(entity).despawn(),
        }
    }
}

/// A ship that clamped onto a rock with gas learns of it: its drill has nothing to do there, and
/// this is why.
fn notice_gas_under_clamps(
    mut ships: Query<(&Clamp, &mut Survey)>,
    rocks: Query<&GasPocket, With<Asteroid>>,
) {
    for (clamp, mut survey) in &mut ships {
        let Clamp::Clamped { weld, .. } = clamp else {
            continue;
        };
        if let Ok(&pocket) = rocks.get(weld.base)
            && survey.finding_in(weld.base).is_none()
        {
            survey.record(weld.base, Some(Finding::Gas(pocket)));
        }
    }
}
