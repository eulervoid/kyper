//! Effects that start once per shot: its sound and muzzle flash.
//!
//! A network client spawns a predicted shot again on each rollback replay that reaches its
//! fire tick (`kyper_net::shots`), so `Add<Projectile>` fires several times for the same
//! shot. [`ShotFired`] fires once per shot, the first time any of its copies is added.
//! What lives on the shot entity itself (its mesh and light) still goes with `Add`.

use bevy::platform::collections::HashSet;
use bevy::prelude::*;
use kyper_sim::{TICK_HZ, prelude::*};

/// A shot no copy of which was added before. Not one of a shooter the client isn't sent: that
/// comes into sight in mid-flight, and it was fired elsewhere, unseen and unheard.
#[derive(EntityEvent, Debug)]
pub struct ShotFired {
    pub entity: Entity,
}

/// How long a shot is remembered, in ticks: well past the last rollback that can spawn it
/// again, which ends when the server's copy arrives.
const REMEMBER_TICKS: u64 = 2 * TICK_HZ as u64;

/// The shots fired lately, by `(Projectile::shooter, Projectile::fired_tick)`.
#[derive(Resource, Default)]
struct FiredShots(HashSet<(Entity, u64)>);

/// New shots whose shooter wasn't here when they arrived. It may follow in the same message.
#[derive(Resource, Default)]
struct ShotsWithoutShooter(Vec<Entity>);

pub fn plugin(app: &mut App) {
    app.init_resource::<FiredShots>()
        .init_resource::<ShotsWithoutShooter>()
        .add_observer(fire_new_shot)
        .add_systems(Update, fire_shots_of_arrived_shooters);
}

fn fire_new_shot(
    add: On<Add<Projectile>>,
    projectiles: Query<&Projectile>,
    shooters: Query<(), With<Observable>>,
    tick: Res<SimTick>,
    mut fired: ResMut<FiredShots>,
    mut without_shooter: ResMut<ShotsWithoutShooter>,
    mut commands: Commands,
) {
    let Ok(projectile) = projectiles.get(add.entity) else {
        return;
    };
    // Both ways: the tick starts over with each match.
    fired
        .0
        .retain(|(_, fired_tick)| fired_tick.abs_diff(tick.0) <= REMEMBER_TICKS);
    if !fired.0.insert((projectile.shooter, projectile.fired_tick)) {
        return;
    }
    if shooters.contains(projectile.shooter) {
        commands.trigger(ShotFired { entity: add.entity });
    } else {
        without_shooter.0.push(add.entity);
    }
}

fn fire_shots_of_arrived_shooters(
    mut without_shooter: ResMut<ShotsWithoutShooter>,
    projectiles: Query<&Projectile>,
    shooters: Query<(), With<Observable>>,
    mut commands: Commands,
) {
    if without_shooter.0.is_empty() {
        return;
    }
    for shot in without_shooter.0.drain(..) {
        if projectiles
            .get(shot)
            .is_ok_and(|projectile| shooters.contains(projectile.shooter))
        {
            commands.trigger(ShotFired { entity: shot });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot(shooter: Entity, fired_tick: u64) -> Projectile {
        Projectile {
            shooter,
            fired_tick,
            expires_tick: fired_tick + 64,
            kind: ProjectileKind::Bolt,
            payload: Payload::Impact {
                damage: 1.0,
                impulse: 0.0,
            },
        }
    }

    #[derive(Resource, Default)]
    struct Fired(usize);

    #[test]
    fn a_shot_spawned_again_fires_once() {
        let mut app = App::new();
        app.init_resource::<SimTick>()
            .init_resource::<Fired>()
            .add_plugins(plugin);
        app.add_observer(|_: On<ShotFired>, mut fired: ResMut<Fired>| fired.0 += 1);
        let shooter = app.world_mut().spawn(Observable).id();
        let other = app.world_mut().spawn(Observable).id();

        // A rollback replay spawns it again, after the first copy was dropped.
        let first = app.world_mut().spawn(shot(shooter, 10)).id();
        app.world_mut().despawn(first);
        app.world_mut().spawn(shot(shooter, 10));
        assert_eq!(app.world().resource::<Fired>().0, 1);

        app.world_mut().spawn(shot(shooter, 11));
        app.world_mut().spawn(shot(other, 10));
        assert_eq!(
            app.world().resource::<Fired>().0,
            3,
            "other ticks and shooters are other shots"
        );
    }

    /// A shot that comes into sight in mid-flight, its shooter unknown, wasn't fired there; one
    /// that arrives together with its shooter was.
    #[test]
    fn a_shot_without_its_shooter_was_not_fired_here() {
        let mut app = App::new();
        app.init_resource::<SimTick>()
            .init_resource::<Fired>()
            .add_plugins(plugin);
        app.add_observer(|_: On<ShotFired>, mut fired: ResMut<Fired>| fired.0 += 1);
        let [unknown, arriving] = [(); 2].map(|_| app.world_mut().spawn_empty().id());
        app.world_mut().spawn(shot(unknown, 10));
        app.world_mut().spawn(shot(arriving, 10));
        app.world_mut().entity_mut(arriving).insert(Observable);
        app.update();
        app.world_mut().entity_mut(unknown).insert(Observable);
        app.update();
        assert_eq!(app.world().resource::<Fired>().0, 1);
    }
}
