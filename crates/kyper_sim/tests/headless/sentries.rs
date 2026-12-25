//! Sentries on rocks, and the welds that hold them.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// Star towards +X. The sentry stands on top of a rock at the origin and faces +Y. One ship
/// waits in a rock's star shadow, in the open from the sentry: dark until the sweeping
/// searchlight finds it. Another, in the open, is hidden from the sentry behind a rock. An
/// observer out of the sentry's range sees the first ship once the searchlight holds it.
#[test]
fn sentry_shoots_a_ship_in_its_light_not_a_dark_one_behind_a_rock() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    let mount = spawn_test_asteroid(&mut app, Vec2::ZERO, 4.0);
    spawn_test_asteroid(&mut app, Vec2::new(16.0, 14.0), 4.0);
    spawn_test_asteroid(&mut app, Vec2::new(-8.0, 16.0), 3.0);
    let sentry = spawn_test_sentry(&mut app, mount, Vec2::Y);
    // Clockwise of the sentry's aim: the sweep starts the other way.
    let in_shadow = spawn_test_ship(&mut app, Vec2::new(10.0, 14.0));
    let behind_rock = spawn_test_ship(&mut app, Vec2::new(-12.0, 24.0));
    let observer = spawn_test_ship(&mut app, Vec2::new(-4.0, 40.0));
    for _ in 0..3 {
        app.update();
    }
    assert!(
        !sees(&app, observer, in_shadow),
        "the ship starts in the dark"
    );
    assert!(!sees(&app, sentry, in_shadow) && !sees(&app, sentry, behind_rock));

    run_until(&mut app, 512, |app| sentry_target(app, sentry).is_some());
    assert_eq!(
        sentry_target(&app, sentry),
        Some(in_shadow),
        "the searchlight should find the ship in the shadow"
    );
    app.update();
    assert!(
        sees(&app, observer, in_shadow),
        "the searchlight lights the ship for everyone"
    );
    assert_eq!(
        shield(&app, in_shadow),
        100.0,
        "no shot before the lock-on delay"
    );

    run_until(&mut app, 256, |app| shield(app, in_shadow) < 100.0);
    assert!(
        shield(&app, in_shadow) < 100.0,
        "the sentry should hit the ship in its light"
    );
    assert_eq!(
        shield(&app, behind_rock),
        100.0,
        "the ship behind the rock should be untouched"
    );
    assert!(!sees(&app, sentry, behind_rock));
}

/// A sentry that loses its target behind a rock turns its searchlight there and searches
/// around that spot, then resumes its sweep.
#[test]
fn sentry_searches_where_it_lost_a_ship() {
    use avian2d::prelude::{Position, Rotation};
    let mut app = empty_app();
    let mount = spawn_test_asteroid(&mut app, Vec2::ZERO, 4.0);
    spawn_test_asteroid(&mut app, Vec2::new(-8.0, 16.0), 3.0);
    let sentry = spawn_test_sentry(&mut app, mount, Vec2::Y);
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, 20.0));
    run_until(&mut app, 64, |app| sentry_target(app, sentry) == Some(ship));
    assert_eq!(sentry_target(&app, sentry), Some(ship));

    let hidden = Vec2::new(-12.0, 24.0);
    teleport(&mut app, ship, hidden);
    assert!(!sees(&app, sentry, ship), "the rock hides the ship");
    let mode = |app: &App| {
        let Sentry { mode, aim } = *app.world().get::<Sentry>(sentry).unwrap();
        (mode, aim)
    };
    assert!(
        matches!(mode(&app).0, SentryMode::Searching { .. }),
        "{:?}",
        mode(&app)
    );
    let config = app.world().resource::<SentryConfig>().clone();
    for _ in 0..64 {
        app.update();
    }
    let (_, aim) = mode(&app);
    let rotation = *app.world().get::<Rotation>(sentry).unwrap();
    let beam = rotation * (Rot2::radians(aim) * Vec2::Y);
    let towards = hidden - app.world().get::<Position>(sentry).unwrap().0;
    assert!(
        beam.angle_to(towards).abs() <= config.search_arc + 0.05,
        "the searchlight should search where it lost the ship: {beam} vs {towards}"
    );
    run_until(&mut app, config.search_ticks, |app| {
        matches!(mode(app).0, SentryMode::Sweeping { .. })
    });
    assert!(
        matches!(mode(&app).0, SentryMode::Sweeping { .. }),
        "then it sweeps again: {:?}",
        mode(&app)
    );
}

/// Like on a network client: the state arrives first, the physics later, and the joint
/// is then built from the replicated weld.
#[test]
fn weld_is_built_once_both_bodies_have_physics() {
    use avian2d::prelude::RigidBody;
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::ZERO, 3.0);
    let sentry = spawn_test_sentry(&mut app, rock, Vec2::X);
    app.world_mut().entity_mut(sentry).remove::<RigidBody>();
    app.update();
    assert_eq!(weld_joints(&mut app), 0, "no joint without a body");
    app.world_mut()
        .entity_mut(sentry)
        .insert(RigidBody::Dynamic);
    app.update();
    assert_eq!(weld_joints(&mut app), 1);
    app.update();
    assert_eq!(weld_joints(&mut app), 1, "one joint per weld");
    app.world_mut().despawn(sentry);
    assert_eq!(weld_joints(&mut app), 0, "the joint goes with its body");
}

