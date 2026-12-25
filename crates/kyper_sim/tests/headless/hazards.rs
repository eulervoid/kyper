//! Mines, seekers, grapplers and scavengers.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// A ship flying at a mine arms it and is caught in the blast. Of two ships parked just
/// outside the trigger radius, the one in the open is hurt and pushed away, the one
/// behind a rock isn't; the rock takes the hit instead.
#[test]
fn mine_hits_the_ship_flying_in_and_rocks_give_cover() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let mine = spawn_test_mine(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(3.5, 0.0), 1.8);
    let careless = spawn_test_ship(&mut app, Vec2::new(-8.0, 0.0));
    let open = spawn_test_ship(&mut app, Vec2::new(0.0, -6.0));
    let covered = spawn_test_ship(&mut app, Vec2::new(6.5, 0.0));
    app.update();
    let rock_health = health(&app, rock);
    app.world_mut()
        .entity_mut(careless)
        .insert(LinearVelocity(Vec2::new(4.0, 0.0)));

    run_until(&mut app, 128, |app| app.world().get_entity(mine).is_err());
    assert!(
        app.world().get_entity(mine).is_err(),
        "the mine should have gone off"
    );
    let open_velocity = app.world().get::<LinearVelocity>(open).unwrap().0;
    app.update(); // damage is applied the tick after the blast
    assert!(
        shield(&app, careless) < 60.0,
        "the ship flying in should be badly hurt: {}",
        shield(&app, careless)
    );
    assert!(
        shield(&app, open) < 100.0,
        "the ship in the open should be hurt"
    );
    assert!(
        open_velocity.y < -0.5,
        "the ship in the open should be pushed away: {open_velocity}"
    );
    assert_eq!(
        shield(&app, covered),
        100.0,
        "the ship behind the rock should be unharmed"
    );
    let rock_now = app.world().get::<Health>(rock).map_or(0.0, |h| h.current);
    assert!(rock_now < rock_health, "the rock should take the hit");
}

/// In a rock's shadow, a mine is hidden while it settles; once live, its warning light
/// gives it away.
#[test]
fn a_live_mine_shows_in_the_dark() {
    let (mut app, observer, ship) = visibility_scene();
    app.world_mut().despawn(ship);
    let mine = spawn_test_mine(&mut app, Vec2::new(4.0, 0.0));
    let live_tick = app.world().resource::<SimTick>().0 + 10;
    app.world_mut()
        .entity_mut(mine)
        .insert(Mine::Settling { live_tick });
    app.update();
    app.update();
    assert!(!sees(&app, observer, mine), "it has no light yet");
    run_until(&mut app, 32, |app| sees(app, observer, mine));
    assert!(sees(&app, observer, mine), "its light gives it away");
}

/// A mine takes its full delay to go off, and a fast ship gets clear in time.
#[test]
fn fast_ship_outruns_a_mine() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let mine = spawn_test_mine(&mut app, Vec2::new(0.0, 2.5));
    let ship = spawn_test_ship(&mut app, Vec2::new(-6.0, 0.0));
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(LinearVelocity(Vec2::new(25.0, 0.0)));
    let armed = |app: &mut App| matches!(app.world().get::<Mine>(mine), Some(Mine::Armed { .. }));
    run_until(&mut app, 32, armed);
    assert!(armed(&mut app), "the pass should arm the mine");
    run_until(&mut app, 128, |app| app.world().get_entity(mine).is_err());
    app.update();
    assert_eq!(
        shield(&app, ship),
        100.0,
        "the fast ship should be out of reach"
    );
}

/// Shooting a mine sets it off, and its blast sets off the next one.
#[test]
fn shot_mine_sets_off_its_neighbour() {
    let mut app = empty_app();
    let shot = spawn_test_mine(&mut app, Vec2::new(0.0, 15.0));
    let neighbour = spawn_test_mine(&mut app, Vec2::new(4.5, 15.0));
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        ..default()
    });
    run_until(&mut app, 64, |app| app.world().get_entity(shot).is_err());
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    assert!(
        app.world().get_entity(shot).is_err(),
        "the shot mine should go off"
    );
    assert_eq!(
        app.world().get::<Mine>(neighbour),
        Some(&Mine::Idle),
        "nothing armed the neighbour"
    );
    for _ in 0..4 {
        app.update();
    }
    assert!(
        app.world().get_entity(neighbour).is_err(),
        "the blast should set off the neighbour"
    );
    assert_eq!(shield(&app, ship), 100.0, "the shooter is out of reach");
}

