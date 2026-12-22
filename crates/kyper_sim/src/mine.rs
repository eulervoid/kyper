//! Proximity mines: a hazard that belongs to nobody (PLAN §6.6).
//!
//! Scattered through the asteroid field when a match starts, and dropped by ships that
//! carry one as an item ([`ItemKind::Mine`], [`ItemKind::EmpMine`]): a dropped mine stays inert for a moment, so
//! the ship that dropped it gets clear, then it is anybody's. Any active ship that comes within
//! `trigger_radius` arms a mine; it goes off `arm_ticks` later, so a fast ship gets
//! through and a careless one doesn't. Shooting a mine sets it off at once, so mines
//! chain. Mines are small dynamic bodies, so the tractor beam can tow one into a rival.
//! They follow the visibility rule like ships, and a live mine's warning light gives it
//! away in the dark; fog and rocks still hide it.

use std::f32::consts::TAU;

use avian2d::prelude::*;
use bevy::prelude::*;
use rand::RngExt;
use serde::{Deserialize, Serialize};

use crate::arena::ArenaConfig;
use crate::asteroid::{AsteroidFieldConfig, AsteroidShape};
use crate::explosion::{Blast, Burst, EmpPulse, spawn_explosion};
use crate::extraction_zone::{ExtractionZone, clear_of_zones};
use crate::health::{Destroyed, Health};
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::light::LightSource;
use crate::match_loop::MatchState;
use crate::megastructure::MegastructureFootprint;
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive};
use crate::ship_stats::ShipStats;
use crate::{SimSet, SimTick, TICK_HZ, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct MineConfig {
    /// Mines scattered at the start of a match.
    pub count: usize,
    /// How long (ticks) a dropped mine stays inert.
    pub settle_ticks: u32,
    pub radius: f32,
    pub density: f32,
    /// An active ship this close (m, centre to centre) arms a mine.
    pub trigger_radius: f32,
    /// Delay between arming and going off (64 ticks = 1 s).
    pub arm_ticks: u32,
    /// The radius (m) of the pool a live mine's warning light casts (a [`LightSource`]'s
    /// `pool_radius`): small, so it lights the mine and little else.
    pub light_radius: f32,
    pub max_health: f32,
    pub blast: Blast,
    /// What an EMP mine does instead.
    pub emp: EmpPulse,
}

impl MineConfig {
    fn burst(&self, kind: MineKind) -> Burst {
        match kind {
            MineKind::Field | MineKind::Dropped => Burst::Blast(self.blast),
            MineKind::Emp => Burst::Emp(self.emp),
        }
    }
}

impl Default for MineConfig {
    fn default() -> Self {
        Self {
            count: 24,
            settle_ticks: 2 * TICK_HZ as u32,
            radius: 0.35,
            density: 2.0,
            trigger_radius: 4.0,
            arm_ticks: 51,
            light_radius: 1.5,
            max_health: 5.0,
            blast: Blast {
                radius: 7.0,
                damage: 70.0,
                impulse: 25.0,
            },
            emp: EmpPulse {
                radius: 12.0,
                disable_ticks: 3 * TICK_HZ as u32,
            },
        }
    }
}

#[derive(Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(MineKind, crate::light::Observable, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub enum Mine {
    /// Just dropped by a ship: inert until `live_tick`, so the ship gets clear.
    Settling { live_tick: u64 },
    /// Waiting for a ship to come close.
    #[default]
    Idle,
    /// Triggered: goes off at `detonate_tick`.
    Armed { detonate_tick: u64 },
}

/// What a mine is. Only what it does when it goes off and how it looks differ: every kind
/// goes off for any ship.
#[derive(
    Component, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize,
)]
#[reflect(Component)]
pub enum MineKind {
    /// Scattered through the field; explodes.
    #[default]
    Field,
    /// Dropped by a ship; explodes.
    Dropped,
    /// Dropped by a ship; disables the ships near it instead of hurting them.
    Emp,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<MineConfig>()
        .register_type::<Mine>()
        .register_type::<MineKind>()
        .init_resource::<MineConfig>()
        .add_systems(
            FixedUpdate,
            (arm_mines, light_mines)
                .chain()
                .in_set(SimSet::Gameplay)
                .after(crate::transport::carry_callers),
        )
        .add_systems(
            FixedUpdate,
            drop_mines
                .run_if(is_authoritative)
                .in_set(SimSet::Control)
                .after(crate::smoke::drop_smoke),
        )
        .add_systems(
            FixedUpdate,
            detonate_mines
                .in_set(SimSet::Destruction)
                .run_if(is_authoritative),
        );
}

