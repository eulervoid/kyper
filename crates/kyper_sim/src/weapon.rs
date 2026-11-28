//! Ship gun and projectiles.
//!
//! Projectiles are collider-less kinematic bodies (so Avian moves and interpolates them) that
//! raycast ahead each tick to find hits. This is cheap, can't tunnel, and is easy to predict
//! over the network later.

use avian2d::prelude::*;
use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::match_loop::MatchState;
use crate::health::Damage;
use crate::input::ShipInput;
use crate::ship::{Ship, ShipInactive, Turret};
use crate::{SimRole, SimSet, SimTick};

#[derive(Resource, Reflect, Debug, Clone)]
#[reflect(Resource)]
pub struct WeaponConfig {
    /// Ticks between shots (64 ticks = 1 s).
    pub cooldown_ticks: u32,
    /// Projectile speed relative to the ship (m/s).
    pub muzzle_speed: f32,
    pub damage: f32,
    /// Impulse pushing the ship backwards per shot (N·s).
    pub recoil_impulse: f32,
    /// Impulse applied to whatever is hit (N·s).
    pub hit_impulse: f32,
    pub lifetime_ticks: u32,
    /// Distance from the ship centre where projectiles spawn.
    pub muzzle_offset: f32,
}

impl Default for WeaponConfig {
    fn default() -> Self {
        Self {
            cooldown_ticks: 8,
            muzzle_speed: 60.0,
            damage: 10.0,
            recoil_impulse: 0.6,
            hit_impulse: 4.0,
            lifetime_ticks: 90,
            // Just past the hull's farthest point (the nose corners, 1.44 m out).
            muzzle_offset: 1.6,
        }
    }
}

#[derive(Component, Reflect, Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct Gun {
    pub next_fire_tick: u64,
}

/// A shot in flight. `shooter` and `fired_tick` identify it: a shooter fires at most once
/// per tick, and both are the same wherever the shot is simulated (server, predicting clients,
/// a rollback replaying the tick).
#[derive(Component, Reflect, Debug, Clone, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[require(DespawnOnExit<MatchState> = DespawnOnExit(MatchState::Running))]
pub struct Projectile {
    #[entities]
    pub shooter: Entity,
    pub fired_tick: u64,
    pub expires_tick: u64,
    pub damage: f32,
}

/// A shot hit something or ran out of time. The authoritative side despawns it. A networked
/// client leaves that to the netcode, which keeps the shot around in case a rollback replays
/// the tick and the shot flies on.
#[derive(EntityEvent, Debug)]
pub struct ShotEnded {
    pub entity: Entity,
}

pub(crate) fn plugin(app: &mut App) {
    app.add_observer(despawn_ended_shot)
        .register_type::<WeaponConfig>()
        .register_type::<Gun>()
        .register_type::<Projectile>()
        .init_resource::<WeaponConfig>()
        .add_systems(FixedUpdate, fire_guns.in_set(SimSet::Control).after(crate::ship::turn_turrets))
        .add_systems(FixedUpdate, projectile_hits.in_set(SimSet::Projectiles));
}

pub(crate) fn fire_guns(
    mut commands: Commands,
    tick: Res<SimTick>,
    config: Res<WeaponConfig>,
    mut ships: Query<(Entity, &ShipInput, &Turret, &mut Gun, Forces), (With<Ship>, Without<ShipInactive>)>,
) {
    for (entity, input, turret, mut gun, mut forces) in &mut ships {
        if !input.fire || tick.0 < gun.next_fire_tick {
            continue;
        }
        gun.next_fire_tick = tick.0 + config.cooldown_ticks as u64;

        // The gun sits on the turret; the recoil pushes the whole body (through its centre,
        // so it doesn't spin the hull).
        let barrel = turret.direction();
        let position = forces.position() + barrel * config.muzzle_offset;
        let velocity = forces.linear_velocity() + barrel * config.muzzle_speed;

        spawn_projectile(&mut commands, *tick, &config, entity, position, velocity);
        forces.apply_linear_impulse(-barrel * config.recoil_impulse);
    }
}

/// A projectile from `shooter`, which it can't hit.
pub(crate) fn spawn_projectile(
    commands: &mut Commands,
    tick: SimTick,
    config: &WeaponConfig,
    shooter: Entity,
    position: Vec2,
    velocity: Vec2,
) {
    let angle = Vec2::Y.angle_to(velocity);
    commands.spawn((
        Name::new("Projectile"),
        Projectile {
            shooter,
            fired_tick: tick.0,
            expires_tick: tick.0 + config.lifetime_ticks as u64,
            damage: config.damage,
        },
        RigidBody::Kinematic,
        LinearVelocity(velocity),
        Position(position),
        Rotation::radians(angle),
        Transform::from_translation(position.extend(0.0)).with_rotation(Quat::from_rotation_z(angle)),
    ));
}

fn projectile_hits(
    mut commands: Commands,
    tick: Res<SimTick>,
    time: Res<Time>,
    config: Res<WeaponConfig>,
    spatial: SpatialQuery,
    projectiles: Query<(Entity, &Projectile, &Position, &LinearVelocity)>,
    mut bodies: Query<(&RigidBody, Forces), Without<Projectile>>,
    mut damage: MessageWriter<Damage>,
) {
    let dt = time.delta_secs();
    for (entity, projectile, position, velocity) in &projectiles {
        if tick.0 >= projectile.expires_tick {
            commands.trigger(ShotEnded { entity });
            continue;
        }
        let Ok(direction) = Dir2::new(velocity.0) else {
            continue;
        };
        let step = velocity.length() * dt;
        let filter = SpatialQueryFilter::from_excluded_entities([projectile.shooter]);
        let Some(hit) = spatial.cast_ray(position.0, direction, step, true, &filter) else {
            continue;
        };

        let point = position.0 + *direction * hit.distance;
        if let Ok((body, mut forces)) = bodies.get_mut(hit.entity)
            && body.is_dynamic()
        {
            forces.apply_linear_impulse_at_point(*direction * config.hit_impulse, point);
        }
        damage.write(Damage {
            target: hit.entity,
            amount: projectile.damage,
            point,
            direction: *direction,
            source: Some(projectile.shooter),
        });
        commands.trigger(ShotEnded { entity });
    }
}

fn despawn_ended_shot(ended: On<ShotEnded>, role: Res<SimRole>, mut commands: Commands) {
    if role.is_authoritative() {
        commands.entity(ended.entity).despawn();
    }
}