/// Star towards +X, a rock at (10, 0) shades a dark ship at (4, 0) (as in
/// `visibility_scene`). The seeker sees the lit ship in the open, though it is further
/// away, hunts it down and blows up on it.
#[test]
fn seeker_hunts_a_lit_ship_and_ignores_a_dark_one_in_shadow() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    let dark = spawn_test_ship(&mut app, Vec2::new(4.0, 0.0));
    let lit = spawn_test_ship(&mut app, Vec2::new(-16.0, 16.0));
    let seeker = spawn_test_seeker(&mut app, Vec2::new(4.0, 16.0));
    for _ in 0..3 {
        app.update();
    }
    assert!(
        !sees(&app, seeker, dark),
        "the dark ship hides in the shadow"
    );
    assert!(
        matches!(app.world().get::<Seeker>(seeker), Some(Seeker::Hunting { target, .. }) if *target == lit),
        "the seeker should hunt the lit ship: {:?}",
        app.world().get::<Seeker>(seeker)
    );
    run_until(&mut app, 256, |app| app.world().get_entity(seeker).is_err());
    assert!(
        app.world().get_entity(seeker).is_err(),
        "the seeker should reach the lit ship and explode"
    );
    app.update(); // damage is applied the tick after the blast
    assert!(
        shield(&app, lit) < 70.0,
        "the lit ship should be hit: {}",
        shield(&app, lit)
    );
    assert_eq!(
        shield(&app, dark),
        100.0,
        "the dark ship should be untouched"
    );
}

/// A drifting seeker can't see a ship behind a rock, but hears it thrust hard and searches
/// where it heard it. Easing along makes no noise.
#[test]
fn seeker_searches_where_it_hears_a_ship_it_cannot_see() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    let ship = spawn_test_ship(&mut app, Vec2::new(4.0, 0.0));
    let seeker = spawn_test_seeker(&mut app, Vec2::new(24.0, 0.0));
    let state = |app: &App| *app.world().get::<Seeker>(seeker).unwrap();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::NEG_X * 0.5,
        },
        ..default()
    });
    for _ in 0..16 {
        app.update();
    }
    assert!(
        matches!(state(&app), Seeker::Drifting { .. }),
        "easing along is quiet: {:?}",
        state(&app)
    );

    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::NEG_X,
        },
        ..default()
    });
    run_until(&mut app, 8, |app| {
        matches!(state(app), Seeker::Searching { .. })
    });
    let Seeker::Searching { point, .. } = state(&app) else {
        panic!("should search: {:?}", state(&app))
    };
    assert!(
        point.distance(pos(&app, ship)) < 2.0,
        "searches where it heard the ship: {point}"
    );
    assert!(!sees(&app, seeker, ship), "the ship is heard, not seen");
}

/// Once its fuel is gone, a seeker stops thrusting and stays a dud.
#[test]
fn seeker_gives_up_when_out_of_fuel() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    app.world_mut().resource_mut::<SeekerConfig>().fuel_ticks = 32;
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let seeker = spawn_test_seeker(&mut app, Vec2::new(0.0, 28.0));
    app.update();
    // Flying away, faster than the seeker gets on 0.5 s of fuel.
    app.world_mut()
        .entity_mut(ship)
        .insert(LinearVelocity(Vec2::new(0.0, -10.0)));
    let spent = |app: &mut App| app.world().get::<Seeker>(seeker) == Some(&Seeker::Spent);
    run_until(&mut app, 64, spent);
    assert!(
        spent(&mut app),
        "the seeker should run out of fuel: {:?}",
        app.world().get::<Seeker>(seeker)
    );
    let velocity = app.world().get::<LinearVelocity>(seeker).unwrap().0;
    assert!(
        velocity.y < -3.0,
        "the seeker should have chased the ship: {velocity}"
    );
    for _ in 0..64 {
        app.update();
    }
    assert!(spent(&mut app), "a spent seeker should stay spent");
    let drift = app.world().get::<LinearVelocity>(seeker).unwrap().0;
    assert!(
        drift.distance(velocity) < 0.01,
        "a spent seeker should not thrust: {velocity} -> {drift}"
    );
    assert_eq!(shield(&app, ship), 100.0, "the ship should get away");
}

