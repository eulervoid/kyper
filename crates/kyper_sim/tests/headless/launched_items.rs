//! What ships launch and drop: smoke, flares, decoys, mines, rockets, probes.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// A at (20, 0) and B at (4, 0) on either side of the rock at (10, 0), B in its shadow:
/// neither sees the other, and neither remembers the other.
fn probe_scene() -> (App, Entity, Entity) {
    let (mut app, a, b) = visibility_scene();
    teleport(&mut app, a, Vec2::new(20.0, 0.0));
    assert!(!sees(&app, a, b) && !sees(&app, b, a));
    for ship in [a, b] {
        app.world_mut()
            .get_mut::<Sight>(ship)
            .unwrap()
            .contacts
            .clear();
    }
    (app, a, b)
}

/// Smoke dropped by a lit ship in plain view hides it within a moment, and once it has
/// thinned out and is gone, the ship is in view again.
#[test]
fn smoke_hides_a_ship_until_it_thins_out() {
    let (mut app, a, b) = visibility_scene();
    {
        let mut config = app.world_mut().resource_mut::<SmokeConfig>();
        config.lifetime_ticks = 128;
        config.thin_ticks = 32;
    }
    teleport(&mut app, b, Vec2::new(4.0, -12.0));
    assert!(sees(&app, a, b), "lit, 32 m away");
    give_items(&mut app, b, ItemKind::Smoke, 1);
    launch_item(&mut app, b, ItemKind::Smoke, Vec2::Y);
    assert_eq!(item_count(&app, b, ItemKind::Smoke), 0);
    let smoke = |app: &mut App| {
        app.world_mut()
            .query::<&FogCloud>()
            .iter(app.world())
            .filter(|cloud| cloud.kind() == FogKind::Smoke)
            .count()
    };
    assert_eq!(smoke(&mut app), 1);
    for _ in 0..48 {
        app.update();
    }
    assert!(!sees(&app, a, b), "in the smoke");
    for _ in 0..96 {
        app.update();
    }
    assert_eq!(smoke(&mut app), 0, "gone");
    assert!(sees(&app, a, b), "in view again");
}

/// A flare shot towards a ship hiding in a rock's shadow lights it up, until it burns out.
#[test]
fn a_flare_lights_up_a_ship_in_a_shadow_until_it_burns_out() {
    let (mut app, a, b) = visibility_scene();
    {
        let mut config = app.world_mut().resource_mut::<FlareConfig>();
        // It stops about 12 m out, 7 m short of B.
        config.launch_speed = 12.0 * config.damping;
        config.burn_ticks = 192;
    }
    assert!(!sees(&app, a, b), "20 m away in the shadow");
    give_items(&mut app, a, ItemKind::Flare, 1);
    launch_item(&mut app, a, ItemKind::Flare, Vec2::NEG_Y);
    let flares = |app: &mut App| {
        app.world_mut()
            .query::<(&Flare, &avian2d::prelude::Position)>()
            .iter(app.world())
            .map(|(_, position)| position.0)
            .collect::<Vec<_>>()
    };
    for _ in 0..128 {
        app.update();
    }
    let [flare] = flares(&mut app)[..] else {
        panic!("one flare: {:?}", flares(&mut app));
    };
    assert!(
        flare.distance(Vec2::new(4.0, 0.0)) < 12.0,
        "near B: {flare}"
    );
    assert!(sees(&app, a, b), "lit by the flare");
    for _ in 0..64 {
        app.update();
    }
    assert!(flares(&mut app).is_empty(), "burnt out");
    assert!(!sees(&app, a, b), "in the dark again");
}

/// A decoy sounds like a ship's engine, and another ship's probe pings it as if it were
/// one.
#[test]
fn a_decoy_is_heard_and_pinged_like_a_ship() {
    let (mut app, a, b) = probe_scene();
    give_items(&mut app, b, ItemKind::Decoy, 1);
    give_items(&mut app, a, ItemKind::BasicProbe, 1);
    // Along the rock's shadow, so A doesn't see it.
    launch_item(&mut app, b, ItemKind::Decoy, Vec2::NEG_X);
    let mut decoys = app.world_mut().query_filtered::<Entity, With<Decoy>>();
    let [decoy] = decoys.iter(app.world()).collect::<Vec<_>>()[..] else {
        panic!("one decoy");
    };
    app.update();
    let tick = app.world().resource::<SimTick>().0;
    let heard = app
        .world()
        .resource::<Noises>()
        .heard(a, Vec2::new(-20.0, 0.0), &Sight::default(), tick - 1..tick)
        .copied();
    assert!(
        heard.is_some_and(|noise| noise.source == decoy),
        "an engine: {heard:?}"
    );
    launch_item(&mut app, a, ItemKind::BasicProbe, Vec2::new(-1.0, 0.7));
    for _ in 0..64 {
        app.update();
    }
    let pinged: Vec<Entity> = contacts(&app, a)
        .iter()
        .map(|contact| contact.ship)
        .collect();
    assert!(!sees(&app, a, decoy), "a ping, not sight");
    assert!(pinged.contains(&decoy), "{pinged:?}");
    let own: Vec<Entity> = contacts(&app, b)
        .iter()
        .map(|contact| contact.ship)
        .collect();
    assert!(!own.contains(&decoy), "not by its own ship's probes");
}