/// Physics of a mine. Network clients add this to replicated mines.
pub fn mine_physics(config: &MineConfig) -> impl Bundle + use<> {
    (
        RigidBody::Dynamic,
        Collider::circle(config.radius),
        ColliderDensity(config.density),
    )
}

pub fn mine_bundle(config: &MineConfig, kind: MineKind, position: Vec2) -> impl Bundle + use<> {
    (
        Name::new("Mine"),
        Mine::Idle,
        kind,
        mine_physics(config),
        Health::new(config.max_health),
        Position(position),
        Rotation::IDENTITY,
        Transform::from_translation(position.extend(0.0)),
    )
}

/// Pressing a mine's use button drops one from the hold behind the ship, if it carries one.
pub(crate) fn drop_mines(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<MineConfig>,
    mut ships: Query<
        (
            &ShipInput,
            &PreviousShipInput,
            &Position,
            &Rotation,
            &ShipStats,
            &mut Hold,
        ),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (input, previous, position, rotation, stats, mut hold) in &mut ships {
        let (item, kind) = match pressed_item(input, previous) {
            Some(item @ ItemKind::Mine) => (item, MineKind::Dropped),
            Some(item @ ItemKind::EmpMine) => (item, MineKind::Emp),
            _ => continue,
        };
        if !hold.remove_item(item) {
            continue;
        }
        let behind = *rotation * Vec2::NEG_Y;
        let spot = position.0 + behind * (stats.hull_reach() + config.radius + 0.3);
        commands
            .spawn(mine_bundle(&config, kind, spot))
            .insert(Mine::Settling {
                live_tick: tick.0 + config.settle_ticks as u64,
            });
    }
}

/// Mines at random spots in the field. Authoritative; runs when a match starts, after the
/// asteroid field exists.
pub(crate) fn scatter_mines(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<MineConfig>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    asteroids: Query<(&Position, &AsteroidShape)>,
    footprint: Res<MegastructureFootprint>,
    zones: Query<&ExtractionZone>,
) {
    let spots = hazard_spots(
        &mut rng,
        &arena,
        &field,
        &asteroids,
        &footprint,
        &zones,
        Harm::Harmful { ships: &[] },
        &[],
        config.count,
        config.radius,
        config.blast.radius,
    );
    for spot in spots {
        commands.spawn(mine_bundle(&config, MineKind::Field, spot));
    }
}

/// Whether what is placed hurts ships, which decides how far it keeps from their spawns.
pub(crate) enum Harm<'a> {
    /// Keeps out of the spawn area (`AsteroidFieldConfig::spawn_clearance`).
    Harmless,
    /// Keeps `AsteroidFieldConfig::hazard_clearance` from the origin and from `ships`.
    Harmful { ships: &'a [Vec2] },
}

