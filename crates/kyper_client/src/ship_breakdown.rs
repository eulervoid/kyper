//! How a destroyed ship goes dead that doesn't blow up (PLAN §3.3): its hull cracks open in a
//! shower of sparks, gas vents from its flanks, and for a few seconds small things burst in it
//! while it trails smoke. Then it only drifts, dark (`crate::ship_model::ShipFinish::Derelict`).
//! No fireball: a glance tells it from an explosion.
//!
//! It follows the replicated [`BroughtDown`] on the derelict, by its age, so a client that comes
//! across an old one shows nothing.

use std::f32::consts::TAU;

use avian2d::prelude::{LinearVelocity, Position};
use bevy::{camera::visibility::RenderLayers, prelude::*};
use kyper_sim::TICK_HZ;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::breakup::{BreakupAssets, spawn_burst, wreckage};
use crate::hit::{HIT_Z, HitAssets, spawn_damage_smoke, spawn_muzzle_smoke, spawn_sparks};
use crate::random::decoration_random;
use crate::render::SpotSight;

/// How long (s) it takes until the ship is only a dark hull.
const BREAKDOWN_SECS: f32 = 8.0;
/// When (s) something bursts: the hull cracking first, then smaller things, further and further
/// apart.
const BURSTS_AT: [f32; 5] = [0.0, 0.55, 1.2, 2.2, 3.7];
/// A burst's flash: electrics and hot metal, not fire.
const BURST_LIGHT: LinearRgba = LinearRgba::rgb(1.6, 1.15, 0.75);
/// How long (s) gas vents, and how many puffs a second come from each vent.
const VENT_SECS: f32 = 3.5;
const VENT_HZ: f32 = 14.0;
/// Sparks and puffs of smoke a second at first; fewer and fewer until it is dead.
const SPARKS_HZ: f32 = 9.0;
const SMOKE_HZ: f32 = 16.0;

pub fn plugin(app: &mut App) {
    app.add_message::<BreakdownBurst>()
        .add_observer(start_breakdown)
        .add_systems(Update, show_breakdowns.run_if(in_state(GameState::Match)));
}

/// Something bursts in a ship that is breaking down, after the hull itself: `audio` plays it.
#[derive(Message, Debug, Clone, Copy)]
pub(crate) struct BreakdownBurst {
    pub position: Vec2,
    pub seed: u32,
}

/// On a derelict while it breaks down.
#[derive(Component)]
struct Breakdown {
    /// Seconds since it was brought down.
    age: f32,
    /// The state of its random numbers.
    random: u32,
}

fn start_breakdown(
    add: On<Add<BroughtDown>>,
    tick: Res<SimTick>,
    derelicts: Query<&BroughtDown>,
    mut commands: Commands,
) {
    let Ok(brought_down) = derelicts.get(add.entity) else {
        return;
    };
    let age = tick.0.saturating_sub(brought_down.at_tick) as f32 / TICK_HZ as f32;
    // One that just came down is shown from the start, however long the news took.
    let age = if age < BURSTS_AT[1] { 0.0 } else { age };
    if age < BREAKDOWN_SECS {
        commands.entity(add.entity).insert(Breakdown {
            age,
            random: add.entity.to_bits() as u32 | 1,
        });
    }
}

/// How much of it still goes on at `age` (s), from 1 to 0 at `until`.
fn left(age: f32, until: f32) -> f32 {
    (1.0 - age / until).max(0.0)
}

