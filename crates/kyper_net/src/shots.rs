//! Shots over the network. Every client predicts every shot it can: its own, and rival ships'
//! from their rebroadcast inputs. The predicted shot is pre-spawned, and the server's copy takes
//! it over: lightyear matches the two by `shot_hash`.
//!
//! Lightyear's pre-spawning does most of the work: a rollback despawns the unmatched shots fired
//! after the tick it rewinds to, and the replay fires them again. On a client this module adds:
//! - Ended shots are hidden, not despawned, so a rollback can bring them back (`HiddenShot`).
//! - Shots taken over by the server's copy aren't despawned by a rollback (the replay's copy
//!   couldn't be matched again); they are hidden until the replay fires them again.
//! - Shots the server never fired are dropped once its replication has passed their fire tick.
//! - A shot fired here whose server's copy is already here is a `DuplicateShot`, dropped before
//!   it moves.
//!
//! A shot is fired once per rollback replay that reaches its fire tick, so `Add<Projectile>`
//! fires more than once for the same shot. `Projectile::shooter` and `Projectile::fired_tick`
//! stay the same across those spawns.

use std::hash::{Hash, Hasher};

use avian2d::prelude::*;
use bevy::prelude::*;
use bevy_replicon::shared::server_entity_map::ServerEntityMap;
use kyper_sim::is_authoritative;
use kyper_sim::prelude::*;
use lightyear::prelude::*;
use lightyear_replication::prespawn::PreSpawnedReceiver;

/// The pre-spawn hash of a shot: its fire tick, its shooter as the server knows it, and what
/// fired it.
fn shot_hash(shot: &Projectile, shooter_on_server: Entity) -> u64 {
    let mut hasher = std::hash::DefaultHasher::new();
    (
        shot.fired_tick,
        shooter_on_server.to_bits(),
        shot.kind.source(),
    )
        .hash(&mut hasher);
    hasher.finish()
}

/// Server: shots are predicted everywhere and matched with the clients' pre-spawned copies.
/// The game has both lightyear plugins, so this must not run while it is a client: it would
/// overwrite the hash `prespawn_shot` gives the shot with one no server's copy has.
pub(crate) fn replicate_shot(
    trigger: On<Add<Projectile>>,
    shots: Query<&Projectile>,
    mut commands: Commands,
) {
    let Ok(shot) = shots.get(trigger.entity) else {
        return;
    };
    commands.entity(trigger.entity).insert((
        Replicate::to_clients(NetworkTarget::All),
        PredictionTarget::to_clients(NetworkTarget::All),
        PreSpawned::new(shot_hash(shot, shot.shooter)),
    ));
}

/// Client: an app with both lightyear plugins (the game) only runs this while it is a client.
pub(crate) fn client_plugin(app: &mut App) {
    app.add_observer(prespawn_shot)
        .add_observer(end_shot)
        .add_systems(
            PreUpdate,
            (
                keep_matched_shots.before(RollbackSystems::Check),
                rewind_shots
                    .after(RollbackSystems::RemoveDisable)
                    .before(RollbackSystems::Prepare),
                drop_unfired_shots.after(PredictionSystems::Rollback),
            )
                .run_if(not(is_authoritative)),
        )
        // Shots are fired in the sets before, and move and hit in `Projectiles`.
        .add_systems(
            FixedUpdate,
            drop_duplicate_shots
                .after(SimSet::Beams)
                .before(SimSet::Projectiles),
        );
}

/// A shot fired here that isn't needed, because the server's copy is already here or can't
/// come. `Add<Projectile>` observers run in no fixed order and insert into the shot, so
/// `prespawn_shot` can't despawn it itself; `drop_duplicate_shots` does, on the same tick.
#[derive(Component, Debug)]
struct DuplicateShot;

fn drop_duplicate_shots(shots: Query<Entity, With<DuplicateShot>>, mut commands: Commands) {
    for shot in &shots {
        commands.entity(shot).despawn();
    }
}