/// A hunting seeker keeps a target that gets beyond its acquire range for as long as it
/// sees it, out to its sight range; farther away, it loses it and searches.
#[test]
fn a_hunting_seeker_keeps_its_target_out_to_its_sight_range() {
    let mut app = empty_app();
    let config = app.world().resource::<SeekerConfig>().clone();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -20.0));
    let seeker = spawn_test_seeker(&mut app, Vec2::ZERO);
    let state = |app: &App| *app.world().get::<Seeker>(seeker).unwrap();
    for _ in 0..3 {
        app.update();
    }
    assert!(
        matches!(state(&app), Seeker::Hunting { target, .. } if target == ship),
        "{:?}",
        state(&app)
    );

    let keep = (config.acquire_range + config.sight_range) * 0.5;
    let to = pos(&app, seeker) + Vec2::NEG_Y * keep;
    teleport(&mut app, ship, to);
    assert!(
        matches!(state(&app), Seeker::Hunting { target, .. } if target == ship),
        "kept: {:?}",
        state(&app)
    );

    let to = pos(&app, seeker) + Vec2::NEG_Y * (config.sight_range + 5.0);
    teleport(&mut app, ship, to);
    assert!(!sees(&app, seeker, ship), "beyond its sight range");
    assert!(
        matches!(state(&app), Seeker::Searching { .. }),
        "lost: {:?}",
        state(&app)
    );
}

/// Hiding in a rock's shadow makes a hunting seeker search where it lost the ship; slipping
/// away from there shakes it off.
#[test]
fn hiding_and_slipping_away_shakes_off_a_seeker() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    let ship = spawn_test_ship(&mut app, Vec2::new(4.0, -8.0));
    let seeker = spawn_test_seeker(&mut app, Vec2::new(4.0, 18.0));
    for _ in 0..3 {
        app.update();
    }
    assert!(matches!(
        app.world().get::<Seeker>(seeker),
        Some(Seeker::Hunting { .. })
    ));
    teleport(&mut app, ship, Vec2::new(4.0, 0.0));
    let state = |app: &App| *app.world().get::<Seeker>(seeker).unwrap();
    let Seeker::Searching { point, .. } = state(&app) else {
        panic!(
            "the seeker should search where it lost the ship: {:?}",
            state(&app)
        )
    };
    assert!(point.distance(Vec2::new(4.0, 0.0)) < 1.0, "{point}");

    // Well out of its range by the time it gets there.
    teleport(&mut app, ship, Vec2::new(4.0, -60.0));
    run_until(&mut app, 256, |app| {
        !matches!(state(app), Seeker::Searching { .. })
    });
    assert!(
        matches!(state(&app), Seeker::Drifting { .. }),
        "the seeker should give up: {:?}",
        state(&app)
    );
    assert_eq!(shield(&app, ship), 100.0);
}

/// A seeker that hunts a ship behind a rock flies into the rock and explodes there; the
/// rock takes the blast.
#[test]
fn seeker_explodes_on_a_rock_in_its_way() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(4.0, 0.0), 1.5);
    // Within sensor range, so it sees the ship through the rock.
    let seeker = spawn_test_seeker(&mut app, Vec2::new(7.5, 0.0));
    app.update();
    let rock_health = health(&app, rock);
    run_until(&mut app, 128, |app| app.world().get_entity(seeker).is_err());
    assert!(
        app.world().get_entity(seeker).is_err(),
        "the seeker should hit the rock"
    );
    app.update();
    let rock_now = app.world().get::<Health>(rock).map_or(0.0, |h| h.current);
    assert!(rock_now < rock_health, "the rock should take the blast");
    assert_eq!(shield(&app, ship), 100.0, "the rock should shield the ship");
}

/// A grappler latches its beam onto a ship it sees. A rock pushed into the line of sight
/// breaks the beam, and the drone backs off, then comes back for another go.
#[test]
fn grappler_latches_onto_a_seen_ship_and_a_rock_breaks_the_beam() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let drone = spawn_test_grappler(&mut app, Vec2::new(0.0, 12.0));
    let reeling = |app: &mut App| grappler(app, drone) == Grappler::Reeling { target: ship };
    run_until(&mut app, 32, reeling);
    assert!(
        reeling(&mut app),
        "the grappler should latch on: {:?}",
        grappler(&app, drone)
    );
    assert!(
        matches!(app.world().get::<TractorBeam>(drone), Some(TractorBeam::Attached { target, .. }) if *target == ship),
        "its beam should hold the ship: {:?}",
        app.world().get::<TractorBeam>(drone)
    );

    let between = (pos(&app, ship) + pos(&app, drone)) / 2.0;
    spawn_test_asteroid(&mut app, between, 0.6);
    let retreating = |app: &mut App| matches!(grappler(app, drone), Grappler::Retreating { target, .. } if target == ship);
    run_until(&mut app, 8, retreating);
    assert!(
        retreating(&mut app),
        "the rock should break the beam: {:?}",
        grappler(&app, drone)
    );
    assert!(!matches!(
        app.world().get::<TractorBeam>(drone),
        Some(TractorBeam::Attached { .. })
    ));

    let retreat_ticks = app.world().resource::<GrapplerConfig>().retreat_ticks;
    run_until(&mut app, retreat_ticks + 8, |app| !retreating(app));
    assert!(
        matches!(
            grappler(&app, drone),
            Grappler::Drifting | Grappler::Approaching { .. }
        ),
        "the grappler should look for a ship again: {:?}",
        grappler(&app, drone)
    );
}