/// Like on a network client whose predicted weld a rollback swaps for the server's: the joint
/// follows the weld, for a clamped ship and a machine alike.
#[test]
fn a_changed_weld_moves_its_joint() {
    use avian2d::prelude::FixedJoint;
    use bevy::ecs::component::Mutable;
    use kyper_sim::weld::{Weld, WeldJoint, Welded};

    fn check<T: Welded + Component<Mutability = Mutable>>(
        app: &mut App,
        body: Entity,
        weld_mut: fn(&mut T) -> &mut Weld,
    ) {
        let joint = |app: &App| {
            let joint = app.world().get::<WeldJoint>(body).unwrap().joint();
            let frame = app.world().get::<FixedJoint>(joint).unwrap();
            (joint, frame.local_frame1().unwrap())
        };
        app.update();
        let (first_joint, _) = joint(app);
        app.update();
        assert_eq!(joint(app).0, first_joint, "the same weld keeps its joint");

        let mut state = app.world_mut().get_mut::<T>(body).unwrap();
        let weld = weld_mut(&mut state);
        weld.anchor += Vec2::new(0.04, 0.03);
        weld.angle += 0.1;
        let weld = *weld;
        app.update();
        let (_, frame) = joint(app);
        assert!(frame.translation.distance(weld.anchor) < 1e-5, "{frame:?}");
        let turn = frame.rotation.angle_to(Rot2::radians(weld.angle));
        assert!(turn.abs() < 1e-5, "{frame:?}");
        assert_eq!(weld_joints(app), 1, "the old joint is gone");
    }

    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::ZERO, 3.0);
    let sentry = spawn_test_sentry(&mut app, rock, Vec2::X);
    check::<Machine>(&mut app, sentry, |machine| match &mut machine.state {
        MachineState::OnRock { weld, .. } => weld,
        state => panic!("the sentry should be welded: {state:?}"),
    });

    let (mut app, ship, _) = pushing_setup(3.0);
    check::<Clamp>(&mut app, ship, |clamp| match clamp {
        Clamp::Clamped { weld, .. } => weld,
        clamp => panic!("the ship should be clamped on: {clamp:?}"),
    });
}

/// The weld holds while the rock is towed (the sentry rides along and keeps working);
/// breaking the rock kills the sentry.
#[test]
fn sentry_rides_its_rock_and_dies_with_it() {
    use avian2d::prelude::ConstantLinearAcceleration;
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::ZERO, 3.0);
    let sentry = spawn_test_sentry(&mut app, rock, Vec2::X);
    app.update();
    assert!(
        app.world().get::<LightSource>(sentry).is_some(),
        "a working searchlight is a light"
    );
    let offset = pos(&app, sentry) - pos(&app, rock);
    // About as hard as a beam tows a rock this size.
    app.world_mut()
        .entity_mut(rock)
        .insert(ConstantLinearAcceleration(Vec2::new(0.0, 6.0)));
    for _ in 0..64 {
        app.update();
    }
    assert!(pos(&app, rock).y > 2.0, "the rock should be towed");
    let distance = (pos(&app, sentry) - pos(&app, rock)).length();
    assert!(
        (distance - offset.length()).abs() < 0.1,
        "the sentry should stay on its rock: {offset} -> {distance}"
    );
    assert!(is_at_work(&app, sentry));

    hit(&mut app, rock, 10_000.0);
    for _ in 0..3 {
        app.update();
    }
    assert!(
        app.world().get_entity(rock).is_err(),
        "the rock should break"
    );
    assert!(
        !is_at_work(&app, sentry),
        "breaking its rock kills the sentry"
    );
    assert_eq!(weld_joints(&mut app), 0, "a dead sentry has no joint");
    assert!(
        app.world().get::<LightSource>(sentry).is_none(),
        "a dead sentry's searchlight is off"
    );
}

/// The jolt of a hit doesn't snap the weld, so shots wear the sentry down; a steady pull
/// with the beam tears it off.
#[test]
fn sentry_is_shot_down_or_pulled_off() {
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 3.0);
    let shot = spawn_test_sentry(&mut app, rock, Vec2::NEG_Y);
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, ship, WeaponKind::Cannon);
    app.update();
    let aim = pos(&app, shot);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        aim,
        ..default()
    });
    let dead = |app: &mut App, sentry| !is_at_work(app, sentry);
    run_until(&mut app, 128, |app| dead(app, shot));
    assert!(dead(&mut app, shot), "shots should take the sentry down");
    assert!(
        health(&app, shot) <= 0.0,
        "the shots, not the weld, should end it"
    );

    let rock = spawn_test_asteroid(&mut app, Vec2::new(30.0, 0.0), 3.0);
    let pulled = spawn_test_sentry(&mut app, rock, Vec2::NEG_X);
    teleport(&mut app, ship, Vec2::new(18.0, 0.0));
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        reel: 1.0,
        steering: Steering::Absolute {
            thrust: Vec2::NEG_X,
        },
        aim: Vec2::X,
        ..default()
    });
    run_until(&mut app, 400, |app| dead(app, pulled));
    assert!(
        dead(&mut app, pulled),
        "pulling hard should tear the sentry off"
    );
    assert!(health(&app, pulled) > 0.0);
}
