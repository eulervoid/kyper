//! Steering, thrust and the brake, by what a ship is fitted with.

use bevy::prelude::*;
use kyper_sim::fitting::{Engine, Segment};
use kyper_sim::prelude::*;

use crate::common::*;

/// Rotate-and-thrust: turning spins the hull and stops when let go; thrust pushes along
/// the hull, weaker backwards.
#[test]
fn relative_steering_turns_and_thrusts_along_the_hull() {
    use avian2d::prelude::{AngularVelocity, LinearVelocity};
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let steer = |app: &mut App, thrust: Vec2, turn: f32| {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            steering: Steering::Relative { thrust, turn },
            ..default()
        });
    };

    // Turn left (counter-clockwise) for a quarter second, then let go.
    steer(&mut app, Vec2::ZERO, 1.0);
    for _ in 0..16 {
        app.update();
    }
    let turned = Vec2::Y.angle_to(heading(&app, ship));
    assert!(turned > 0.3, "the hull should turn left: {turned}");
    steer(&mut app, Vec2::ZERO, 0.0);
    for _ in 0..32 {
        app.update();
    }
    let spin = app.world().get::<AngularVelocity>(ship).unwrap().0;
    assert!(spin.abs() < 0.05, "the spin should stop: {spin}");

    // Full throttle: along the hull, not along the world's +Y.
    let facing = heading(&app, ship);
    steer(&mut app, Vec2::Y, 0.0);
    for _ in 0..32 {
        app.update();
    }
    let velocity = app.world().get::<LinearVelocity>(ship).unwrap().0;
    assert!(
        velocity.angle_to(facing).abs() < 0.05,
        "thrust along the hull {facing}: {velocity}"
    );
    let forward_speed = velocity.length();

    // Backwards for as long: slower than forwards.
    app.world_mut()
        .entity_mut(ship)
        .insert(LinearVelocity(Vec2::ZERO));
    steer(&mut app, Vec2::NEG_Y, 0.0);
    for _ in 0..32 {
        app.update();
    }
    let velocity = app.world().get::<LinearVelocity>(ship).unwrap().0;
    assert!(
        velocity.dot(facing) < 0.0 && velocity.length() < forward_speed * 0.7,
        "reverse is weaker: {velocity} vs {forward_speed} forwards"
    );
}

/// Point-and-burn: thrust behind the ship turns the hull round while the retros push
/// weakly; once it faces the thrust, the main engine burns. Holding the heading keeps the
/// hull still and only translates.
#[test]
fn point_steering_turns_then_burns_along_the_hull() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let steer = |app: &mut App, thrust: Vec2, heading: PointHeading| {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            steering: Steering::Point { thrust, heading },
            ..default()
        });
    };
    let velocity = |app: &App| app.world().get::<LinearVelocity>(ship).unwrap().0;

    // Held heading: the hull stays put and the retros push it backwards, gently.
    steer(&mut app, Vec2::NEG_Y, PointHeading::Hold);
    for _ in 0..16 {
        app.update();
    }
    let facing = heading(&app, ship);
    assert!(facing.angle_to(Vec2::Y).abs() < 0.01, "held: {facing}");
    let reversing = velocity(&app);
    assert!(reversing.y < 0.0, "the retros push back: {reversing}");

    // Let go of the heading: the hull turns round, then the main engine takes over.
    app.world_mut()
        .entity_mut(ship)
        .insert(LinearVelocity(Vec2::ZERO));
    steer(&mut app, Vec2::NEG_Y, PointHeading::FollowThrust);
    for _ in 0..16 {
        app.update();
    }
    assert!(
        velocity(&app).y > reversing.y * 1.5,
        "turning round, it is no faster than on the retros: {} vs {reversing}",
        velocity(&app)
    );
    for _ in 0..64 {
        app.update();
    }
    let facing = heading(&app, ship);
    assert!(
        facing.angle_to(Vec2::NEG_Y).abs() < 0.1,
        "the hull faces the thrust: {facing}"
    );
    let speed_before = velocity(&app).y;
    for _ in 0..16 {
        app.update();
    }
    let gained = speed_before - velocity(&app).y;
    assert!(
        gained > -reversing.y * 1.3,
        "facing the thrust, the main engine burns harder than the retros: {gained} vs {}",
        -reversing.y
    );
}

/// Spawns a ship of each fitting side by side, gives them all `input` for `ticks` ticks.
fn fly_fittings(
    app: &mut App,
    fittings: &[Fitting],
    input: ShipInput,
    ticks: usize,
) -> Vec<Entity> {
    let ships: Vec<Entity> = fittings
        .iter()
        .enumerate()
        .map(|(index, fitting)| {
            spawn_test_ship_of(
                app,
                fitting.clone(),
                Vec2::new(index as f32 * 15.0 - 15.0, 0.0),
            )
        })
        .collect();
    app.update();
    for &ship in &ships {
        app.world_mut().entity_mut(ship).insert(input);
    }
    for _ in 0..ticks {
        app.update();
    }
    ships
}