/// A grappler that loses its target in a rock's shadow flies to where it lost it, and
/// finds it there by its sensor.
#[test]
fn grappler_searches_where_it_lost_a_ship() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    let ship = spawn_test_ship(&mut app, Vec2::new(4.0, -8.0));
    let drone = spawn_test_grappler(&mut app, Vec2::new(4.0, 18.0));
    app.update();
    app.update();
    assert_eq!(
        grappler(&app, drone),
        Grappler::Approaching { target: ship }
    );
    teleport(&mut app, ship, Vec2::new(4.0, 0.0));
    let Grappler::Searching { point, .. } = grappler(&app, drone) else {
        panic!("the grappler should search: {:?}", grappler(&app, drone))
    };
    assert!(point.distance(Vec2::new(4.0, 0.0)) < 1.0, "{point}");
    run_until(&mut app, 64 * 4, |app| {
        grappler(app, drone) == Grappler::Approaching { target: ship }
    });
    assert_eq!(
        grappler(&app, drone),
        Grappler::Approaching { target: ship },
        "it should find the ship again"
    );
}

/// Once latched on, a grappler drags a ship that doesn't fight back into the nearest rock.
/// The drone stops short of the rock, so it survives.
#[test]
fn grappler_drags_a_ship_towards_the_nearest_rock() {
    let mut app = empty_app();
    let rock_at = Vec2::new(-20.0, 0.0);
    spawn_test_asteroid(&mut app, rock_at, 2.0);
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let drone = spawn_test_grappler(&mut app, Vec2::new(0.0, 12.0));
    run_until(&mut app, 256, |app| pos(app, ship).distance(rock_at) < 5.0);
    let distance = pos(&app, ship).distance(rock_at);
    assert!(
        distance < 5.0,
        "the ship should be dragged to the rock: {distance}, {:?}",
        grappler(&app, drone)
    );
    for _ in 0..64 {
        app.update();
    }
    assert!(
        app.world().get_entity(drone).is_ok(),
        "the grappler should not wreck itself on the rock"
    );
}

/// Two cannon shots bring a grappler down.
#[test]
fn two_shots_destroy_a_grappler() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let drone = spawn_test_grappler(&mut app, Vec2::new(0.0, 25.0));
    fit_weapon(&mut app, ship, WeaponKind::Cannon);
    app.update();
    let shoot = |app: &mut App| {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            fire: true,
            ..default()
        });
        app.update();
        app.world_mut()
            .entity_mut(ship)
            .insert(ShipInput::default());
    };
    let whole = health(&app, drone);
    shoot(&mut app);
    run_until(&mut app, 64, |app| health(app, drone) < whole);
    // Nothing else of the first shot hits it.
    run_ticks(&mut app, 16);
    assert!(app.world().get_entity(drone).is_ok(), "one isn't enough");
    shoot(&mut app);
    run_until(&mut app, 64, |app| app.world().get_entity(drone).is_err());
}

