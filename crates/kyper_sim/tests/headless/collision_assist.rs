//! The collision assist.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// Thrust along the hull's own axes, so it doesn't turn.
fn thrust_along_hull(app: &mut App, ship: Entity, thrust: Vec2) {
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Relative { thrust, turn: 0.0 },
        ..default()
    });
}

#[test]
fn a_slow_ship_stops_before_a_rock() {
    let gap = CollisionAssistConfig::default().gap;
    for stock in [
        StockFitting::Light,
        StockFitting::Medium,
        StockFitting::Heavy,
    ] {
        for speed_in in [2.0, 9.0] {
            let (mut app, ship, slab) = ship_before_slab(stock.fitting(), 8.0);
            set_velocity(&mut app, ship, Vec2::Y * speed_in);
            let mut braked = false;
            run_until(&mut app, 64 * 6, |app| {
                braked |= app.world().get::<Propulsion>(ship).unwrap().linear.y < -0.3;
                braked && speed(app, ship) < 0.01
            });
            let stopped_at = hull_gap(&app, ship, slab);
            assert!(
                (stopped_at - gap).abs() < 0.1,
                "{stock:?} at {speed_in} m/s stops {stopped_at} m off"
            );
            assert!(speed(&app, ship) < 0.05, "stopped: {}", speed(&app, ship));
            assert!(braked, "the flames show it");
        }
    }
}

/// Also a ship coming in broadside, with its long side to the rock.
#[test]
fn a_ship_coming_in_sideways_stops_by_its_real_hull() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Heavy.fitting(), 8.0);
    app.world_mut()
        .entity_mut(ship)
        .insert(avian2d::prelude::Rotation::degrees(90.0));
    set_velocity(&mut app, ship, Vec2::Y * 6.0);
    let closest = closest_gap(&mut app, ship, slab, 64 * 5);
    assert!((0.4..0.6).contains(&closest), "{closest}");
}

#[test]
fn the_assist_holds_against_thrust_and_lets_the_ship_leave() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 2.5);
    thrust_along_hull(&mut app, ship, Vec2::Y);
    let closest = closest_gap(&mut app, ship, slab, 64 * 4);
    assert!((0.4..0.6).contains(&closest), "held off: {closest}");
    assert!(speed(&app, ship) < 0.05, "{}", speed(&app, ship));

    // Away at full thrust: as fast as in open space.
    thrust_along_hull(&mut app, ship, Vec2::NEG_Y);
    let mut open = empty_app();
    let free = spawn_test_ship_of(&mut open, StockFitting::Medium.fitting(), Vec2::ZERO);
    open.update();
    thrust_along_hull(&mut open, free, Vec2::NEG_Y);
    for _ in 0..32 {
        app.update();
        open.update();
    }
    let (leaving, expected) = (velocity(&app, ship).y, velocity(&open, free).y);
    assert!(
        (leaving - expected).abs() < 0.1,
        "leaves at {leaving}, free {expected}"
    );
}

#[test]
fn a_fast_ship_is_left_alone_all_the_way_in() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 10.0);
    set_velocity(&mut app, ship, Vec2::Y * 13.0);
    run_until(&mut app, 64 * 3, |app| {
        if hull_gap(app, ship, slab) < 0.3 {
            return true;
        }
        assert_eq!(
            app.world().get::<Propulsion>(ship).unwrap().linear,
            Vec2::ZERO
        );
        false
    });
    assert!(hull_gap(&app, ship, slab) < 0.3);
    assert!(speed(&app, ship) > 11.0, "{}", speed(&app, ship));
}

#[test]
fn a_ship_slides_along_a_rock() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 2.0);
    teleport(&mut app, ship, Vec2::new(-8.0, 0.0));
    set_velocity(&mut app, ship, Vec2::new(4.0, 4.0));
    let closest = closest_gap(&mut app, ship, slab, 64 * 2);
    assert!((0.4..0.6).contains(&closest), "{closest}");
    let sliding = velocity(&app, ship);
    assert!(
        sliding.x > 3.4 && sliding.y.abs() < 0.05,
        "keeps its way along the face: {sliding}"
    );
}

/// Against the rock's own motion: it drifts towards the ship, and it spins.
#[test]
fn a_ship_stops_before_a_drifting_rock() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 8.0);
    set_velocity(&mut app, slab, Vec2::NEG_Y * 2.0);
    set_velocity(&mut app, ship, Vec2::Y * 4.0);
    let closest = closest_gap(&mut app, ship, slab, 64 * 5);
    assert!((0.4..0.6).contains(&closest), "drifting: {closest}");

    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 4.0);
    teleport(&mut app, ship, Vec2::new(8.0, 0.0));
    app.world_mut()
        .get_mut::<avian2d::prelude::AngularVelocity>(slab)
        .unwrap()
        .0 = -0.2;
    set_velocity(&mut app, ship, Vec2::Y * 2.0);
    let closest = closest_gap(&mut app, ship, slab, 64 * 3);
    assert!(closest > 0.2, "spinning: {closest}");
}

