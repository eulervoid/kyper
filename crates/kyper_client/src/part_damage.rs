//! How the damage to a ship's parts shows on it (PLAN §3.3), on rivals as on the own ship:
//! a damaged engine, pair of jets or cargo pod sparks and smokes, the more the worse it is,
//! and a broken one is burnt black, its glow and flame out (the flames in
//! `crate::thruster`), trailing smoke. The pilot of the ship is told when one breaks.
//!
//! All of it follows the replicated [`PartConditions`], not the sim's messages, which can be
//! sent again during a rollback.

use bevy::{camera::visibility::RenderLayers, prelude::*};
use kyper_sim::fitting::Module;
use kyper_sim::prelude::*;

use crate::GameState;
use crate::hit::{HIT_Z, HitAssets, spawn_damage_smoke, spawn_sparks};
use crate::hud::HudNotice;
use crate::lighting::SceneMaterial;
use crate::random::decoration_random;
use crate::render::LocalSight;
use crate::ship_model::{BreakablePartModel, ShipModelAssets};
use crate::ui::colors;

/// A part throws sparks this often (Hz) when it is about to break; less while it is damaged
/// less.
const SPARKS_HZ: f32 = 2.5;
/// Below this share of its strength a part smokes, this often (Hz) when it is about to break
/// and once it is broken.
const SMOKES_BELOW: f32 = 0.7;
const SMOKE_HZ: f32 = 9.0;

pub fn plugin(app: &mut App) {
    app.add_systems(
        Update,
        (scorch_broken_parts, spark_and_smoke, tell_of_broken_parts)
            .run_if(in_state(GameState::Match)),
    );
}

fn scorch_broken_parts(
    ships: Query<&PartConditions>,
    assets: Res<ShipModelAssets>,
    mut models: Query<(
        &BreakablePartModel,
        &ChildOf,
        &mut MeshMaterial3d<SceneMaterial>,
    )>,
) {
    for (model, child_of, mut material) in &mut models {
        let broken = ships
            .get(child_of.parent())
            .ok()
            .and_then(|conditions| conditions.get(model.part))
            .is_some_and(Health::is_gone);
        let shown = if broken {
            &assets.scorched
        } else {
            &model.whole
        };
        if material.0 != *shown {
            material.0 = shown.clone();
        }
    }
}

/// How often (Hz) a part in this `condition` throws sparks, and puffs of smoke.
fn spark_and_smoke_rates(condition: &Health) -> (f32, f32) {
    if condition.is_gone() {
        return (0.0, SMOKE_HZ);
    }
    let left = condition.fraction();
    let smoke = ((SMOKES_BELOW - left) / SMOKES_BELOW).max(0.0);
    ((1.0 - left) * SPARKS_HZ, smoke * SMOKE_HZ)
}

fn spark_and_smoke(
    time: Res<Time>,
    ships: Query<
        (Entity, &PartConditions, &ShipStats, &Transform),
        (With<Ship>, Without<ShipInactive>),
    >,
    sight: LocalSight,
    assets: Res<HitAssets>,
    mut random_state: Local<u32>,
    mut commands: Commands,
) {
    let delta = time.delta_secs();
    let mut random = decoration_random(*random_state | 1);
    for (ship, conditions, stats, transform) in &ships {
        if conditions.iter().all(|condition| condition.damage() <= 0.0) {
            continue;
        }
        let seeing = sight.layers_drawing(ship);
        if seeing == RenderLayers::none() {
            continue;
        }
        for (part, condition) in stats.breakable_parts.iter().zip(conditions.iter()) {
            let (sparks_hz, smoke_hz) = spark_and_smoke_rates(condition);
            let mut spot = || {
                // Jets sit on the flanks of the module they span.
                let across = match part.module {
                    Module::Jets(_) => (random() - 0.5).signum() * 0.5,
                    Module::Bow(_)
                    | Module::Core(_)
                    | Module::Frame
                    | Module::CargoPod
                    | Module::Stern
                    | Module::Engine(_) => (random() - 0.5) * 0.7,
                };
                let offset = Vec2::new(across, (random() - 0.5) * 0.7) * part.size;
                let at = transform.transform_point((part.centre + offset).extend(HIT_Z));
                let direction = Vec2::from_angle(random() * std::f32::consts::TAU);
                (at, direction, (random() * u32::MAX as f32) as u32)
            };
            // Rolled even at a rate of 0, to keep the borrow of `random` in `spot`.
            let (at, direction, seed) = spot();
            let roll = seed as f32 / u32::MAX as f32;
            if roll < sparks_hz * delta {
                let sparks = spawn_sparks(
                    &mut commands,
                    &assets,
                    HitSurface::Hull,
                    at,
                    direction,
                    1.0,
                    seed.rotate_left(7),
                );
                commands.entity(sparks).insert(seeing.clone());
            }
            let (at, direction, seed) = spot();
            let roll = seed as f32 / u32::MAX as f32;
            if roll < smoke_hz * delta {
                spawn_damage_smoke(
                    &mut commands,
                    &assets,
                    at,
                    direction,
                    1.0,
                    seed.rotate_left(11),
                    seeing.clone(),
                );
            }
        }
    }
    *random_state = (random() * u32::MAX as f32) as u32;
}

/// The parts of a ship its pilot was told are broken.
#[derive(Component)]
struct ToldBroken(Vec<bool>);

fn tell_of_broken_parts(
    mut ships: Query<
        (
            Entity,
            &PartConditions,
            &ShipStats,
            Option<&mut ToldBroken>,
            Has<ShipInactive>,
        ),
        (With<Ship>, Changed<PartConditions>),
    >,
    mut notices: MessageWriter<HudNotice>,
    mut commands: Commands,
) {
    for (ship, conditions, stats, told, inactive) in &mut ships {
        let broken: Vec<bool> = conditions.iter().map(Health::is_gone).collect();
        let Some(mut told) = told else {
            commands.entity(ship).insert(ToldBroken(broken));
            continue;
        };
        let parts = stats.breakable_parts.iter().zip(&broken);
        for (index, (part, &is_broken)) in parts.enumerate() {
            let is_news = is_broken && !told.0.get(index).copied().unwrap_or(false);
            if is_news && !inactive {
                notices.write(HudNotice {
                    ship,
                    text: format!("{} DESTROYED", part_name(part.module)),
                    color: colors::BROKEN_PART,
                });
            }
        }
        told.0 = broken;
    }
}

fn part_name(module: Module) -> &'static str {
    match module {
        Module::Engine(_) => "ENGINE",
        Module::Jets(_) => "JETS",
        Module::CargoPod => "CARGO POD",
        Module::Bow(_) => "BOW",
        Module::Core(_) => "CORE",
        Module::Frame => "FRAME",
        Module::Stern => "STERN",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn worse_parts_spark_and_smoke_more_and_broken_ones_only_smoke() {
        let rates = |current: f32| spark_and_smoke_rates(&Health { current, max: 10.0 });
        assert_eq!(rates(10.0), (0.0, 0.0));
        let (scratched, failing) = (rates(8.0), rates(2.0));
        assert!(scratched.0 > 0.0 && scratched.1 == 0.0);
        assert!(failing.0 > scratched.0 && failing.1 > 0.0);
        assert_eq!(rates(0.0), (0.0, SMOKE_HZ));
    }
}