fn show_breakdowns(
    time: Res<Time>,
    modules: Res<ModuleConfig>,
    sight: SpotSight,
    breakup_assets: Res<BreakupAssets>,
    hit_assets: Res<HitAssets>,
    mut derelicts: Query<(
        Entity,
        &Derelict,
        &Position,
        &LinearVelocity,
        &Transform,
        &mut Breakdown,
    )>,
    mut bursts: MessageWriter<BreakdownBurst>,
    mut commands: Commands,
) {
    let delta = time.delta_secs();
    for (entity, derelict, position, velocity, transform, mut breakdown) in &mut derelicts {
        let before = breakdown.age;
        breakdown.age += delta;
        let age = breakdown.age;
        if before >= BREAKDOWN_SECS {
            commands.entity(entity).remove::<Breakdown>();
            continue;
        }
        let fitting = match &derelict.kind {
            DerelictKind::Ship(fitting) | DerelictKind::GuardShip(fitting) => fitting,
            DerelictKind::Wreck | DerelictKind::Satellite => continue,
        };
        let stats = ShipStats::new(fitting, &modules);
        let seeing = sight.layers_seeing(position.0, stats.hull_reach(), Some(entity));
        let seen = seeing != RenderLayers::none();
        let mut random = decoration_random(breakdown.random);
        let place = |local: Vec2| transform.transform_point(local.extend(HIT_Z));

        for (index, _) in BURSTS_AT
            .into_iter()
            .enumerate()
            .filter(|&(_, at)| before <= at && at < age)
        {
            let seed = (random() * u32::MAX as f32) as u32;
            let module = &stats.modules[seed as usize % stats.modules.len()];
            // The first cracks the whole hull, whose sound `audio` plays by itself.
            let (at, amount, radius) = match index {
                0 => (position.0, 1.6, stats.hull_reach() * 0.7),
                _ => (place(module.centre).truncate(), 0.5, 0.4),
            };
            if index > 0 {
                bursts.write(BreakdownBurst { position: at, seed });
            }
            if seen {
                spawn_burst(
                    &mut commands,
                    &breakup_assets,
                    &hit_assets,
                    &wreckage(amount, 1.2, Some(BURST_LIGHT)),
                    at,
                    velocity.0,
                    radius,
                    seeing.clone(),
                );
            }
        }

        if seen {
            let mut happens = |hz: f32| random() < hz * delta;
            let [sparks, smokes] =
                [SPARKS_HZ, SMOKE_HZ].map(|hz| happens(hz * left(age, BREAKDOWN_SECS).powi(2)));
            let vents = [Vec2::NEG_X, Vec2::X].map(|flank| (flank, happens(VENT_HZ)));
            let mut seed = || (random() * u32::MAX as f32) as u32;
            let (spark_seed, smoke_seed, vent_seed) = (seed(), seed(), seed());
            let module = |seed: u32| &stats.modules[seed as usize % stats.modules.len()];
            let any_way = |seed: u32| Vec2::from_angle(seed as f32 / u32::MAX as f32 * TAU);
            if sparks {
                let sparks = spawn_sparks(
                    &mut commands,
                    &hit_assets,
                    HitSurface::Hull,
                    place(module(spark_seed).centre),
                    any_way(spark_seed),
                    1.3,
                    spark_seed,
                );
                commands.entity(sparks).insert(seeing.clone());
            }
            if smokes {
                let way = any_way(smoke_seed);
                spawn_damage_smoke(
                    &mut commands,
                    &hit_assets,
                    place(module(smoke_seed).centre + way * 0.3),
                    way,
                    1.5,
                    smoke_seed,
                    seeing.clone(),
                );
            }
            // Two steady jets, one off each side at either end of the ship.
            let ends = [stats.modules.first(), stats.modules.last()];
            for ((flank, vents), end) in vents.into_iter().zip(ends) {
                if let (true, Some(end)) = (vents && age < VENT_SECS, end) {
                    let out = (transform.rotation * flank.extend(0.0)).truncate();
                    spawn_muzzle_smoke(
                        &mut commands,
                        &hit_assets,
                        place(end.centre + flank * end.size.x / 2.0),
                        out,
                        vent_seed ^ flank.x.to_bits(),
                        seeing.clone(),
                    );
                }
            }
        }
        breakdown.random = (random() * u32::MAX as f32) as u32 | 1;
    }
}