/// Why a client hides a shot (with lightyear's `PredictionDisable`) instead of despawning it.
///
/// The body is disabled for avian too: avian doesn't know `PredictionDisable` and would lose
/// track of the body's solver slot when the hidden shot is despawned.
#[derive(Component, Debug, Clone, Copy)]
enum HiddenShot {
    /// It hit something or expired on this tick. A rollback to before it lets the replay decide
    /// again; so does any rollback if it is the server's copy, which the server still has
    /// flying. The server's despawn, or lightyear's cleanup of an unmatched pre-spawned
    /// entity, removes it for good.
    Ended { at: Tick },
    /// The server's copy, and a rollback rewound to before its fire tick: hidden until the
    /// replay fires it again.
    AwaitingRefire,
}

fn hide(commands: &mut Commands, shot: Entity, hidden: HiddenShot) {
    commands
        .entity(shot)
        .insert((hidden, RigidBodyDisabled))
        .prediction_despawn();
}

fn unhide(commands: &mut Commands, shot: Entity) {
    commands
        .entity(shot)
        .remove::<(HiddenShot, RigidBodyDisabled, PredictionDisable)>();
}

/// A shot the sim fired here is pre-spawned. If the server's copy is already here, the new one
/// is dropped: a rival's input arrived after the server's copy, or a replay fired a shot that
/// was already taken over (which then takes the replay's state). One that arrived from the
/// server, which this client didn't predict, gets its body.
fn prespawn_shot(
    trigger: On<Add<Projectile>>,
    shots: Query<(Entity, &Projectile, Has<Remote>, Option<&HiddenShot>), Allow<PredictionDisable>>,
    bodies: Query<(&Position, &Rotation, &LinearVelocity)>,
    // Taken out of the world while replicon applies replication, so missing for shots
    // from the server.
    entity_map: Option<Res<ServerEntityMap>>,
    role: Res<SimRole>,
    mut commands: Commands,
) {
    if role.is_authoritative() {
        return;
    }
    let Ok((entity, shot, remote, _)) = shots.get(trigger.entity) else {
        return;
    };
    let Some(entity_map) = entity_map.filter(|_| !remote) else {
        commands.entity(entity).insert(RigidBody::Kinematic);
        return;
    };
    let server_copy = shots.iter().find(|(other, other_shot, ..)| {
        *other != entity
            && other_shot.shooter == shot.shooter
            && other_shot.fired_tick == shot.fired_tick
            && other_shot.kind.source() == shot.kind.source()
    });
    match (server_copy, entity_map.to_server().get(&shot.shooter)) {
        (Some((copy, _, _, Some(HiddenShot::AwaitingRefire))), _) => {
            if let Ok((position, rotation, velocity)) = bodies.get(entity) {
                commands
                    .entity(copy)
                    .insert((*position, *rotation, *velocity));
            }
            unhide(&mut commands, copy);
            commands.entity(entity).insert(DuplicateShot);
        }
        (Some(_), _) => {
            commands.entity(entity).insert(DuplicateShot);
        }
        (None, Some(&shooter_on_server)) => {
            commands
                .entity(entity)
                .insert(PreSpawned::new(shot_hash(shot, shooter_on_server)));
        }
        // A shooter the server doesn't know can't have a server copy to match.
        (None, None) => {
            commands.entity(entity).insert(DuplicateShot);
        }
    }
}

fn end_shot(
    ended: On<ShotEnded>,
    timeline: Res<LocalTimeline>,
    role: Res<SimRole>,
    mut commands: Commands,
) {
    if role.is_authoritative() {
        return;
    }
    hide(
        &mut commands,
        ended.entity,
        HiddenShot::Ended {
            at: timeline.tick(),
        },
    );
}