/// The stock fittings differ in size and handling: the heavy one is longer and heavier
/// and turns slower than the light one, from its inertia alone.
#[test]
fn stock_fittings_differ_in_size_and_turning() {
    use avian2d::prelude::Mass;
    let mut app = empty_app();
    let turn = ShipInput {
        steering: Steering::Relative {
            thrust: Vec2::ZERO,
            turn: 1.0,
        },
        ..default()
    };
    let ships = fly_fittings(
        &mut app,
        &StockFitting::ALL.map(StockFitting::fitting),
        turn,
        32,
    );
    let masses: Vec<f32> = ships
        .iter()
        .map(|&ship| app.world().get::<Mass>(ship).unwrap().0)
        .collect();
    assert!(
        masses[0] < masses[1] && masses[1] < masses[2],
        "light < medium < heavy: {masses:?}"
    );
    let lengths: Vec<f32> = ships
        .iter()
        .map(|&ship| {
            app.world()
                .get::<ShipStats>(ship)
                .unwrap()
                .bounds()
                .height()
        })
        .collect();
    assert!(
        lengths[2] > lengths[1] * 1.5 && lengths[0] < lengths[1],
        "{lengths:?}"
    );
    let turned: Vec<f32> = ships
        .iter()
        .map(|&ship| Vec2::Y.angle_to(heading(&app, ship)).abs())
        .collect();
    assert!(
        turned[0] > turned[1] && turned[1] > 1.5 * turned[2],
        "light turns fastest, heavy slowest: {turned:?}"
    );
}

/// The same ship with more frame segments has more inertia, so it turns slower, in every
/// steering scheme.
#[test]
fn a_longer_ship_turns_slower() {
    let short = fitting(vec![], vec![], Some(Engine::Large));
    let long = fitting(
        vec![Segment::frame(None), Segment::frame(None)],
        vec![Segment::frame(None), Segment::frame(None)],
        Some(Engine::Large),
    );
    for steering in [
        Steering::Relative {
            thrust: Vec2::ZERO,
            turn: 1.0,
        },
        // Twin-stick: thrust to the left, the hull turns towards it.
        Steering::Absolute {
            thrust: Vec2::NEG_X,
        },
        Steering::Point {
            thrust: Vec2::NEG_X,
            heading: PointHeading::FollowThrust,
        },
    ] {
        let mut app = empty_app();
        let input = ShipInput {
            steering,
            ..default()
        };
        let ships = fly_fittings(&mut app, &[short.clone(), long.clone()], input, 12);
        let turned: Vec<f32> = ships
            .iter()
            .map(|&ship| Vec2::Y.angle_to(heading(&app, ship)))
            .collect();
        assert!(
            turned[0] > 0.1 && turned[1] > 0.0 && turned[0] > 1.5 * turned[1],
            "{steering:?}: the short ship turns faster: {turned:?}"
        );
    }
}

/// Engines on the flanks add their thrust to the stern's.
#[test]
fn more_engines_thrust_harder() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let single = fitting(vec![Segment::frame(None)], vec![], Some(Engine::Large));
    let triple = fitting(
        vec![Segment::frame(Some(Engine::Small))],
        vec![],
        Some(Engine::Large),
    );
    let full_throttle = ShipInput {
        steering: Steering::Relative {
            thrust: Vec2::Y,
            turn: 0.0,
        },
        ..default()
    };
    let ships = fly_fittings(&mut app, &[single, triple], full_throttle, 16);
    let speeds: Vec<f32> = ships
        .iter()
        .map(|&ship| app.world().get::<LinearVelocity>(ship).unwrap().0.y)
        .collect();
    assert!(speeds[1] > speeds[0] * 1.3, "{speeds:?}");
}

/// An engine on one flank pushes off-centre: at full throttle it turns the ship away from
/// it, so the ship turns that way faster than the other, its gyros and jets fighting the
/// engine.
#[test]
fn an_off_centre_engine_turns_the_ship() {
    let lopsided = fitting(
        vec![Segment::Frame {
            left: None,
            right: Some(Engine::Large),
        }],
        vec![Segment::CargoPod, Segment::CargoPod],
        None,
    );
    let turned = [1.0, -1.0].map(|turn| {
        let mut app = empty_app();
        let input = ShipInput {
            steering: Steering::Relative {
                thrust: Vec2::Y,
                turn,
            },
            ..default()
        };
        let ships = fly_fittings(&mut app, std::slice::from_ref(&lopsided), input, 8);
        Vec2::Y.angle_to(heading(&app, ships[0]))
    });
    assert!(
        turned[0] > 0.0 && turned[1] < 0.0 && turned[0] > 1.2 * -turned[1],
        "away from the engine (left) is faster: {turned:?}"
    );
}

