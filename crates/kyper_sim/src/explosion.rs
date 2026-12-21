//! Explosions: area damage plus an outward impulse, both falling off linearly to zero at
//! the blast radius. Shared by everything that blows up (mines, seekers, later
//! volatile rocks).
//!
//! - Solid bodies' cross-sections block the blast, so rocks are cover. An asteroid
//!   caught in it is damaged (and may split) like anything else with `Health`.
//! - An explosion is a short-lived entity rather than a message, so it replicates and the
//!   client can show it from replicated state (messages are re-emitted during rollback).
//!   It lights itself up: anyone with line of sight sees it (PLAN §7.3), nobody else does.

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::health::{Damage, Health};
use crate::light::{Exposure, Observable, blocked_by_cross_section};
use crate::match_loop::MatchState;
use crate::slice::CrossSection;
use crate::{SimSet, SimTick, is_authoritative};

/// How long (ticks) an explosion entity stays around after it went off: long enough to
/// replicate and to be seen, it does nothing after its first tick.
pub const EXPLOSION_TICKS: u64 = 32;

/// Strength of an explosion. Damage and impulse fall off linearly with the distance to
/// the nearest point of the body, reaching zero at `radius`.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Blast {
    pub radius: f32,
    /// Damage at the centre.
    pub damage: f32,
    /// Impulse (N·s) at the centre, pointing away from it.
    pub impulse: f32,
}

impl Blast {
    /// Share of the full damage and impulse at `distance`, 0..=1.
    pub fn falloff(&self, distance: f32) -> f32 {
        (1.0 - distance / self.radius).clamp(0.0, 1.0)
    }
}

#[derive(Component, Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(Observable, Exposure, DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Explosion {
    pub blast: Blast,
    /// Despawned at this tick.
    pub until_tick: u64,
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Explosion>().add_systems(
        FixedUpdate,
        // After the detonations, so it applies explosions spawned this tick.
        (apply_explosions, expire_explosions)
            .in_set(SimSet::Destruction)
            .after(crate::mine::detonate_mines)
            .after(crate::seeker::detonate_seekers)
            .run_if(is_authoritative),
    );
}

/// Spawn an explosion. It takes effect in the same tick, if spawned before `Destruction`
/// ends, otherwise in the next.
/// `set_off_by` is whose shot it is (a grenade's), to credit its damage to; `None` for
/// a hazard's (a mine's, a seeker's).
pub fn spawn_explosion(
    commands: &mut Commands,
    tick: SimTick,
    blast: Blast,
    at: Vec2,
    set_off_by: Option<Entity>,
) -> Entity {
    let until_tick = tick.0 + EXPLOSION_TICKS;
    let mut explosion = commands.spawn((
        Name::new("Explosion"),
        Explosion { blast, until_tick },
        // Lit by its own flash for as long as it lasts.
        Exposure { until_tick },
        Position(at),
        Transform::from_translation(at.extend(0.0)),
    ));
    if let Some(shooter) = set_off_by {
        explosion.insert(SetOffBy(shooter));
    }
    explosion.id()
}

/// Whose shot an explosion is: its damage is credited to them. Only the authority, which
/// applies explosions, needs it, so it doesn't replicate.
#[derive(Component, Debug, Clone, Copy)]
pub(crate) struct SetOffBy(Entity);

pub(crate) fn apply_explosions(
    explosions: Query<(Entity, &Explosion, &Position, Option<&SetOffBy>), Added<Explosion>>,
    spatial: SpatialQuery,
    sections: Query<(), With<CrossSection>>,
    mut bodies: Query<(
        &Collider,
        &Position,
        &Rotation,
        &RigidBody,
        Has<Health>,
        Forces,
    )>,
    mut damage: MessageWriter<Damage>,
) {
    for (explosion, Explosion { blast, .. }, centre, set_off_by) in &explosions {
        let source = set_off_by.map_or(explosion, |SetOffBy(shooter)| *shooter);
        let centre = centre.0;
        let reach = Collider::circle(blast.radius);
        let caught =
            spatial.shape_intersections(&reach, centre, 0.0, &SpatialQueryFilter::default());
        for target in caught {
            let Ok((collider, position, rotation, body, has_health, mut forces)) =
                bodies.get_mut(target)
            else {
                continue;
            };
            // Measured to the nearest point, so big rocks are hit where the blast reaches them.
            let (nearest, inside) = collider.project_point(position.0, *rotation, centre, true);
            let falloff = blast.falloff(if inside {
                0.0
            } else {
                nearest.distance(centre)
            });
            if falloff <= 0.0
                || blocked_by_cross_section(
                    &spatial,
                    &sections,
                    centre,
                    nearest,
                    &SpatialQueryFilter::from_excluded_entities([target]),
                )
            {
                continue;
            }
            let direction = (nearest - centre)
                .try_normalize()
                .unwrap_or_else(|| (position.0 - centre).normalize_or(Vec2::X));
            if body.is_dynamic() {
                forces.apply_linear_impulse_at_point(direction * blast.impulse * falloff, nearest);
            }
            if has_health {
                damage.write(Damage {
                    target,
                    amount: blast.damage * falloff,
                    point: nearest,
                    direction,
                    source: Some(source),
                });
            }
        }
    }
}

fn expire_explosions(
    mut commands: Commands,
    tick: Res<SimTick>,
    explosions: Query<(Entity, &Explosion)>,
) {
    for (entity, explosion) in &explosions {
        if tick.0 >= explosion.until_tick {
            commands.entity(entity).despawn();
        }
    }
}
