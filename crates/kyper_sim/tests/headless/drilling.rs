//! Clamping onto rocks, drilling them and pushing them around.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// A fresh press of the drill button, released the tick after.
fn press_drill(app: &mut App, ship: Entity) {
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        attach: true,
        ..default()
    });
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        ..default()
    });
}

/// A fresh press that lets go, released the tick after.
fn press_let_go(app: &mut App, ship: Entity) {
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        let_go: true,
        ..default()
    });
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        ..default()
    });
}

/// With the beam on a rock with substances, a press of drill flies the ship in, nose to the rock, whatever
/// its pilot thrusts; there it clamps on, can't fly, and once the bit bit in, units of the
/// rock's kind go into the hold.
#[test]
fn drilling_approaches_the_rock_clamps_on_and_fills_the_hold() {
    let (mut app, ship, rock) = drilling_setup(DepositKind::Halcene);
    let config = app.world().resource::<DrillConfig>().clone();
    // Off to the side and turned away, so it has to fly and turn.
    app.world_mut().entity_mut(ship).insert((
        avian2d::prelude::Position(Vec2::new(1.0, -6.0)),
        avian2d::prelude::Rotation::degrees(70.0),
    ));
    app.update();
    // Trying to fly off: the approach takes no notice.
    beam_and_press_drill(
        &mut app,
        ship,
        Steering::Absolute {
            thrust: Vec2::NEG_X,
        },
    );
    assert!(
        matches!(clamp(&app, ship), Clamp::Approaching { rock: target, .. } if target == rock),
        "{:?}",
        clamp(&app, ship)
    );
    approach_until_clamped(&mut app, ship);
    let to_rock = (pos(&app, rock) - pos(&app, ship)).normalize();
    assert!(
        heading(&app, ship).dot(to_rock) > 0.8,
        "nose to the rock: heading {}, rock {to_rock}",
        heading(&app, ship)
    );
    let clamped_distance = pos(&app, ship).distance(pos(&app, rock));
    // Hands off: the engines would push the rock.
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    let units = 3;
    let unit_ticks = 64.0 / config.rate(DepositKind::Halcene);
    let drilling_ticks = (units as f32 * unit_ticks) as u32 + 4;
    let ticks = grip_ticks(&app) + config.spin_up_ticks + drilling_ticks;
    run_ticks(&mut app, ticks);
    let hold = app.world().get::<Hold>(ship).unwrap().substances();
    assert_eq!(hold, Substances::of(SubstanceKind::Halcene, units));
    let distance = pos(&app, ship).distance(pos(&app, rock));
    assert!(
        (distance - clamped_distance).abs() < 0.02,
        "clamped: {distance} m off instead of {clamped_distance}"
    );
}

/// Runs until the drill is done, then checks that the ship stays clamped on until it lets go.
fn assert_stays_until_a_press_lets_go(app: &mut App, ship: Entity) {
    run_until(app, 64 * 10, |app| is_clamped_without_drilling(app, ship));
    run_ticks(app, 64 * 2);
    assert!(
        is_clamped_without_drilling(app, ship),
        "{:?}",
        clamp(app, ship)
    );
    // Drilling is what the press started, and another one doesn't end it.
    press_drill(app, ship);
    assert!(is_clamped_without_drilling(app, ship));
    app.update();
    press_let_go(app, ship);
    assert!(matches!(clamp(app, ship), Clamp::Releasing { .. }));
    let release_ticks = app.world().resource::<ClampConfig>().release_ticks;
    run_ticks(app, release_ticks + 1);
    assert_eq!(clamp(app, ship), Clamp::Open);
    assert_eq!(weld_joints(app), 0, "a free ship has no joint");
}

/// A full hold stops the drill by itself; the ship stays clamped on until a press.
#[test]
fn a_full_hold_stops_the_drill_and_the_ship_stays_on() {
    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    let capacity = substance_capacity(&app, ship);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(capacity - 2));
    beam_and_press_drill(&mut app, ship, Steering::default());
    approach_until_clamped(&mut app, ship);
    assert_stays_until_a_press_lets_go(&mut app, ship);
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances(),
        brack(capacity)
    );
}