/// Each cargo pod adds to the hold.
#[test]
fn cargo_pods_add_hold() {
    let mut app = empty_app();
    let fittings = [
        fitting(vec![], vec![], Some(Engine::Large)),
        fitting(vec![], vec![Segment::CargoPod], Some(Engine::Large)),
        fitting(
            vec![Segment::CargoPod],
            vec![Segment::CargoPod],
            Some(Engine::Large),
        ),
    ];
    let ships = fly_fittings(&mut app, &fittings, ShipInput::default(), 1);
    let holds: Vec<u32> = ships
        .iter()
        .map(|&ship| substance_capacity(&app, ship))
        .collect();
    assert!(
        holds[0] > 0 && holds[1] > holds[0] && holds[2] - holds[1] == holds[1] - holds[0],
        "{holds:?}"
    );
}

#[test]
fn hull_follows_thrust_while_gun_follows_turret() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, ship, WeaponKind::Cannon);
    app.update();

    // Thrust left, aim down: the turret snaps to the aim at once.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::NEG_X,
        },
        aim: Vec2::NEG_Y,
        ..default()
    });
    app.update();
    let barrel = app.world().get::<Turret>(ship).unwrap().direction();
    assert!(
        barrel.angle_to(Vec2::NEG_Y).abs() < 1e-4,
        "the turret should follow the aim at once: {barrel:?}"
    );
    for _ in 0..64 {
        app.update();
    }
    assert!(
        heading(&app, ship).angle_to(Vec2::NEG_X).abs() < 0.1,
        "hull should face the thrust: {:?}",
        heading(&app, ship)
    );

    // Drifting left without thrust, aim released: hull and turret keep their angles.
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    for _ in 0..64 {
        app.update();
    }
    assert!(
        heading(&app, ship).angle_to(Vec2::NEG_X).abs() < 0.1,
        "hull should keep its heading: {:?}",
        heading(&app, ship)
    );
    let barrel = app.world().get::<Turret>(ship).unwrap().direction();
    assert!(
        barrel.angle_to(Vec2::NEG_Y).abs() < 1e-4,
        "turret should keep its angle: {barrel:?}"
    );

    // Brake, then thrust right: the hull turns round, against its drift.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        brake: true,
        ..default()
    });
    for _ in 0..128 {
        app.update();
    }
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute { thrust: Vec2::X },
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }
    assert!(
        heading(&app, ship).angle_to(Vec2::X).abs() < 0.1,
        "hull should turn to the new thrust: {:?}",
        heading(&app, ship)
    );

    // Fire while aiming down: the shot leaves along the turret, not the hull.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::NEG_Y,
        fire: true,
        ..default()
    });
    let velocity_before = app.world().get::<LinearVelocity>(ship).unwrap().0;
    app.update();
    let ship_velocity = app.world().get::<LinearVelocity>(ship).unwrap().0;
    let shot = app
        .world_mut()
        .query_filtered::<&LinearVelocity, With<Projectile>>()
        .single(app.world())
        .expect("one shot")
        .0;
    let relative = shot - ship_velocity;
    assert!(
        relative.angle_to(Vec2::NEG_Y).abs() < 0.01,
        "shot should follow the turret: {relative:?}"
    );
    assert!(
        ship_velocity.y > velocity_before.y,
        "recoil pushes against the barrel: {ship_velocity:?}"
    );
}

fn brake(app: &App, ship: Entity) -> Brake {
    *app.world().get::<Brake>(ship).unwrap()
}

/// A ship drifting at `velocity`, with no input.
fn spawn_drifting_ship(app: &mut App, velocity: Vec2) -> Entity {
    let ship = spawn_test_ship(app, Vec2::ZERO);
    app.update();
    app.world_mut()
        .get_mut::<avian2d::prelude::LinearVelocity>(ship)
        .unwrap()
        .0 = velocity;
    ship
}

#[test]
fn a_brake_press_stops_the_ship() {
    let mut app = empty_app();
    let ship = spawn_drifting_ship(&mut app, Vec2::new(20.0, 0.0));
    press(
        &mut app,
        ship,
        ShipInput {
            brake: true,
            ..default()
        },
    );
    assert_eq!(brake(&app, ship), Brake::Engaged);
    for _ in 0..64 {
        app.update();
    }
    assert!(
        speed(&app, ship) < 0.01,
        "a single press should brake to a stop: {}",
        speed(&app, ship)
    );
    assert_eq!(
        brake(&app, ship),
        Brake::Released,
        "stopping releases the brake"
    );
}

