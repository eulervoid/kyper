//! What a network client's sim predicts, and what it leaves to the server.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// A network client predicts without `SimRng`: a rollback doesn't restore it, so nothing it
/// runs may draw from it. Firing at a rock, calling a transport and salvaging run every
/// predicted system that sits next to an authoritative, random one.
#[test]
fn client_predicts_without_the_rng() {
    let mut app = client_app();
    assert!(!app.world().contains_resource::<SimRng>());

    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 15.0), 2.0);
    let config = app.world().resource::<SalvageConfig>().clone();
    let derelict = kyper_sim::salvage::derelict_bundle(
        &mut SimRng::from_seed(1),
        &config,
        &ModuleConfig::default(),
        DerelictKind::Satellite,
        Vec2::new(0.0, -3.0),
        0.0,
    );
    app.world_mut().spawn(derelict);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        beacon: true,
        attach: true,
        ..default()
    });
    let beacon_ticks = app.world().resource::<TransportConfig>().beacon_hold_ticks;
    for _ in 0..beacon_ticks + 10 {
        app.update();
    }

    let health = app.world().get::<Health>(rock).unwrap();
    assert!(health.current < health.max, "the client predicts the hits");
    let transports = app
        .world_mut()
        .query::<&Transport>()
        .iter(app.world())
        .count();
    assert_eq!(transports, 0, "clients wait for the server's transport");
}

/// Breaks are the server's, so a client keeps a towed rock its prediction destroyed until
/// the pieces arrive; its beam lets go of it right away, as the server's does.
#[test]
fn client_beam_lets_go_of_a_rock_its_prediction_destroyed() {
    let mut app = client_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 0.6);
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        ..default()
    });
    for _ in 0..3 {
        app.update();
    }
    assert!(matches!(
        app.world().get::<TractorBeam>(ship),
        Some(TractorBeam::Attached { .. })
    ));

    hit(&mut app, rock, 1000.0);
    for _ in 0..3 {
        app.update();
    }
    assert!(
        app.world().get_entity(rock).is_ok(),
        "the client doesn't break rocks"
    );
    assert_eq!(
        app.world().get::<TractorBeam>(ship),
        Some(&TractorBeam::Broken)
    );
}

/// A client never despawns what it predicts (shots aside, `kyper_net::shots`): a rollback
/// restores components but not entities, so a despawn the server didn't make would lose the
/// entity on that client for good. It waits for the server's despawn instead: a pickup it
/// takes stays, a mine stays armed past its delay, shot-down drones stay.
#[test]
fn client_leaves_despawns_to_the_server() {
    let mut app = client_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let pickup = spawn_test_pickup(&mut app, Vec2::new(0.0, 3.0), test_substances(4));
    let mine = spawn_test_mine(&mut app, Vec2::new(2.0, 0.0));
    let seeker = spawn_test_seeker(&mut app, Vec2::new(0.0, 40.0));
    let grappler = spawn_test_grappler(&mut app, Vec2::new(0.0, -40.0));
    app.update();
    hit(&mut app, seeker, 1000.0);
    hit(&mut app, grappler, 1000.0);
    beam_pickup(&mut app, ship, pickup);
    tap_take(&mut app, ship, pickup);
    let arm_ticks = app.world().resource::<MineConfig>().arm_ticks;
    for _ in 0..arm_ticks + 10 {
        app.update();
    }

    assert!(
        matches!(app.world().get::<Mine>(mine), Some(Mine::Armed { .. })),
        "the client predicts arming"
    );
    for (name, entity) in [
        ("pickup", pickup),
        ("mine", mine),
        ("seeker", seeker),
        ("grappler", grappler),
    ] {
        assert!(
            app.world().get_entity(entity).is_ok(),
            "the client despawned the {name}"
        );
    }
    assert_eq!(held_substances(&app, ship), 4, "the client predicts taking");
}
