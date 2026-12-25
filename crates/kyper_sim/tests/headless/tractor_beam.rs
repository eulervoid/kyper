//! The tractor beam on rocks.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

#[test]
fn beam_reels_in_small_rock() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 0.6);
    app.update();

    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        reel: 1.0,
        ..default()
    });
    for _ in 0..3 {
        app.update();
    }
    assert!(
        matches!(app.world().get::<TractorBeam>(ship), Some(TractorBeam::Attached { target, .. }) if *target == rock),
        "beam should latch onto the rock: {:?}",
        app.world().get::<TractorBeam>(ship)
    );
    let rock_start = pos(&app, rock);
    for _ in 0..128 {
        app.update();
    }
    let gap = pos(&app, rock).distance(pos(&app, ship));
    assert!(gap < 6.0, "rock should be reeled close, gap {gap}");
    assert_eq!(
        shield(&app, ship),
        100.0,
        "the catch doesn't hurt its own ship"
    );
    assert!(
        pos(&app, rock).distance(rock_start) > 3.0,
        "light rock should move a lot"
    );
}

#[test]
fn beam_pulls_ship_to_big_rock() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 25.0), 10.0);
    app.update();
    let rock_start = pos(&app, rock);

    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        reel: 1.0,
        ..default()
    });
    for _ in 0..128 {
        app.update();
    }
    assert!(
        pos(&app, ship).y > 5.0,
        "ship should be pulled towards the rock: {:?}",
        pos(&app, ship)
    );
    let rock_moved = pos(&app, rock).distance(rock_start);
    assert!(
        rock_moved < 0.5,
        "heavy rock should barely move, moved {rock_moved}"
    );
}

#[test]
fn beam_snaps_under_overload() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<BeamConfig>().ship_max_force = 2500.0;
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 8.0);
    app.update();

    // Latch, then thrust away at full power (15 kN > 2.5 kN max rope force).
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        ..default()
    });
    app.update();
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        steering: Steering::Absolute { thrust: -Vec2::Y },
        ..default()
    });
    let mut states = Vec::new();
    for _ in 0..256 {
        app.update();
        let state = *app.world().get::<TractorBeam>(ship).unwrap();
        let tag = format!("{:?}", std::mem::discriminant(&state));
        if states
            .last()
            .map(|(t, _): &(String, TractorBeam)| t != &tag)
            .unwrap_or(true)
        {
            states.push((tag, state));
        }
    }
    assert_eq!(
        app.world().get::<TractorBeam>(ship),
        Some(&TractorBeam::Broken),
        "transitions: {states:?}, destroyed: {:?}",
        app.world().get::<ShipInactive>(ship)
    );
}
