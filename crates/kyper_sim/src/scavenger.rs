//! Scavengers: drones that steal unattended loot and tow it home to their nest (PLAN §6.6).
//!
//! A [`Nest`] is a stationary, shootable body that keeps a store of substances. Shooting it
//! open spills the store as pickups, so following a drone home is a raid worth doing.
//!
//! Its scavengers are [`Tug`]s ([`crate::tug`]): they go for loot within `forage_range` of the
//! nest, a canister or a substance pickup, and once home the load goes into the store.

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::arena::{ArenaConfig, ArenaPart};
use crate::asteroid::{AsteroidFieldConfig, AsteroidShape};
use crate::beam::TractorBeam;
use crate::breakup::Breakable;
use crate::canister::Canister;
use crate::extraction_zone::ExtractionZone;
use crate::grappler::Grappler;
use crate::health::{Destroyed, Health};
use crate::light::Observable;
use crate::match_loop::MatchState;
use crate::megastructure::MegastructureFootprint;
use crate::mine::{Harm, Mine, hazard_spots};
use crate::pickup::{Pickup, PickupConfig};
use crate::rng::SimRng;
use crate::salvage::Derelict;
use crate::seeker::Seeker;
use crate::substance::{Spill, SubstanceConfig, spawn_substance_pickups};
use crate::substance::{SubstanceKind, Substances};
use crate::transport::loot_substances;
use crate::tug::{Tug, TugConfig, TugKind, TugTask, tug_bundle};
use crate::{SimSet, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct ScavengerConfig {
    /// Nests placed at the start of a match.
    pub nest_count: usize,
    pub nest_radius: f32,
    pub nest_max_health: f32,
    /// Substances in a nest's store when the match starts.
    pub nest_start_units: u32,
    /// Drones per nest.
    pub drones_per_nest: usize,
    /// Drones go after loot within this distance (m) of their nest.
    pub forage_range: f32,
    /// A waiting drone keeps within this distance (m) of its nest.
    pub wait_range: f32,
    /// The load goes into the store once the drone is this close (m) to the nest's centre.
    pub deliver_range: f32,
}

impl Default for ScavengerConfig {
    fn default() -> Self {
        Self {
            nest_count: 2,
            nest_radius: 1.6,
            nest_max_health: 150.0,
            nest_start_units: 20,
            drones_per_nest: 3,
            forage_range: 60.0,
            wait_range: 5.0,
            deliver_range: 4.5,
        }
    }
}

/// Where scavengers bring their loot. Destroying it spills the store.
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(Observable, Breakable = Breakable::Nest, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Nest {
    /// Substances in store.
    pub substances: Substances,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ScavengerConfig>()
        .register_type::<Nest>()
        .init_resource::<ScavengerConfig>()
        .add_systems(
            FixedUpdate,
            (
                burst_destroyed_nests
                    .in_set(SimSet::Destruction)
                    // Both draw from `SimRng`.
                    .after(crate::ai::start_next_runs),
                deliver_loot
                    .in_set(SimSet::Gameplay)
                    .after(crate::docking::carry_callers)
                    .after(crate::transport::collect_canisters),
            )
                .run_if(is_authoritative),
        );
}

/// Physics of a nest. Network clients add this to replicated nests.
pub fn nest_physics(config: &ScavengerConfig) -> impl Bundle + use<> {
    (RigidBody::Static, Collider::circle(config.nest_radius))
}

pub fn nest_bundle(config: &ScavengerConfig, position: Vec2) -> impl Bundle + use<> {
    (
        Name::new("Nest"),
        Nest {
            substances: Substances::of(SubstanceKind::Brack, config.nest_start_units),
        },
        nest_physics(config),
        Health::new(config.nest_max_health),
        Position(position),
        Rotation::IDENTITY,
        Transform::from_translation(position.extend(0.0)),
    )
}

/// Nests at random spots in the field, clear of the other hazards and the derelicts, each
/// with its drones around it. Authoritative; runs last when a match starts, so the RNG
/// sequence before it stays the same.
#[expect(clippy::type_complexity)]
pub(crate) fn place_nests(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    config: Res<ScavengerConfig>,
    tug_config: Res<TugConfig>,
    arena: Res<ArenaConfig>,
    field: Res<AsteroidFieldConfig>,
    asteroids: Query<(&Position, &AsteroidShape)>,
    footprint: Res<MegastructureFootprint>,
    zones: Query<&ExtractionZone>,
    taken: Query<&Position, Or<(With<Mine>, With<Seeker>, With<Grappler>, With<Derelict>)>>,
) {
    let taken: Vec<Vec2> = taken.iter().map(|position| position.0).collect();
    let spots = hazard_spots(
        &mut rng,
        &arena,
        ArenaPart::Field,
        &field,
        &asteroids,
        &footprint,
        &zones,
        Harm::Harmless,
        &taken,
        config.nest_count,
        config.nest_radius,
        30.0,
    );
    for spot in spots {
        let nest = commands.spawn(nest_bundle(&config, spot)).id();
        for index in 0..config.drones_per_nest {
            let angle = index as f32 / config.drones_per_nest as f32 * std::f32::consts::TAU;
            let position = spot + Vec2::from_angle(angle) * (config.nest_radius + 2.0);
            commands.spawn(tug_bundle(&tug_config, TugKind::Scavenger, nest, position));
        }
    }
}

/// A drone towing loot within `deliver_range` of its nest puts it in the store.
fn deliver_loot(
    mut commands: Commands,
    config: Res<ScavengerConfig>,
    mut tugs: Query<(&mut Tug, &TractorBeam, &Position)>,
    mut nests: Query<(&mut Nest, &Position)>,
    canisters: Query<&Canister>,
    pickups: Query<&Pickup>,
) {
    for (mut tug, beam, position) in &mut tugs {
        // Collectors have no nest.
        let Some(loot) = tug.task.load() else {
            continue;
        };
        let Ok((mut nest, nest_position)) = nests.get_mut(tug.home) else {
            continue;
        };
        if beam.target() != Some(loot)
            || position.0.distance(nest_position.0) > config.deliver_range
        {
            continue;
        }
        // The beam still points at loot that went earlier this tick: shot open, collected
        // or docked. `steer_tugs` lets go of it next tick.
        if !canisters.contains(loot) && !pickups.contains(loot) {
            continue;
        }
        nest.substances
            .add(loot_substances(loot, &canisters, &pickups));
        commands.entity(loot).despawn();
        tug.task = TugTask::Waiting;
    }
}

/// A nest shot open spills its store.
fn burst_destroyed_nests(
    mut commands: Commands,
    mut rng: ResMut<SimRng>,
    pickup_config: Res<PickupConfig>,
    substance_config: Res<SubstanceConfig>,
    mut destroyed: MessageReader<Destroyed>,
    nests: Query<(&Nest, &Position)>,
) {
    for event in destroyed.read() {
        let Ok((nest, position)) = nests.get(event.entity) else {
            continue;
        };
        spawn_substance_pickups(
            &mut commands,
            &mut rng,
            &pickup_config,
            &substance_config,
            Spill {
                substances: nest.substances,
                origin: position.0,
                velocity: Vec2::ZERO,
                direction: Vec2::ZERO,
            },
        );
        commands.entity(event.entity).despawn();
    }
}