/// A mine dropped behind a ship stays inert while the ship gets clear; once live, it is
/// anybody's: a ship that stayed by it sets it off.
#[test]
fn a_dropped_mine_spares_its_ship_for_a_moment_then_arms() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::Mine, 1);
    launch_item(&mut app, ship, ItemKind::Mine, Vec2::Y);
    assert_eq!(item_count(&app, ship, ItemKind::Mine), 0);
    let mine = |app: &mut App| {
        app.world_mut()
            .query::<(&Mine, &avian2d::prelude::Position)>()
            .iter(app.world())
            .map(|(mine, position)| (*mine, position.0))
            .next()
    };
    let Some((Mine::Settling { live_tick }, spot)) = mine(&mut app) else {
        panic!("settling: {:?}", mine(&mut app));
    };
    assert!(spot.y < -1.0, "behind the ship: {spot}");
    while app.world().resource::<SimTick>().0 < live_tick {
        assert!(matches!(mine(&mut app), Some((Mine::Settling { .. }, _))));
        app.update();
    }
    app.update();
    assert!(
        matches!(mine(&mut app), Some((Mine::Armed { .. }, _))),
        "{:?}",
        mine(&mut app)
    );
}

/// A rocket leaves slowly, speeds up to its top speed and blows up the ship in its way.
#[test]
fn a_rocket_speeds_up_and_blows_up_what_it_hits() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let a = spawn_test_ship(&mut app, Vec2::ZERO);
    let b = spawn_test_ship(&mut app, Vec2::new(0.0, 60.0));
    app.update();
    give_items(&mut app, a, ItemKind::Rocket, 1);
    launch_item(&mut app, a, ItemKind::Rocket, Vec2::Y);
    assert_eq!(item_count(&app, a, ItemKind::Rocket), 0);
    let speed = |app: &mut App| -> Option<f32> {
        app.world_mut()
            .query::<(&Projectile, &LinearVelocity)>()
            .iter(app.world())
            .find(|(projectile, _)| projectile.kind == ProjectileKind::Rocket)
            .map(|(_, velocity)| velocity.length())
    };
    let launch_speed = speed(&mut app).expect("a rocket in flight");
    let config = app.world().resource::<RocketConfig>().clone();
    assert!(launch_speed < config.launch_speed + 5.0, "{launch_speed}");
    for _ in 0..30 {
        app.update();
    }
    let later = speed(&mut app).expect("still flying");
    assert!(later > launch_speed + 20.0, "{launch_speed} -> {later}");
    let shield_before = app.world().get::<Shield>(b).unwrap().max;
    for _ in 0..64 {
        app.update();
    }
    assert!(speed(&mut app).is_none(), "exploded");
    let shield = app.world().get::<Shield>(b).unwrap().charge;
    assert!(shield < shield_before - 50.0, "{shield}");
}

/// A rocket fired from a ship drifting sideways flies along the turret, not off at an angle.
#[test]
fn a_rocket_flies_along_the_turret_from_a_drifting_ship() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let a = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    app.world_mut()
        .entity_mut(a)
        .insert(LinearVelocity(Vec2::new(25.0, 10.0)));
    give_items(&mut app, a, ItemKind::Rocket, 1);
    launch_item(&mut app, a, ItemKind::Rocket, Vec2::Y);
    for _ in 0..20 {
        app.update();
        let velocity = app
            .world_mut()
            .query::<(&Projectile, &LinearVelocity)>()
            .iter(app.world())
            .find(|(projectile, _)| projectile.kind == ProjectileKind::Rocket)
            .map(|(_, velocity)| velocity.0)
            .expect("a rocket in flight");
        assert!(velocity.x.abs() < 0.01 && velocity.y > 10.0, "{velocity}");
    }
}

