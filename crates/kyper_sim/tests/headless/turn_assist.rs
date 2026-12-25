//! The turn assist.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

fn set_turn_assist(app: &mut App, assist: TurnAssist) {
    app.world_mut()
        .resource_mut::<TurnAssistConfig>()
        .player_ships = assist;
}

/// Away from the rock: it moves off broadside and turns, without a new input, as soon as its
/// motion makes the turn free. Without the assist, its stern swings into the rock.
#[test]
fn a_long_ship_leaves_a_rock_before_it_turns_away() {
    for (mode, steering) in SELF_TURNING {
        let (mut app, ship, slab) = long_ship_beside_slab(0.3);
        steer(&mut app, ship, steering(Vec2::NEG_Y));
        app.update();
        assert!(is_turn_blocked(&app, ship), "{mode}");
        let mut turned_from = None;
        let mut closest = f32::INFINITY;
        for _ in 0..64 * 3 {
            app.update();
            closest = closest.min(hull_gap(&app, ship, slab));
            if !is_turn_blocked(&app, ship) {
                turned_from.get_or_insert(hull_gap(&app, ship, slab));
            } else {
                assert_eq!(turned_from, None, "{mode}: starts once and goes through");
                assert!(heading(&app, ship).angle_to(Vec2::X).abs() < 0.02, "{mode}");
            }
        }
        assert!(closest > 0.1, "{mode}: {closest}");
        assert!(velocity(&app, ship).y < -10.0, "{mode}: moves away");
        assert!(
            heading(&app, ship).angle_to(Vec2::NEG_Y).abs() < 0.02,
            "{mode}"
        );
        // Half its length, less its half width, is what a turn on the spot takes.
        let turned_from = turned_from.unwrap();
        assert!(turned_from < 2.0, "{mode}: only at {turned_from} m");

        let (mut app, ship, slab) = long_ship_beside_slab(0.3);
        set_turn_assist(&mut app, TurnAssist::Off);
        steer(&mut app, ship, steering(Vec2::NEG_Y));
        let flight = fly_past(&mut app, ship, slab, 64);
        assert!(flight.closest < 0.05, "{mode}, switched off: {flight:?}");
        assert_eq!(flight.blocks, 0, "{mode}, switched off");
    }
}

/// Back along the rock, it flies stern first until it is past it, then turns round.
#[test]
fn a_long_ship_backs_out_along_a_rock_and_turns_past_it() {
    for (mode, steering) in SELF_TURNING {
        let (mut app, ship, slab) = long_ship_beside_slab(0.6);
        steer(&mut app, ship, steering(Vec2::NEG_X * 0.5));
        let flight = fly_past(&mut app, ship, slab, 32);
        assert!(is_turn_blocked(&app, ship), "{mode}");
        assert!(heading(&app, ship).angle_to(Vec2::X).abs() < 0.02, "{mode}");
        assert!(velocity(&app, ship).x < -1.0, "{mode}: moves back");
        assert_eq!(flight.blocks, 1, "{mode}");

        let flight = fly_past(&mut app, ship, slab, 64 * 6);
        assert!(flight.closest > 0.1, "{mode}: {flight:?}");
        assert!(flight.blocks <= 1, "{mode}: {flight:?}");
        assert!(
            heading(&app, ship).angle_to(Vec2::NEG_X).abs() < 0.02,
            "{mode}: turned round past the rock"
        );
    }
}

/// Slanted into the rock: it slides along it broadside, its bow doesn't swing in.
#[test]
fn a_long_ship_pushed_at_a_rock_slides_along_it() {
    for (mode, steering) in SELF_TURNING {
        let (mut app, ship, slab) = long_ship_beside_slab(1.5);
        let start = Vec2::new(-6.0, pos(&app, ship).y);
        lay_along_x(&mut app, ship, start);
        steer(&mut app, ship, steering(Vec2::new(0.3, 0.3)));
        let flight = fly_past(&mut app, ship, slab, 64);
        assert!(flight.closest > 0.1, "{mode}: {flight:?}");
        assert_eq!(flight.blocks, 1, "{mode}");
        assert!(heading(&app, ship).angle_to(Vec2::X).abs() < 0.02, "{mode}");
        assert!(velocity(&app, ship).x > 2.0, "{mode}: moves along");
    }
}

/// Between two rocks, less apart than the ship is long, it still goes where it is pushed.
#[test]
fn a_long_ship_gets_out_of_a_corridor_backwards() {
    for (mode, steering) in SELF_TURNING {
        let (mut app, ship, slab) = long_ship_beside_slab(0.7);
        let below = 2.0 * pos(&app, ship).y - 13.0;
        spawn_slab(&mut app, Vec2::new(0.0, below));
        steer(&mut app, ship, steering(Vec2::NEG_X * 0.5));
        let flight = fly_past(&mut app, ship, slab, 64 * 5);
        assert!(flight.closest > 0.1, "{mode}: {flight:?}");
        assert!(flight.blocks <= 2, "{mode}: {flight:?}");
        assert!(pos(&app, ship).x < -16.0, "{mode}: {}", pos(&app, ship));
        assert!(
            heading(&app, ship).angle_to(Vec2::NEG_X).abs() < 0.02,
            "{mode}"
        );
    }
}

