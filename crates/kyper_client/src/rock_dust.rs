//! The burst where a small rock is shot to nothing or crumbles: tiny shards of rock flying off
//! all round, fine motes, and a soft cloud that spreads and thins out. An explosion's calm
//! little sibling: no fire, no flash, no sparks beyond those of the hit itself (`crate::hit`).
//!
//! Made of the parts every break-up shares (`crate::breakup`), but with its own trigger: the
//! client works it out from the rock's despawn. While a match runs, a rock only despawns when it
//! breaks (rocks are always sent to network clients, and only the server breaks them), so a
//! `Breakup` for each would be traffic for nothing.

use avian2d::prelude::{LinearVelocity, Position, Rotation, SpatialQuery, SpatialQueryFilter};
use bevy::{camera::visibility::RenderLayers, prelude::*};
use kyper_sim::asteroid::AsteroidFieldConfig;
use kyper_sim::light::blocked_by_cross_section;
use kyper_sim::prelude::*;

use crate::blast_dust::{HAZE_ALBEDO, MOTE_ALBEDO};
use crate::breakup::{BreakupAssets, BreakupLook, Dust, spawn_burst};
use crate::camera::PlayerView;
use crate::hit::HitAssets;
use crate::render::LocalSight;

/// How far (m) past the rock's edge the cloud surely spreads: enough to show from behind a
/// surviving piece.
const CLOUD_SPREAD: f32 = 1.0;

pub fn plugin(app: &mut App) {
    app.add_message::<CrumbledRock>()
        .add_observer(note_crumbled_rock)
        .add_systems(Update, show_rock_dust.run_if(in_state(MatchState::Running)));
}

/// A small rock that just despawned.
#[derive(Message)]
pub(crate) struct CrumbledRock {
    pub position: Vec2,
    /// m/s.
    velocity: Vec2,
    /// m².
    pub area: f32,
}

/// Bigger rocks split in two instead. Shown later in the frame: the match's end and leaving a
/// server despawn all rocks too, but by then the match has ended or the ships are gone as well,
/// so no view sees the spot.
fn note_crumbled_rock(
    trigger: On<Despawn<Asteroid>>,
    rocks: Query<(&AsteroidShape, &Position, &Rotation, &LinearVelocity)>,
    config: Res<AsteroidFieldConfig>,
    mut crumbled: MessageWriter<CrumbledRock>,
) {
    let Ok((shape, position, rotation, velocity)) = rocks.get(trigger.entity) else {
        return;
    };
    let area = shape.area();
    if area < config.crumble_area {
        crumbled.write(CrumbledRock {
            position: position.0 + *rotation * shape.centroid(),
            velocity: velocity.0,
            area,
        });
    }
}

/// Bits of rock are paler than its dust.
const SHARD_ALBEDO: Vec3 = Vec3::new(0.5, 0.45, 0.39);

/// More of everything the bigger the rock (`area` in m²). Nothing in it glows.
fn rock_look(area: f32) -> BreakupLook {
    BreakupLook {
        shards: Dust {
            count: 12.0 + 14.0 * area,
            albedo: SHARD_ALBEDO,
        },
        shard_scale: 1.0,
        motes: Dust {
            count: 24.0 + 36.0 * area,
            albedo: MOTE_ALBEDO,
        },
        cloud: Dust {
            count: 6.0 + 3.0 * area,
            albedo: HAZE_ALBEDO,
        },
        glow: None,
    }
}

/// Each burst once, in the views whose ship has line of sight to where the
/// rock was: to its middle or to where the cloud spreads on either side, as a surviving piece
/// right in front may hide the middle.
fn show_rock_dust(
    mut crumbled: MessageReader<CrumbledRock>,
    sight: LocalSight,
    ships: Query<&Position>,
    spatial: SpatialQuery,
    sections: Query<(), With<CrossSection>>,
    assets: Res<BreakupAssets>,
    hit_assets: Res<HitAssets>,
    mut commands: Commands,
) {
    for rock in crumbled.read() {
        let at = rock.position;
        let radius = (rock.area / std::f32::consts::PI).sqrt();
        let seeing = sight.layers_where(|view: &PlayerView| {
            ships.get(view.ship).is_ok_and(|ship| {
                let side = (at - ship.0).normalize_or_zero().perp() * (radius + CLOUD_SPREAD);
                [Vec2::ZERO, side, -side].into_iter().any(|offset| {
                    !blocked_by_cross_section(
                        &spatial,
                        &sections,
                        ship.0,
                        at + offset,
                        &SpatialQueryFilter::from_excluded_entities([view.ship]),
                    )
                })
            })
        });
        if seeing == RenderLayers::none() {
            continue;
        }
        spawn_burst(
            &mut commands,
            &assets,
            &hit_assets,
            &rock_look(rock.area),
            at,
            rock.velocity,
            radius,
            seeing,
        );
    }
}