/// An EMP rocket takes no shield, but the ship it hits drifts on without answering its
/// pilot, spinning as it was, until the pulse wears off.
#[test]
fn an_emp_rocket_leaves_a_ship_drifting() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let a = spawn_test_ship(&mut app, Vec2::ZERO);
    let b = spawn_test_ship(&mut app, Vec2::new(0.0, 40.0));
    app.update();
    give_items(&mut app, a, ItemKind::EmpRocket, 1);
    launch_item(&mut app, a, ItemKind::EmpRocket, Vec2::Y);
    assert_eq!(item_count(&app, a, ItemKind::EmpRocket), 0);
    let mut waited = 0;
    while controls(&app, b) == ShipControls::Online {
        app.update();
        waited += 1;
        assert!(waited < 200, "never hit");
    }
    assert_eq!(controls(&app, a), ShipControls::Online, "far enough away");
    let full = app.world().get::<Shield>(b).unwrap().max;
    assert_eq!(app.world().get::<Shield>(b).unwrap().charge, full);

    let drift = Vec2::new(6.0, 0.0);
    app.world_mut().entity_mut(b).insert(LinearVelocity(drift));
    let pilot_input = ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::NEG_X,
        },
        brake: true,
        fire: true,
        aim: Vec2::X,
        ..default()
    };
    let disable_ticks = app.world().resource::<RocketConfig>().emp.disable_ticks;
    for _ in 0..disable_ticks - 10 {
        app.world_mut().entity_mut(b).insert(pilot_input);
        app.update();
    }
    let velocity = app.world().get::<LinearVelocity>(b).unwrap().0;
    assert!(
        velocity.x > 1.0 && velocity.x <= drift.x,
        "drifts on: {velocity}"
    );
    let shots = app
        .world_mut()
        .query::<&Projectile>()
        .iter(app.world())
        .count();
    assert_eq!(shots, 0, "its gun is dead too");

    for _ in 0..64 {
        app.world_mut().entity_mut(b).insert(pilot_input);
        app.update();
    }
    assert_eq!(controls(&app, b), ShipControls::Online);
    let later = app.world().get::<LinearVelocity>(b).unwrap().0;
    assert!(
        later.x < velocity.x - 3.0,
        "flies again: {velocity} -> {later}"
    );
}

/// An EMP mine disables the ships in its radius, but not one behind a rock or out of reach.
#[test]
fn an_emp_mine_disables_the_ships_in_its_radius_that_no_rock_covers() {
    let mut app = empty_app();
    let config = app.world().resource::<MineConfig>().clone();
    let near = spawn_test_ship(&mut app, Vec2::new(0.0, 3.0));
    let in_reach = spawn_test_ship(&mut app, Vec2::new(0.0, -10.0));
    let covered = spawn_test_ship(&mut app, Vec2::new(11.0, 0.0));
    let far = spawn_test_ship(&mut app, Vec2::new(-20.0, 0.0));
    spawn_test_asteroid(&mut app, Vec2::new(5.5, 0.0), 2.0);
    app.world_mut().spawn(kyper_sim::mine::mine_bundle(
        &config,
        MineKind::Emp,
        Vec2::ZERO,
    ));
    for _ in 0..config.arm_ticks + 10 {
        app.update();
    }
    let disabled = |ship| matches!(controls(&app, ship), ShipControls::Disabled { .. });
    assert!(disabled(near));
    assert!(disabled(in_reach));
    assert!(!disabled(covered), "behind the rock");
    assert!(!disabled(far));
    let shield = app.world().get::<Shield>(near).unwrap();
    assert_eq!(shield.charge, shield.max, "no damage");
}

/// A charging gun hit by an EMP loses its charge instead of firing it.
#[test]
fn an_emp_fizzles_a_charging_shot() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.world_mut()
        .entity_mut(ship)
        .insert(Weapons::new(WeaponKind::ChargeCannon));
    app.update();
    let charging = ShipInput {
        aim: Vec2::Y,
        fire: true,
        ..default()
    };
    for _ in 0..20 {
        app.world_mut().entity_mut(ship).insert(charging);
        app.update();
    }
    let until_tick = app.world().resource::<SimTick>().0 + 30;
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipControls::Disabled { until_tick });
    for _ in 0..10 {
        app.update();
    }
    let shots = app
        .world_mut()
        .query::<&Projectile>()
        .iter(app.world())
        .count();
    assert_eq!(shots, 0);
}

/// A basic probe shot past the rock finds B in its shadow: a ping for A, not sight. The
/// probe came out of A's hold, and launching it exposed A.
#[test]
fn a_basic_probe_pings_a_ship_behind_a_rock() {
    let (mut app, a, b) = probe_scene();
    give_items(&mut app, a, ItemKind::BasicProbe, 2);
    let tick = app.world().resource::<SimTick>().0;
    launch_item(&mut app, a, ItemKind::BasicProbe, Vec2::new(-1.0, 0.7));
    assert_eq!(item_count(&app, a, ItemKind::BasicProbe), 1);
    assert_eq!(probes(&mut app).len(), 1);
    assert!(
        app.world().get::<Exposure>(a).unwrap().until_tick > tick + 2,
        "launching exposes the ship"
    );
    for _ in 0..64 {
        app.update();
    }
    assert!(!sees(&app, a, b), "a ping, not sight");
    let found = contacts(&app, a);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].ship, b);
    assert!(found[0].position.distance(Vec2::new(4.0, 0.0)) < 0.5);
    assert!(contacts(&app, b).is_empty(), "B isn't told");
}