/// Nothing changes in the open, to the last bit.
#[test]
fn a_turn_in_the_open_is_as_without_the_assist() {
    for (mode, steering) in SELF_TURNING {
        let [assisted, bare] = [TurnAssist::On, TurnAssist::Off].map(|assist| {
            // Far enough for the whole turn, near enough to be looked at.
            let (mut app, ship, _) = long_ship_beside_slab(7.0);
            set_turn_assist(&mut app, assist);
            steer(&mut app, ship, steering(Vec2::NEG_X));
            for _ in 0..64 {
                app.update();
            }
            (pos(&app, ship), heading(&app, ship))
        });
        assert_eq!(assisted, bare, "{mode}");
    }
}

/// A rock drifting off frees the turn, one drifting in holds it back.
#[test]
fn the_turn_assist_reckons_with_a_rocks_drift() {
    for (mode, steering) in SELF_TURNING {
        // Barely any thrust, so only the rock's motion counts.
        let push = steering(Vec2::NEG_X * 0.01);
        let blocked_beside = |gap: f32, drift: f32| {
            let (mut app, ship, slab) = long_ship_beside_slab(gap);
            set_velocity(&mut app, slab, Vec2::Y * drift);
            steer(&mut app, ship, push);
            app.update();
            is_turn_blocked(&app, ship)
        };
        assert!(blocked_beside(2.0, 0.0), "{mode}: too close");
        assert!(!blocked_beside(2.0, 5.0), "{mode}: drifts off in time");
        assert!(!blocked_beside(4.0, 0.0), "{mode}: far enough");
        assert!(blocked_beside(4.0, -5.0), "{mode}: drifts in");
    }
}

/// A ship that touches the rock with its bow may turn along it.
#[test]
fn a_ship_nose_to_a_rock_turns_along_it() {
    for (mode, steering) in SELF_TURNING {
        let (mut app, ship, slab) = ship_before_slab(StockFitting::Heavy.fitting(), 0.5);
        steer(&mut app, ship, steering(Vec2::X * 0.5));
        let mut closest = f32::INFINITY;
        run_until(&mut app, 64 * 2, |app| {
            closest = closest.min(hull_gap(app, ship, slab));
            heading(app, ship).angle_to(Vec2::X).abs() < 0.05
        });
        assert!(heading(&app, ship).angle_to(Vec2::X).abs() < 0.05, "{mode}");
        assert!(closest > 0.1, "{mode}: {closest}");
    }
}

/// Round a real rock, pushed any way: it turns or waits, but doesn't flicker between the two,
/// not even where the turn is only just free.
#[test]
fn the_turn_assist_does_not_flicker_round_a_rock() {
    for (mode, steering) in SELF_TURNING {
        for trial in 0..8 {
            let mut app = empty_app();
            let ship = spawn_test_ship_of(&mut app, long_fitting(), Vec2::ZERO);
            let to_rock = Vec2::from_angle(trial as f32 * 2.4);
            let rock = spawn_test_asteroid(&mut app, to_rock * 14.0, 6.0);
            app.update();
            let too_far = hull_gap(&app, ship, rock) - 0.9;
            teleport(&mut app, ship, to_rock * too_far);
            let push = Vec2::from_angle(trial as f32 * 1.13);
            steer(&mut app, ship, steering(push * 0.5));
            let flight = fly_past(&mut app, ship, rock, 64 * 4);
            assert!(flight.blocks <= 3, "{mode}, {trial}: {flight:?}");
        }
    }
}

/// The player's own turns, a held heading and AI pilots are left alone.
#[test]
fn the_turn_assist_is_for_players_hulls_that_turn_by_themselves() {
    let blocked = |steering: Steering, ai: bool| {
        let (mut app, ship, _) = long_ship_beside_slab(0.3);
        if ai {
            app.world_mut().entity_mut(ship).insert(AiPilot::default());
            app.update();
            let assist = app.world().get::<TurnAssist>(ship);
            assert_eq!(assist, Some(&TurnAssist::Off));
        }
        steer(&mut app, ship, steering);
        app.update();
        is_turn_blocked(&app, ship)
    };
    let thrust = Vec2::NEG_X;
    assert!(blocked(Steering::Absolute { thrust }, false));
    assert!(!blocked(Steering::Absolute { thrust }, true));
    assert!(!blocked(Steering::Relative { thrust, turn: 1.0 }, false));
    let heading = PointHeading::Hold;
    assert!(!blocked(Steering::Point { thrust, heading }, false));
}