/// Between two rocks with less room at its sides than the gap it keeps before them.
#[test]
fn a_ship_flies_through_a_narrow_gap() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -8.0));
    let half_width = app.world().get::<ShipStats>(ship).unwrap().bounds().max.x;
    for side in [-1.0, 1.0] {
        spawn_slab(&mut app, Vec2::new(side * (12.0 + half_width + 0.3), 0.0));
    }
    app.update();
    set_velocity(&mut app, ship, Vec2::Y * 5.0);
    for _ in 0..64 * 4 {
        app.update();
    }
    assert!(pos(&app, ship).y > 8.0, "{}", pos(&app, ship));
}

#[test]
fn a_ship_that_touches_a_rock_can_leave_it() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 0.0);
    thrust_along_hull(&mut app, ship, Vec2::NEG_Y);
    for _ in 0..64 {
        app.update();
    }
    assert!(hull_gap(&app, ship, slab) > 3.0);
}

/// A rock on the beam comes in as close as it is reeled.
#[test]
fn a_beamed_rock_does_not_trip_the_assist() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 6.0);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        ..default()
    });
    run_until(&mut app, 64, |app| {
        app.world().get::<TractorBeam>(ship).unwrap().target() == Some(slab)
    });
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        steering: Steering::Relative {
            thrust: Vec2::Y * 0.2,
            turn: 0.0,
        },
        ..default()
    });
    let closest = closest_gap(&mut app, ship, slab, 64 * 4);
    assert!(closest < 0.1, "{closest}");
}

/// Switched off, for AI pilots, and before other ships, nothing brakes. The switch works
/// during a match.
#[test]
fn the_assist_is_for_players_ships_before_obstacles_and_can_be_switched_off() {
    let touches = |app: &mut App, ship, obstacle| {
        set_velocity(app, ship, Vec2::Y * 5.0);
        closest_gap(app, ship, obstacle, 64 * 2) < 0.1
    };
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 4.0);
    app.world_mut()
        .resource_mut::<CollisionAssistConfig>()
        .player_ships = CollisionAssist::Off;
    assert!(touches(&mut app, ship, slab), "switched off");

    app.world_mut()
        .resource_mut::<CollisionAssistConfig>()
        .player_ships = CollisionAssist::On;
    teleport(&mut app, ship, Vec2::NEG_Y * 3.0);
    let slab = {
        app.world_mut().despawn(slab);
        spawn_slab(&mut app, Vec2::new(0.0, 8.0))
    };
    app.update();
    assert!(!touches(&mut app, ship, slab), "switched on again");

    let (mut app, ship, _) = ship_before_slab(StockFitting::Medium.fitting(), 30.0);
    let other = spawn_test_ship(&mut app, Vec2::Y * 9.0);
    app.update();
    assert!(touches(&mut app, ship, other), "a ship is no obstacle");

    app.world_mut().entity_mut(ship).insert(AiPilot::default());
    app.update();
    assert_eq!(
        app.world().get::<CollisionAssist>(ship),
        Some(&CollisionAssist::Off)
    );
}

#[test]
fn the_assist_brakes_before_everything_solid_and_unmoving() {
    use kyper_sim::salvage::Loot;
    let ahead = Vec2::Y * 14.0;
    let obstacles: [(&str, SpawnAt); 3] = [
        ("wreck", |app, at| {
            spawn_test_derelict(app, DerelictKind::Wreck, at, Loot::Nothing)
        }),
        ("nest", |app, at| {
            let config = app.world().resource::<ScavengerConfig>().clone();
            app.world_mut()
                .spawn(kyper_sim::scavenger::nest_bundle(&config, at))
                .id()
        }),
        ("megastructure", |app, at| {
            let slab = Slab {
                center: Vec3::ZERO,
                half_size: Vec3::new(6.0, 2.0, 3.0),
                rotation: Quat::IDENTITY,
                kind: SlabKind::Girder,
            };
            app.world_mut()
                .spawn((
                    MegastructureSegment { slabs: vec![slab] },
                    avian2d::prelude::Position(at),
                    Transform::from_translation(at.extend(0.0)),
                ))
                .id()
        }),
    ];
    for (kind, spawn) in obstacles {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let obstacle = spawn(&mut app, ahead);
        app.update();
        set_velocity(&mut app, ship, Vec2::Y * 6.0);
        let closest = closest_gap(&mut app, ship, obstacle, 64 * 5);
        // It glides past the wreck's slanted side, a corner closer than it would stop.
        assert!((0.1..0.6).contains(&closest), "{kind}: {closest}");
    }
}