/// A ping tracks the ship: A knows where B is as B flies off, until the track runs out.
/// The basic probe flies on at its launch speed meanwhile.
#[test]
fn a_ping_tracks_the_ship_until_the_track_runs_out() {
    use avian2d::prelude::LinearVelocity;
    let (mut app, a, b) = probe_scene();
    give_items(&mut app, a, ItemKind::BasicProbe, 1);
    launch_item(&mut app, a, ItemKind::BasicProbe, Vec2::new(-1.0, 0.7));
    let [(probe, ..)] = probes(&mut app)[..] else {
        panic!("one probe");
    };
    let launch_speed = app.world().get::<LinearVelocity>(probe).unwrap().length();
    for _ in 0..64 {
        app.update();
    }
    let speed = app.world().get::<LinearVelocity>(probe).unwrap().length();
    assert!(
        (speed - launch_speed).abs() < 0.5,
        "{launch_speed} -> {speed}"
    );
    let tracks = app.world().get::<Sight>(a).unwrap().tracks.clone();
    assert_eq!(tracks.len(), 1, "{tracks:?}");

    // Farther off than A sees, and out of the probe's range.
    let away = Vec2::new(-180.0, -100.0);
    teleport(&mut app, b, away);
    app.update();
    assert!(!sees(&app, a, b));
    let found = contacts(&app, a);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind, ContactKind::Tracked);
    assert!(found[0].position.distance(away) < 1.0, "{found:?}");

    // The last ping, before B left, renewed the track for this long.
    let track_ticks = app.world().resource::<ProbeConfig>().track_ticks;
    for _ in 0..track_ticks + 64 {
        app.update();
    }
    assert!(app.world().get::<Sight>(a).unwrap().tracks.is_empty());
    let tick = app.world().resource::<SimTick>().0;
    assert!(
        contacts(&app, a)
            .iter()
            .all(|contact| contact.tick + 32 < tick),
        "no longer followed"
    );
}

/// Without a probe in the hold, the button does nothing; a probe shot straight into the
/// rock breaks on it, having found nothing behind it.
#[test]
fn probes_need_the_item_and_a_clear_line() {
    let (mut app, a, b) = probe_scene();
    launch_item(&mut app, a, ItemKind::BasicProbe, Vec2::new(-1.0, 0.7));
    assert!(probes(&mut app).is_empty());

    give_items(&mut app, a, ItemKind::BasicProbe, 1);
    launch_item(&mut app, a, ItemKind::BasicProbe, Vec2::NEG_X);
    assert_eq!(probes(&mut app).len(), 1);
    for _ in 0..64 {
        app.update();
    }
    assert!(probes(&mut app).is_empty(), "broken on the rock");
    assert!(contacts(&app, a).iter().all(|contact| contact.ship != b));
}

/// A drone probe flies round the rock in its way to its goal, holds there and dies when
/// its battery is flat.
#[test]
fn a_drone_probe_flies_round_a_rock_and_holds_at_its_goal() {
    use avian2d::prelude::LinearVelocity;
    let (mut app, a, _) = probe_scene();
    give_items(&mut app, a, ItemKind::DroneProbe, 1);
    launch_item(&mut app, a, ItemKind::DroneProbe, Vec2::NEG_X);
    let [(drone, probe, _)] = probes(&mut app)[..] else {
        panic!("one drone");
    };
    let ProbeKind::Drone { goal } = probe.kind else {
        panic!("a drone: {probe:?}");
    };
    let config = app.world().resource::<ProbeConfig>().clone();
    assert!(goal.distance(Vec2::new(20.0 - config.drone_range, 0.0)) < 0.1);

    for _ in 0..12 * 64 {
        app.update();
    }
    let [(_, _, at)] = probes(&mut app)[..] else {
        panic!("still flying");
    };
    assert!(at.distance(goal) < 3.0, "at its goal {goal}: {at}");
    let speed = app.world().get::<LinearVelocity>(drone).unwrap().0.length();
    assert!(speed < 1.0, "holding: {speed}");

    for _ in 0..config.drone_battery_ticks {
        app.update();
    }
    assert!(probes(&mut app).is_empty(), "battery flat");
}