/// A drone shot down leaves one break-up where it was, with its motion and size, and that is
/// gone again soon.
#[test]
fn a_drone_shot_down_breaks_up_once() {
    let mut app = empty_app();
    let at = Vec2::new(0.0, 25.0);
    let velocity = Vec2::new(3.0, -1.0);
    let drone = spawn_test_grappler(&mut app, at);
    app.world_mut()
        .entity_mut(drone)
        .insert(avian2d::prelude::LinearVelocity(velocity));
    app.update();
    assert!(breakups(&mut app).is_empty(), "nothing broke yet");
    // Two killing hits at once break it once.
    hit(&mut app, drone, 1000.0);
    hit(&mut app, drone, 1000.0);
    app.update();
    assert!(app.world().get_entity(drone).is_err());
    let broken = breakups(&mut app);
    assert_eq!(broken.len(), 1);
    let (breakup, spot) = broken[0];
    assert_eq!(breakup.of, Breakable::Grappler);
    assert!(spot.distance(at) < 0.2, "{spot}");
    assert!(breakup.velocity.distance(velocity) < 0.1, "{breakup:?}");
    let radius = app.world().resource::<GrapplerConfig>().radius;
    assert!((breakup.radius - radius).abs() < 0.01, "{breakup:?}");

    for _ in 0..=kyper_sim::breakup::BREAKUP_TICKS {
        app.update();
    }
    assert!(breakups(&mut app).is_empty());
}

/// Each kind breaks up as what it is; what explodes doesn't get a break-up on top.
#[test]
fn everything_small_breaks_up_as_what_it_is_unless_it_explodes() {
    use kyper_sim::mine::mine_bundle;
    use kyper_sim::seeker::seeker_bundle;
    let mut app = empty_app();
    let owner = spawn_test_ship(&mut app, Vec2::new(0.0, -60.0));
    let (nest, scavenger) = spawn_test_nest(&mut app, Vec2::new(0.0, 30.0));
    let guards = app.world().resource::<GuardConfig>().clone();
    let scout = app
        .world_mut()
        .spawn(guard_scout_bundle(
            &guards,
            Vec2::new(40.0, 0.0),
            Dir2::X,
            Vec2::new(60.0, 0.0),
        ))
        .id();
    let guard_probe = spawn_guard_probe(
        &mut app.world_mut().commands(),
        &guards,
        Vec2::new(-40.0, 0.0),
        0,
    );
    app.world_mut().flush();
    give_items(&mut app, owner, ItemKind::Decoy, 1);
    give_items(&mut app, owner, ItemKind::BasicProbe, 1);
    launch_item(&mut app, owner, ItemKind::Decoy, Vec2::NEG_X);
    launch_item(&mut app, owner, ItemKind::BasicProbe, Vec2::X);
    let decoy = only::<Decoy>(&mut app);
    let probe = only::<Probe>(&mut app);
    let rigs = app.world().resource::<RigConfig>().clone();
    let rig = app
        .world_mut()
        .spawn((
            Rig::default(),
            Breakable::Rig(RigKind::Mining),
            Machine {
                kind: MachineKind::Rig(RigKind::Mining),
                owner: Owner::Ship(Name::new("Ship")),
                state: MachineState::Loose,
            },
            kyper_sim::machine::machine_physics(&rigs.mining.body),
            Health::new(rigs.mining.body.max_health),
            avian2d::prelude::Position(Vec2::new(-20.0, 20.0)),
        ))
        .id();
    app.update();
    for (target, kind) in [
        (nest, Breakable::Nest),
        (scavenger, Breakable::Scavenger),
        (scout, Breakable::GuardScout),
        (guard_probe, Breakable::GuardProbe),
        (decoy, Breakable::Decoy),
        (probe, Breakable::Probe),
        (rig, Breakable::Rig(RigKind::Mining)),
    ] {
        let before = breakups(&mut app).len();
        hit(&mut app, target, 1000.0);
        app.update();
        let broken = breakups(&mut app);
        assert_eq!(broken.len(), before + 1, "{kind:?}");
        assert!(broken.iter().any(|(breakup, _)| breakup.of == kind));
    }
    let before = breakups(&mut app).len();
    let mines = app.world().resource::<MineConfig>().clone();
    let seekers = app.world().resource::<SeekerConfig>().clone();
    let mine = app
        .world_mut()
        .spawn(mine_bundle(&mines, MineKind::Field, Vec2::new(-20.0, 40.0)))
        .id();
    let seeker = app
        .world_mut()
        .spawn(seeker_bundle(&seekers, Vec2::new(20.0, 40.0)))
        .id();
    app.update();
    hit(&mut app, mine, 1000.0);
    hit(&mut app, seeker, 1000.0);
    app.update();
    assert!(app.world().get_entity(mine).is_err());
    assert!(app.world().get_entity(seeker).is_err());
    assert!(breakups(&mut app).len() <= before);
}