/// Lightyear despawns a matched pre-spawned entity when a rollback rewinds to before its spawn,
/// and the replay's copy can't be matched again, so the server's copy would no longer reach
/// the client. Shots are kept out of that list; `rewind_shots` hides them instead.
fn keep_matched_shots(
    mut receiver: ResMut<PreSpawnedReceiver>,
    shots: Query<(), (With<Projectile>, Allow<PredictionDisable>)>,
) {
    receiver
        .matched_prespawn_spawn_tick_to_entities
        .retain(|(_, entity)| !shots.contains(*entity));
}

/// On a rollback, after lightyear has lifted every `PredictionDisable`: the server's copies of
/// shots fired during the replay wait for it to fire them again, the server's copies of ended
/// shots come back, and unmatched shots that ended before the replay starts stay hidden.
fn rewind_shots(
    prediction: Res<PredictionManager>,
    shots: Query<(Entity, &Projectile, Has<Remote>, Option<&HiddenShot>), Allow<PredictionDisable>>,
    mut commands: Commands,
) {
    let Some(start) = prediction.get_rollback_start_tick() else {
        return;
    };
    for (entity, shot, remote, hidden) in &shots {
        // The replay runs the ticks after `start`.
        let fired_in_replay = Tick(shot.fired_tick as u32) - start > 0;
        match (remote, fired_in_replay, hidden) {
            (true, true, _) => hide(&mut commands, entity, HiddenShot::AwaitingRefire),
            // Lightyear has despawned it; the replay fires it again.
            (false, true, _) => {}
            // The server's copy is still here, so the server had it flying at `start`, even
            // if it ended here before (a hit the server didn't see). The replay decides again.
            (true, false, Some(HiddenShot::Ended { .. })) => unhide(&mut commands, entity),
            (false, false, Some(HiddenShot::Ended { at })) if *at - start > 0 => {
                unhide(&mut commands, entity)
            }
            (_, false, Some(&hidden)) => hide(&mut commands, entity, hidden),
            (_, false, None) => {}
        }
    }
}

/// A pre-spawned shot still without the server's copy once the server's replication up to its
/// fire tick has arrived: the server never fired it (the ship was already dead, say), or it
/// ended before it was replicated. A rollback only drops the shots fired after the tick it
/// rewinds to, which misses those fired before the confirmed tick.
fn drop_unfired_shots(
    checkpoints: Res<ReplicationCheckpointMap>,
    shots: Query<
        (Entity, &Projectile),
        (With<PreSpawned>, Without<Remote>, Allow<PredictionDisable>),
    >,
    mut commands: Commands,
) {
    let Some(confirmed) = checkpoints.last_confirmed_tick() else {
        return;
    };
    for (entity, shot) in &shots {
        // Ticks wrap; `SimTick` follows lightyear's tick.
        if Tick(shot.fired_tick as u32) - confirmed < 0 {
            commands.entity(entity).despawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Component)]
    struct Looks;

    #[test]
    fn a_duplicate_shot_outlives_its_observers_and_is_dropped() {
        let mut app = App::new();
        app.insert_resource(SimRole::Client)
            .init_resource::<ServerEntityMap>()
            .add_observer(prespawn_shot)
            .add_systems(Update, drop_duplicate_shots);
        // Observers run in no fixed order: with this many, some run after `prespawn_shot`.
        for _ in 0..16 {
            app.add_observer(|add: On<Add<Projectile>>, mut commands: Commands| {
                commands.entity(add.entity).insert(Looks);
            });
        }
        let shooter = app.world_mut().spawn_empty().id();
        let shot = || Projectile {
            shooter,
            fired_tick: 10,
            expires_tick: 74,
            kind: ProjectileKind::Bolt,
            payload: Payload::Impact {
                damage: 1.0,
                impulse: 0.0,
            },
        };
        let server_copy = app.world_mut().spawn((shot(), Remote)).id();

        let duplicate = app.world_mut().spawn(shot()).id();
        assert!(app.world().entity(duplicate).contains::<Looks>());
        app.update();

        assert!(app.world().get_entity(duplicate).is_err());
        assert!(app.world().get_entity(server_copy).is_ok());
    }
}
