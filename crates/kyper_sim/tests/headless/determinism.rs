//! The same seed plays out the same.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

#[test]
fn same_seed_same_world() {
    let positions = |seed| {
        let mut app = match_app(MatchSettings {
            ai_count: 0,
            seed: Some(seed),
            ..default()
        });
        app.update();
        let mut q = app
            .world_mut()
            .query_filtered::<&Transform, With<Asteroid>>();
        let mut v: Vec<_> = q
            .iter(app.world())
            .map(|t| t.translation.truncate())
            .collect();
        v.sort_by(|a, b| a.x.total_cmp(&b.x));
        v
    };
    assert_eq!(positions(1), positions(1));
    assert_ne!(positions(1), positions(2));
}

#[test]
fn same_seed_same_fog() {
    let clouds = |seed| {
        let mut app = match_app(MatchSettings {
            ai_count: 0,
            seed: Some(seed),
            ..default()
        });
        app.update();
        let mut q = app.world_mut().query::<&FogCloud>();
        q.iter(app.world()).cloned().collect::<Vec<_>>()
    };
    let first = clouds(1);
    assert!(
        (2..=3).contains(&first.len()),
        "two or three clouds, got {}",
        first.len()
    );
    assert_eq!(first, clouds(1));
    assert_ne!(first, clouds(2));
}

/// What else the app has spawned shifts the archetypes' ids, and with them the order a query
/// gives the rocks in. It must not shift the fog.
#[test]
fn same_seed_same_fog_whatever_the_archetypes() {
    #[derive(Component)]
    struct Other<const NUMBER: usize>;

    let clouds = |spawn_others: fn(&mut World)| {
        let mut app = match_app(MatchSettings {
            ai_count: 0,
            seed: Some(6),
            ..default()
        });
        spawn_others(app.world_mut());
        app.update();
        let mut q = app.world_mut().query::<&FogCloud>();
        q.iter(app.world()).cloned().collect::<Vec<_>>()
    };
    let first = clouds(|_| {});
    let others: [fn(&mut World); 4] = [
        |world| {
            world.spawn(Other::<0>);
        },
        |world| {
            world.spawn(Other::<0>);
            world.spawn(Other::<1>);
        },
        |world| {
            world.spawn(Other::<0>);
            world.spawn(Other::<1>);
            world.spawn(Other::<2>);
        },
        |world| {
            world.spawn(Other::<0>);
            world.spawn(Other::<1>);
            world.spawn(Other::<2>);
            world.spawn(Other::<3>);
        },
    ];
    for spawn_others in others {
        assert_eq!(first, clouds(spawn_others));
    }
}

#[test]
fn matches_with_the_same_seed_start_identically() {
    let mut app = match_app(MatchSettings {
        ai_count: 2,
        seed: Some(5),
        ..default()
    });
    // Play to a tick count rather than a frame count: the fixed timestep's leftover time
    // carries over between matches, so the frame a tick lands on can shift.
    let play = |app: &mut App| {
        app.update();
        while app.world().resource::<SimTick>().0 < 30 {
            app.update();
        }
        assert_eq!(match_state(app), MatchState::Running);
        (*app.world().resource::<SimTick>(), world_snapshot(app))
    };
    let first = play(&mut app);
    assert_eq!(
        first.1.iter().filter(|(ship, _)| *ship).count(),
        2,
        "AI ships spawn"
    );

    app.world_mut()
        .resource_mut::<NextState<MatchState>>()
        .set(MatchState::Idle);
    app.update();
    assert!(
        world_snapshot(&mut app).is_empty(),
        "match entities despawn with the match"
    );
    let ticks = *app.world().resource::<SimTick>();
    app.update();
    assert_eq!(
        *app.world().resource::<SimTick>(),
        ticks,
        "no ticks between matches"
    );

    start_match(&mut app);
    assert_eq!(play(&mut app), first);
}

/// Systems that touch the same data must run in a fixed order, or each app's schedule picks
/// one and same-seed matches (and server and client) drift apart.
#[test]
fn fixed_update_systems_run_in_a_fixed_order() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, SimPlugin::default()));
    app.edit_schedule(FixedUpdate, |schedule| {
        schedule.set_build_settings(bevy::ecs::schedule::ScheduleBuildSettings {
            ambiguity_detection: bevy::ecs::schedule::LogLevel::Error,
            ..default()
        });
    });
    app.finish();
    app.cleanup();
    app.world_mut().run_schedule(FixedUpdate);
}