/// What goes without being destroyed leaves no break-up: a flat battery, or the match's end.
#[test]
fn nothing_breaks_up_by_just_going() {
    let mut app = empty_app();
    let owner = spawn_test_ship(&mut app, Vec2::ZERO);
    spawn_test_grappler(&mut app, Vec2::new(0.0, 80.0));
    app.world_mut().resource_mut::<DecoyConfig>().battery_ticks = 10;
    give_items(&mut app, owner, ItemKind::Decoy, 1);
    launch_item(&mut app, owner, ItemKind::Decoy, Vec2::NEG_X);
    let decoy = only::<Decoy>(&mut app);
    for _ in 0..12 {
        app.update();
        assert!(breakups(&mut app).is_empty());
    }
    assert!(
        app.world().get_entity(decoy).is_err(),
        "its battery is flat"
    );

    app.world_mut()
        .resource_mut::<NextState<MatchState>>()
        .set(MatchState::Idle);
    for _ in 0..3 {
        app.update();
        assert!(breakups(&mut app).is_empty());
    }
}

fn nest_units(app: &App, nest: Entity) -> u32 {
    app.world().get::<Nest>(nest).unwrap().substances.units()
}

/// A scavenger tows a canister left alone home, where its substances go into the nest's
/// store.
#[test]
fn scavenger_brings_an_unattended_canister_to_its_nest() {
    let mut app = empty_app();
    let (nest, drone) = spawn_test_nest(&mut app, Vec2::ZERO);
    spawn_test_ship(&mut app, Vec2::new(0.0, -70.0));
    let canister = spawn_loose_canister(&mut app, Vec2::new(-25.0, 4.0), 6);
    let start_units = nest_units(&app, nest);

    run_until(&mut app, 64 * 15, |app| {
        app.world().get_entity(canister).is_err()
    });
    assert!(
        app.world().get_entity(canister).is_err(),
        "the canister should be delivered: {:?} at {}",
        task(&app, drone),
        pos(&app, canister),
    );
    assert_eq!(nest_units(&app, nest), start_units + 6);
    assert_eq!(task(&app, drone), TugTask::Waiting);
}

/// A ship that beams a scavenger's load makes it let go and keeps the load.
#[test]
fn a_ship_beams_the_load_away_from_a_scavenger() {
    let mut app = empty_app();
    let (_, drone) = spawn_test_nest(&mut app, Vec2::ZERO);
    let canister = {
        use kyper_sim::canister::canister_physics;
        let config = app.world().resource::<CanisterConfig>().clone();
        let position = Vec2::new(20.0, 0.0);
        app.world_mut()
            .spawn((
                Canister::unowned(brack(4)),
                canister_physics(&config),
                Health::new(config.max_health),
                avian2d::prelude::Position(position),
                Transform::from_translation(position.extend(0.0)),
            ))
            .id()
    };
    let towing = |app: &mut App| task(app, drone).load() == Some(canister);
    run_until(&mut app, 64 * 4, towing);
    assert!(
        towing(&mut app),
        "the drone should latch on: {:?}",
        task(&app, drone)
    );

    let ship_at = pos(&app, canister) + Vec2::new(0.0, -10.0);
    let ship = spawn_test_ship(&mut app, ship_at);
    let aim = pos(&app, canister) - ship_at;
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim,
        ..default()
    });
    let let_go = |app: &mut App| task(app, drone).load() != Some(canister);
    run_until(&mut app, 16, let_go);
    assert!(
        matches!(app.world().get::<TractorBeam>(ship), Some(TractorBeam::Attached { target, .. }) if *target == canister),
        "the ship should hold the canister: {:?}",
        app.world().get::<TractorBeam>(ship)
    );
    for _ in 0..32 {
        app.update();
    }
    assert_eq!(
        task(&app, drone),
        TugTask::Waiting,
        "the drone should let go and leave the canister alone"
    );
    assert!(!matches!(
        app.world().get::<TractorBeam>(drone),
        Some(TractorBeam::Attached { .. })
    ));
}

/// Shooting a nest open spills its store as pickups.
#[test]
fn destroying_a_nest_spills_its_store() {
    let mut app = empty_app();
    let (nest, _) = spawn_test_nest(&mut app, Vec2::new(0.0, 30.0));
    app.world_mut().get_mut::<Nest>(nest).unwrap().substances = brack(17);
    app.update();
    hit(&mut app, nest, 1000.0);
    for _ in 0..2 {
        app.update();
    }
    assert!(
        app.world().get_entity(nest).is_err(),
        "the nest should be destroyed"
    );
    assert_eq!(loose_units(&mut app), 17);
}
