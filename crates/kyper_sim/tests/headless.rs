//! The simulation must run without any rendering or windowing (future dedicated server).

use std::time::Duration;

use bevy::{prelude::*, time::TimeUpdateStrategy};
use kyper_sim::prelude::*;

fn headless_app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, SimPlugin::default()))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / kyper_sim::TICK_HZ,
        )));
    app.finish();
    app.cleanup();
    app
}

#[test]
fn ship_thrusts_and_turns_headless() {
    let mut app = headless_app();
    let config = app.world().resource::<ShipConfig>().clone();
    let ship = {
        let mut commands = app.world_mut().commands();
        spawn_ship(&mut commands, &config, Vec2::ZERO)
    };
    app.world_mut().flush();

    // Thrust right, aim right.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        thrust: Vec2::X,
        aim: Vec2::X,
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }

    let tf = app.world().get::<Transform>(ship).unwrap();
    assert!(tf.translation.x > 0.5, "ship should have moved right: {:?}", tf.translation);
    let heading = (tf.rotation * Vec3::Y).truncate();
    assert!(heading.angle_to(Vec2::X).abs() < 0.2, "ship should face right: {heading:?}");

    let asteroids = app.world_mut().query::<&Asteroid>().iter(app.world()).count();
    assert!(asteroids > 20, "asteroid field should spawn, got {asteroids}");
}

#[test]
fn same_seed_same_world() {
    let positions = |seed| {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin, SimPlugin { seed }));
        app.update();
        let mut q = app.world_mut().query_filtered::<&Transform, With<Asteroid>>();
        let mut v: Vec<_> = q.iter(app.world()).map(|t| t.translation.truncate()).collect();
        v.sort_by(|a, b| a.x.total_cmp(&b.x));
        v
    };
    assert_eq!(positions(1), positions(1));
    assert_ne!(positions(1), positions(2));
}