/// Letting go while the ship approaches aborts it at once: the pilot flies again.
#[test]
fn letting_go_aborts_the_approach_at_once() {
    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    app.world_mut()
        .entity_mut(ship)
        .insert(avian2d::prelude::Position(Vec2::new(0.0, -8.0)));
    app.update();
    beam_and_press_drill(&mut app, ship, Steering::default());
    for _ in 0..8 {
        app.update();
    }
    assert!(matches!(clamp(&app, ship), Clamp::Approaching { .. }));
    press_drill(&mut app, ship);
    assert!(matches!(clamp(&app, ship), Clamp::Approaching { .. }));
    press_let_go(&mut app, ship);
    assert_eq!(clamp(&app, ship), Clamp::Open);
    // Its own thrust flies it again.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::NEG_Y,
        },
        ..default()
    });
    let from = pos(&app, ship);
    for _ in 0..32 {
        app.update();
    }
    assert!(
        pos(&app, ship).y < from.y - 0.5,
        "flies off: {}",
        pos(&app, ship)
    );
}

/// Letting go while drilling pulls the bit back, then opens the arms, then the ship is free.
#[test]
fn letting_go_while_drilling_releases_the_ship_after_a_moment() {
    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    let retract_ticks = app.world().resource::<DrillConfig>().retract_ticks;
    let release_ticks = app.world().resource::<ClampConfig>().release_ticks;
    beam_and_press_drill(&mut app, ship, Steering::default());
    approach_until_clamped(&mut app, ship);
    let grip_ticks = grip_ticks(&app);
    run_ticks(&mut app, grip_ticks + 8);
    assert!(matches!(clamp(&app, ship).drill(), Drill::Drilling { .. }));
    press_let_go(&mut app, ship);
    assert!(matches!(
        clamp(&app, ship).drill(),
        Drill::Retracting { .. }
    ));
    // Another press doesn't cut it short.
    app.update();
    press_let_go(&mut app, ship);
    run_ticks(&mut app, retract_ticks + release_ticks - 4);
    assert!(clamp(&app, ship).is_welded(), "still letting go");
    run_ticks(&mut app, 4);
    assert_eq!(clamp(&app, ship), Clamp::Open);
    app.update();
    assert_eq!(weld_joints(&mut app), 0, "a free ship has no joint");
}

/// A ship clamps onto any rock its beam holds; without substances or room for them it doesn't
/// drill, and is neither loud nor exposed.
#[test]
fn a_ship_clamps_onto_any_rock_and_drills_only_what_it_can_hold() {
    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    press_drill(&mut app, ship);
    assert_eq!(clamp(&app, ship), Clamp::Open, "without the beam");

    let (mut bare, bare_ship, rock) = drilling_setup(DepositKind::Brack);
    bare.world_mut()
        .entity_mut(rock)
        .remove::<SubstanceDeposit>();
    let (mut full, full_ship, _) = drilling_setup(DepositKind::Brack);
    let capacity = substance_capacity(&full, full_ship);
    full.world_mut()
        .get_mut::<Hold>(full_ship)
        .unwrap()
        .set_substances(brack(capacity));
    for (what, mut app, ship) in [
        ("bare rock", bare, bare_ship),
        ("a full hold", full, full_ship),
    ] {
        beam_and_press_drill(&mut app, ship, Steering::default());
        approach_until_clamped(&mut app, ship);
        // Long enough for the beam's exposure and noise to pass, and for a drill to spin up.
        run_ticks(&mut app, 64 * 4);
        assert!(
            is_clamped_without_drilling(&app, ship),
            "{what}: {:?}",
            clamp(&app, ship)
        );
        let tick = app.world().resource::<SimTick>().0;
        assert!(
            app.world().get::<Exposure>(ship).unwrap().until_tick <= tick,
            "{what}: exposed"
        );
        let sight = Sight::default();
        let noises = app.world().resource::<Noises>();
        let heard = noises.heard(rock, pos(&app, ship), &sight, 0..tick + 1);
        assert!(heard.is_none(), "{what}: {heard:?}");
    }
}