/// Up to `count` random spots in the field for bodies of `radius`, clear of rocks, of the
/// extraction zones, of the ships' spawns (by `harm`), of `taken` and of each other by `spacing`.
#[expect(clippy::too_many_arguments)]
pub(crate) fn hazard_spots(
    rng: &mut SimRng,
    arena: &ArenaConfig,
    field: &AsteroidFieldConfig,
    asteroids: &Query<(&Position, &AsteroidShape)>,
    footprint: &MegastructureFootprint,
    zones: &Query<&ExtractionZone>,
    harm: Harm,
    taken: &[Vec2],
    count: usize,
    radius: f32,
    spacing: f32,
) -> Vec<Vec2> {
    let (centre_clearance, ships, ship_clearance) = match harm {
        Harm::Harmless => (field.spawn_clearance, &[][..], 0.0),
        Harm::Harmful { ships } => (field.hazard_clearance, ships, field.hazard_clearance),
    };
    // Bounding circles: the outline is centred on the body's position.
    let rocks: Vec<(Vec2, f32)> = asteroids
        .iter()
        .map(|(position, shape)| {
            (
                position.0,
                shape
                    .vertices
                    .iter()
                    .map(|v| v.length())
                    .fold(0.0, f32::max),
            )
        })
        .collect();
    let mut placed: Vec<Vec2> = Vec::new();
    let mut attempts = 0;
    while placed.len() < count && attempts < count * 50 {
        attempts += 1;
        let spot = Vec2::from_angle(rng.random_range(0.0..TAU))
            * rng.random_range(0.0..1.0f32).sqrt()
            * (arena.radius - radius - 5.0);
        let clear_of_rocks = rocks
            .iter()
            .all(|&(rock, rock_radius)| rock.distance(spot) > rock_radius + radius + 1.5);
        let clear_of_hazards = taken
            .iter()
            .chain(&placed)
            .all(|&other| other.distance(spot) > spacing);
        let clear_of_ships = ships
            .iter()
            .all(|&ship| ship.distance(spot) > ship_clearance + radius);
        if spot.length() > centre_clearance + radius
            && clear_of_rocks
            && footprint.is_clear(spot, radius + 1.5)
            && clear_of_zones(zones, spot, radius + 1.5)
            && clear_of_hazards
            && clear_of_ships
        {
            placed.push(spot);
        }
    }
    placed
}

/// What hazards that hunt ships go for: active ships, and the Guards' scouts, which are
/// as much a ship to a mine or a sentry (PLAN §9.4).
pub(crate) type Prey = (
    Or<(With<Ship>, With<crate::guards::GuardScout>)>,
    Without<ShipInactive>,
);

/// Idle mines arm when an active ship or a Guard scout comes close. Runs on network clients too (the state
/// is predicted), but only the authoritative instance detonates.
fn arm_mines(
    tick: Res<SimTick>,
    config: Res<MineConfig>,
    mut mines: Query<(&mut Mine, &Position)>,
    ships: Query<&Position, Prey>,
) {
    for (mut mine, position) in &mut mines {
        match *mine {
            Mine::Settling { live_tick } => {
                if tick.0 >= live_tick {
                    *mine = Mine::Idle;
                }
            }
            Mine::Idle => {
                if ships
                    .iter()
                    .any(|ship| ship.0.distance(position.0) <= config.trigger_radius)
                {
                    *mine = Mine::Armed {
                        detonate_tick: tick.0 + config.arm_ticks as u64,
                    };
                }
            }
            Mine::Armed { .. } => {}
        }
    }
}

/// Live mines carry their warning light as a [`LightSource`]; settling ones are dark. It
/// counts as steady: the client's blinking is only looks, so a mine doesn't flicker in and
/// out of sight.
fn light_mines(
    mut commands: Commands,
    config: Res<MineConfig>,
    mines: Query<(Entity, &Mine), Without<LightSource>>,
) {
    for (entity, mine) in &mines {
        match mine {
            Mine::Settling { .. } => {}
            Mine::Idle | Mine::Armed { .. } => {
                commands.entity(entity).insert(LightSource {
                    pool_radius: config.light_radius,
                    cone_direction: Vec2::Y,
                    cone_range: 0.0,
                    cone_half_angle: 0.0,
                });
            }
        }
    }
}

/// Armed mines whose delay ran out, and mines that were shot, explode.
pub(crate) fn detonate_mines(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<MineConfig>,
    mut destroyed: MessageReader<Destroyed>,
    mines: Query<(Entity, &Mine, &MineKind, &Position)>,
) {
    let shot: Vec<Entity> = destroyed.read().map(|event| event.entity).collect();
    for (entity, mine, kind, position) in &mines {
        let due = match *mine {
            Mine::Settling { .. } | Mine::Idle => false,
            Mine::Armed { detonate_tick } => tick.0 >= detonate_tick,
        };
        if due || shot.contains(&entity) {
            commands.entity(entity).despawn();
            spawn_explosion(&mut commands, *tick, config.burst(*kind), position.0, None);
        }
    }
}
