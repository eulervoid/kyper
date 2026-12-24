//! Smoke (PLAN §3.4): an item a ship drops where it is. It bursts into a small, dense
//! [`FogCloud`] ([`FogKind::Smoke`]) that hides what is in it and behind it like any fog
//! (PLAN §7.3): it thickens within a moment, hangs there, and thins out before it is gone.
//! Dropped and thinned by the authority; clients show the cloud like any other.

use avian2d::prelude::*;
use bevy::prelude::*;

use crate::fog::{FogBlob, FogCloud, FogKind};
use crate::hold::Hold;
use crate::input::{PreviousShipInput, ShipInput};
use crate::item::{ItemKind, pressed_item};
use crate::match_loop::MatchState;
use crate::rng::SimRng;
use crate::ship::{Ship, ShipInactive};
use crate::{SimSet, SimTick, TICK_HZ, is_authoritative};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct SmokeConfig {
    /// How long (ticks) a cloud takes to thicken to its full density.
    pub thicken_ticks: u32,
    /// How long (ticks) it lasts in all, the last `thin_ticks` of them thinning out.
    pub lifetime_ticks: u32,
    pub thin_ticks: u32,
}

impl Default for SmokeConfig {
    fn default() -> Self {
        Self {
            thicken_ticks: TICK_HZ as u32 / 2,
            lifetime_ticks: 12 * TICK_HZ as u32,
            thin_ticks: 3 * TICK_HZ as u32,
        }
    }
}

impl SmokeConfig {
    /// How dense a cloud dropped at `dropped_tick` is at `tick`, as a share of its full
    /// density.
    fn strength(&self, dropped_tick: u64, tick: u64) -> f32 {
        let age = tick.saturating_sub(dropped_tick) as f32;
        let left = self.lifetime_ticks as f32 - age;
        let thickening = (age / self.thicken_ticks.max(1) as f32).min(1.0);
        let thinning = (left / self.thin_ticks.max(1) as f32).clamp(0.0, 1.0);
        thickening.min(thinning)
    }
}

/// A ship's smoke cloud: when it was dropped, and its blobs at full density (its
/// [`FogCloud`] has them at its current density).
#[derive(Component, Reflect, Debug, Clone)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Smoke {
    dropped_tick: u64,
    blobs: Vec<FogBlob>,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<SmokeConfig>()
        .register_type::<Smoke>()
        .init_resource::<SmokeConfig>()
        .add_systems(
            FixedUpdate,
            drop_smoke
                .run_if(is_authoritative)
                .in_set(SimSet::Control)
                .after(crate::decoy::launch_decoys),
        )
        .add_systems(
            FixedUpdate,
            thin_smoke
                .in_set(SimSet::Gameplay)
                .before(crate::light::update_sight)
                .run_if(is_authoritative),
        );
}

/// Pressing smoke's use button drops a cloud where the ship is, if it carries smoke.
pub(crate) fn drop_smoke(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<SmokeConfig>,
    mut ships: Query<
        (Entity, &ShipInput, &PreviousShipInput, &Position, &mut Hold),
        (With<Ship>, Without<ShipInactive>),
    >,
) {
    for (ship, input, previous, position, mut hold) in &mut ships {
        if pressed_item(input, previous) != Some(ItemKind::Smoke)
            || !hold.remove_item(ItemKind::Smoke)
        {
            continue;
        }
        // Its own seed, so dropping smoke takes nothing from the match's random numbers.
        let mut rng = SimRng::from_seed(tick.0 ^ ship.to_bits().rotate_left(32));
        let blobs = FogKind::Smoke.blobs(&mut rng, position.0);
        let strength = config.strength(tick.0, tick.0);
        commands.spawn((
            Name::new("Smoke"),
            FogCloud::new(FogKind::Smoke, thinned(&blobs, strength)),
            Smoke {
                dropped_tick: tick.0,
                blobs,
            },
        ));
    }
}

/// Smoke thickens, then thins out, and is gone at the end of its lifetime.
fn thin_smoke(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<SmokeConfig>,
    mut clouds: Query<(Entity, &Smoke, &mut FogCloud)>,
) {
    for (entity, smoke, mut cloud) in &mut clouds {
        if tick.0 >= smoke.dropped_tick + config.lifetime_ticks as u64 {
            commands.entity(entity).despawn();
            continue;
        }
        let strength = config.strength(smoke.dropped_tick, tick.0);
        cloud.set_if_neq(FogCloud::new(
            FogKind::Smoke,
            thinned(&smoke.blobs, strength),
        ));
    }
}

/// `blobs` at `strength` times their density.
fn thinned(blobs: &[FogBlob], strength: f32) -> Vec<FogBlob> {
    blobs
        .iter()
        .map(|blob| FogBlob {
            density: blob.density * strength,
            ..*blob
        })
        .collect()
}