/// Clamped on, full thrust moves ship and rock where the stick points, whichever side of the
/// rock the ship is on, as fast as the engines' force makes a body of their mass; it never
/// tears the ship off.
#[test]
fn a_clamped_ship_pushes_its_rock_where_the_stick_points() {
    let secs = 2;
    for radius in [1.5, 10.0] {
        for thrust in [Vec2::Y, Vec2::X, Vec2::NEG_Y] {
            let (mut app, ship, rock) = pushing_setup(radius);
            let before = common_velocity(&app, ship, rock);
            steer(&mut app, ship, Steering::Absolute { thrust });
            run_ticks(&mut app, 64 * secs);
            assert!(
                is_clamped_without_drilling(&app, ship),
                "torn off a {radius} m rock: {:?}",
                clamp(&app, ship)
            );
            let force = app
                .world()
                .get::<ShipStats>(ship)
                .unwrap()
                .whole
                .forward
                .force;
            let expected = thrust * force * secs as f32 / (mass(&app, ship) + mass(&app, rock));
            let gained = common_velocity(&app, ship, rock) - before;
            assert!(
                gained.distance(expected) < 0.15 * expected.length(),
                "a {radius} m rock pushed {thrust}: {gained} instead of {expected}"
            );
            let propulsion = app.world().get::<Propulsion>(ship).unwrap();
            assert!(propulsion.linear.length() > 0.9, "its engines show");
            let tick = app.world().resource::<SimTick>().0;
            assert!(
                app.world().get::<Exposure>(ship).unwrap().until_tick > tick,
                "hard thrust exposes it"
            );
        }
    }
}

/// The strongest engines there are don't tear the ship off either, also not while they swing
/// the rock round.
#[test]
fn the_strongest_engines_do_not_tear_a_clamped_ship_off() {
    for radius in [1.5, 10.0] {
        for steering in [
            Steering::Absolute {
                thrust: Vec2::NEG_Y,
            },
            Steering::Absolute { thrust: Vec2::X },
            Steering::Relative {
                thrust: Vec2::X,
                turn: 1.0,
            },
        ] {
            let (mut app, ship, _) = pushing_setup(radius);
            // Five times the free ship's forward thrust, any way it can push.
            let mut modules = app.world_mut().resource_mut::<ModuleConfig>();
            modules.large_engine.forward_thrust = 75_000.0;
            modules.large_engine.reverse_thrust = 75_000.0;
            modules.basic_jets.lateral_thrust = 37_500.0;
            app.update();
            let output = app.world().get::<ShipOutput>(ship).unwrap();
            assert!(output.forward.force >= 75_000.0 && output.strafe.force >= 75_000.0);
            steer(&mut app, ship, steering);
            run_ticks(&mut app, 64 * 4);
            assert!(
                clamp(&app, ship).is_welded(),
                "torn off a {radius} m rock by {steering:?}"
            );
        }
    }
}

/// While drilling, the engines push too.
#[test]
fn a_drilling_ship_pushes_its_rock() {
    let (mut app, ship, rock) = drilling_setup(DepositKind::Brack);
    beam_and_press_drill(&mut app, ship, Steering::default());
    approach_until_clamped(&mut app, ship);
    steer(&mut app, ship, Steering::Absolute { thrust: Vec2::Y });
    run_ticks(&mut app, 64 * 4);
    assert!(matches!(clamp(&app, ship).drill(), Drill::Drilling { .. }));
    assert!(body_velocity(&app, rock).0.y > 1.0);
    assert!(app.world().get::<Hold>(ship).unwrap().substances().units() > 0);
}

/// Only the pilot's own turning turns the rock. The brake stops the rock and its spin; hands
/// off, the engines are idle.
#[test]
fn a_clamped_ship_turns_and_brakes_its_rock() {
    let (mut app, ship, rock) = pushing_setup(3.0);
    steer(
        &mut app,
        ship,
        Steering::Relative {
            thrust: Vec2::Y,
            turn: 1.0,
        },
    );
    run_ticks(&mut app, 64 * 3);
    let (velocity, spin) = body_velocity(&app, rock);
    assert!(spin > 0.1, "turned: {spin}");
    assert!(velocity.length() > 1.0, "pushed: {velocity}");

    steer(&mut app, ship, Steering::default());
    run_ticks(&mut app, 32);
    assert_eq!(
        *app.world().get::<Propulsion>(ship).unwrap(),
        Propulsion::default(),
        "hands off"
    );
    assert!(body_velocity(&app, rock).1 > 0.1, "it spins on");

    app.world_mut().entity_mut(ship).insert(ShipInput {
        brake: true,
        ..default()
    });
    app.update();
    steer(&mut app, ship, Steering::default());
    run_ticks(&mut app, 64 * 12);
    let (velocity, spin) = body_velocity(&app, rock);
    assert!(
        velocity.length() < 0.01 && spin.abs() < 0.01,
        "braked: {velocity}, {spin}"
    );
    assert_eq!(*app.world().get::<Brake>(ship).unwrap(), Brake::Released);
    assert!(is_clamped_without_drilling(&app, ship));
}