/// A full hold is heavy: the same thrust gets a loaded ship going slower, and the same
/// brake takes longer to stop it.
#[test]
fn a_full_hold_makes_the_ship_sluggish() {
    let mut app = empty_app();
    let empty = spawn_test_ship(&mut app, Vec2::new(-20.0, 0.0));
    let loaded = spawn_test_ship(&mut app, Vec2::new(20.0, 0.0));
    let capacity = substance_capacity(&app, loaded);
    app.world_mut()
        .get_mut::<Hold>(loaded)
        .unwrap()
        .set_substances(brack(capacity));
    for ship in [empty, loaded] {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            steering: Steering::Absolute { thrust: Vec2::Y },
            ..default()
        });
    }
    for _ in 0..32 {
        app.update();
    }
    let (empty_speed, loaded_speed) = (speed(&app, empty), speed(&app, loaded));
    assert!(
        loaded_speed < empty_speed * 0.7,
        "loaded {loaded_speed} against empty {empty_speed}"
    );

    // From the same speed, the loaded ship needs longer to brake to a stop.
    for ship in [empty, loaded] {
        app.world_mut()
            .get_mut::<avian2d::prelude::LinearVelocity>(ship)
            .unwrap()
            .0 = Vec2::Y * 15.0;
        app.world_mut().entity_mut(ship).insert(ShipInput {
            brake: true,
            ..default()
        });
    }
    let mut stopped = [None, None];
    for frame in 0..256 {
        app.update();
        for (index, ship) in [empty, loaded].into_iter().enumerate() {
            if stopped[index].is_none() && speed(&app, ship) < 0.01 {
                stopped[index] = Some(frame);
            }
        }
    }
    let [Some(empty_frames), Some(loaded_frames)] = stopped else {
        panic!("both stop: {stopped:?}")
    };
    assert!(
        loaded_frames as f32 > empty_frames as f32 * 1.4,
        "loaded {loaded_frames} against empty {empty_frames} frames"
    );
}

#[test]
fn thrust_cancels_the_brake() {
    let mut app = empty_app();
    let ship = spawn_drifting_ship(&mut app, Vec2::new(20.0, 0.0));
    press(
        &mut app,
        ship,
        ShipInput {
            brake: true,
            ..default()
        },
    );
    press(
        &mut app,
        ship,
        ShipInput {
            steering: Steering::Absolute { thrust: Vec2::Y },
            ..default()
        },
    );
    assert_eq!(brake(&app, ship), Brake::Released);
    for _ in 0..64 {
        app.update();
    }
    assert!(
        speed(&app, ship) > 15.0,
        "the ship should drift on: {}",
        speed(&app, ship)
    );

    // Thrust inside the dead zone doesn't.
    press(
        &mut app,
        ship,
        ShipInput {
            brake: true,
            ..default()
        },
    );
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::Y * 0.05,
        },
        ..default()
    });
    app.update();
    assert_eq!(brake(&app, ship), Brake::Engaged);
}

#[test]
fn a_brake_press_while_stopped_does_nothing() {
    let mut app = empty_app();
    let ship = spawn_drifting_ship(&mut app, Vec2::ZERO);
    press(
        &mut app,
        ship,
        ShipInput {
            brake: true,
            ..default()
        },
    );
    assert_eq!(brake(&app, ship), Brake::Released);
    // Pushed afterwards, it drifts.
    app.world_mut()
        .get_mut::<avian2d::prelude::LinearVelocity>(ship)
        .unwrap()
        .0 = Vec2::X * 5.0;
    for _ in 0..16 {
        app.update();
    }
    assert!(
        speed(&app, ship) > 4.0,
        "the brake should not be engaged: {}",
        speed(&app, ship)
    );
}

#[test]
fn holding_the_brake_keeps_the_ship_still() {
    let mut app = empty_app();
    let ship = spawn_drifting_ship(&mut app, Vec2::new(20.0, 0.0));
    app.world_mut().entity_mut(ship).insert(ShipInput {
        brake: true,
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }
    assert!(
        speed(&app, ship) < 0.01,
        "holding should brake to a stop: {}",
        speed(&app, ship)
    );
    // Pushed while it is held, it brakes again.
    app.world_mut()
        .get_mut::<avian2d::prelude::LinearVelocity>(ship)
        .unwrap()
        .0 = Vec2::X * 5.0;
    for _ in 0..32 {
        app.update();
    }
    assert!(
        speed(&app, ship) < 0.01,
        "a held brake should stop the ship again: {}",
        speed(&app, ship)
    );
}