/// A rival that beams a clamped ship and pulls tears it off, also while that one thrusts
/// against its rock.
#[test]
fn a_rivals_beam_tears_a_clamped_ship_off() {
    for thrust in [Vec2::ZERO, Vec2::Y] {
        let (mut app, ship, _) = pushing_setup(6.0);
        steer(&mut app, ship, Steering::Absolute { thrust });
        let at = pos(&app, ship);
        let rival = spawn_test_ship(&mut app, at - Vec2::Y * 15.0);
        app.update();
        app.world_mut().entity_mut(rival).insert(ShipInput {
            aim: Vec2::Y,
            beam: true,
            reel: 1.0,
            steering: Steering::Absolute {
                thrust: Vec2::NEG_Y,
            },
            ..default()
        });
        run_until(&mut app, 64 * 2, |app| clamp(app, ship) == Clamp::Open);
        assert_eq!(
            clamp(&app, ship),
            Clamp::Open,
            "holds on, thrusting {thrust}"
        );
    }
}

/// Ramming with a rock clamped on: what it hits is hurt as by any thrown rock, credited to the
/// pusher, which sits behind its rock and takes nothing. A small rock breaks at that speed, as
/// a thrown one does, and frees the ship; on a big one it holds on.
#[test]
fn ramming_with_a_clamped_rock_hurts_the_target_not_the_pusher() {
    use avian2d::prelude::LinearVelocity;
    for (radius, survives) in [(2.5, false), (4.0, true)] {
        let (mut app, ship, rock) = pushing_setup(radius);
        let ahead = pos(&app, rock) + Vec2::Y * (radius + 8.0);
        let target = spawn_test_ship(&mut app, ahead);
        log_impacts(&mut app);
        for body in [ship, rock] {
            app.world_mut()
                .entity_mut(body)
                .insert(LinearVelocity(Vec2::Y * 16.0));
        }
        steer(&mut app, ship, Steering::Absolute { thrust: Vec2::Y });
        run_ticks(&mut app, 64);
        let hits = impacts_on(&app, target);
        let damage: f32 = hits.iter().map(|hit| hit.amount).sum();
        assert!(damage > 100.0, "{radius} m: breaks a shield: {damage}");
        assert!(hits.iter().all(|hit| hit.source == Some(ship)), "{hits:?}");
        assert!(impacts_on(&app, ship).is_empty(), "{radius} m");
        assert_eq!(app.world().get_entity(rock).is_ok(), survives);
        assert_eq!(clamp(&app, ship).is_welded(), survives, "{radius} m");
    }
}

/// A pilot with a full hold lets go by itself, and doesn't use its engines while clamped on.
#[test]
fn ai_lets_go_of_a_rock_once_its_hold_is_full() {
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 4.0);
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    app.update();
    set_deposit(&mut app, rock, DepositKind::Brack);
    run_until(&mut app, 64 * 15, |app| clamp(app, ai).is_welded());
    let capacity = substance_capacity(&app, ai);
    load_substances(&mut app, ai, capacity - 3);
    // The first tick still shows what flew it in.
    app.update();
    run_until(&mut app, 64 * 30, |app| {
        if clamp(app, ai).is_welded() {
            assert_eq!(
                *app.world().get::<Propulsion>(ai).unwrap(),
                Propulsion::default()
            );
        }
        clamp(app, ai) == Clamp::Open
    });
    assert_eq!(clamp(&app, ai), Clamp::Open);
    let hold = app.world().get::<Hold>(ai).unwrap().substances();
    assert_eq!(hold.units(), capacity);
}
