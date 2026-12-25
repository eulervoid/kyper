//! AI pilots and the items they launch and drop.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// Puts `goal` into the pilot, which keeps it while nothing better comes up.
fn set_ai_goal(app: &mut App, ai: Entity, goal: AiGoal) {
    app.world_mut().get_mut::<AiPilot>(ai).unwrap().goal = goal;
}

/// Makes `ship` fly on at `velocity`.
fn fly_on(app: &mut App, ship: Entity, velocity: Vec2) {
    app.world_mut()
        .entity_mut(ship)
        .insert(avian2d::prelude::LinearDamping(0.0));
    set_velocity(app, ship, velocity);
}

/// A rock whose edge comes within `gap` of the line x = 0, left of it.
fn spawn_rock_beside_the_line(app: &mut App, y: f32, gap: f32) -> Entity {
    let rock = spawn_test_asteroid(app, Vec2::new(-20.0, y), 3.0);
    let shape = app.world().get::<AsteroidShape>(rock).unwrap();
    let reach = shape.vertices.iter().map(|v| v.x).fold(0.0, f32::max);
    teleport(app, rock, Vec2::new(-reach - gap, y));
    rock
}

#[test]
fn ai_fires_a_rocket_at_an_enemy_it_can_hit() {
    let mut app = empty_app();
    let ai = spawn_sharp_ai(&mut app, Vec2::ZERO);
    let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 22.0));
    app.update();
    give_items(&mut app, ai, ItemKind::Rocket, 1);
    let reaction = app.world().resource::<AiConfig>().reaction_ticks;
    assert!(
        !uses_item(&mut app, ai, ItemKind::Rocket, reaction - 4),
        "not before its reaction time"
    );
    assert!(uses_item(&mut app, ai, ItemKind::Rocket, 64));
    let own_shield = shield(&app, ai);
    for _ in 0..64 {
        app.update();
    }
    assert!(shield(&app, enemy) < 50.0, "hit: {}", shield(&app, enemy));
    assert_eq!(shield(&app, ai), own_shield, "out of its own blast");
}

/// The pilot sees the enemy past the rock, but the rocket would clip it.
#[test]
fn ai_fires_no_rocket_at_a_rock_in_the_way() {
    let mut app = empty_app();
    let ai = spawn_sharp_ai(&mut app, Vec2::ZERO);
    let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 24.0));
    let rock = spawn_rock_beside_the_line(&mut app, 12.0, 0.2);
    give_items(&mut app, ai, ItemKind::Rocket, 1);
    app.update();
    // The pilot holds still, or it would find a clear line.
    for _ in 0..64 * 3 {
        place(&mut app, ai, Vec2::ZERO);
        set_velocity(&mut app, ai, Vec2::ZERO);
        // Its cannon must not push the enemy off or wear it down until it isn't worth a rocket.
        place(&mut app, enemy, Vec2::new(0.0, 24.0));
        set_velocity(&mut app, enemy, Vec2::ZERO);
        let mut shield = app.world_mut().get_mut::<Shield>(enemy).unwrap();
        shield.charge = shield.max;
        app.update();
        assert!(sees(&app, ai, enemy));
        assert_eq!(item_count(&app, ai, ItemKind::Rocket), 1);
    }
    app.world_mut().despawn(rock);
    assert!(uses_item(&mut app, ai, ItemKind::Rocket, 64 * 2));
}

/// Too close, the pilot would be in the blast itself; and a wreck of an enemy isn't worth it.
#[test]
fn ai_saves_its_rocket_up_close_and_for_a_fresh_enemy() {
    for (distance, fresh) in [(7.0, true), (22.0, false)] {
        let mut app = empty_app();
        let ai = spawn_sharp_ai(&mut app, Vec2::ZERO);
        let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, distance));
        app.update();
        give_items(&mut app, ai, ItemKind::Rocket, 1);
        for _ in 0..64 * 3 {
            place(&mut app, ai, Vec2::ZERO);
            place(&mut app, enemy, Vec2::new(0.0, distance));
            let mut shield = app.world_mut().get_mut::<Shield>(enemy).unwrap();
            shield.charge = if fresh { shield.max } else { 0.0 };
            let mut health = app.world_mut().get_mut::<Health>(enemy).unwrap();
            health.current = health.max * if fresh { 1.0 } else { 0.5 };
            app.update();
        }
        let goal = ai_goal(&app, ai);
        assert!(
            matches!(goal, AiGoal::Engage { .. }),
            "at {distance} m: {goal:?}, shield {}",
            shield(&app, ai)
        );
        assert_eq!(item_count(&app, ai, ItemKind::Rocket), 1, "at {distance} m");
    }
}

#[test]
fn ai_fires_a_rocket_at_a_loaded_transport() {
    let mut app = empty_app();
    let rival = spawn_test_ship(&mut app, Vec2::new(150.0, -150.0));
    let transport = spawn_test_transport(&mut app, rival, Vec2::ZERO);
    stow(&mut app, transport, 20);
    let ai = spawn_sharp_ai(&mut app, Vec2::new(0.0, -25.0));
    fit_weapon(&mut app, ai, WeaponKind::Cannon);
    app.update();
    give_items(&mut app, ai, ItemKind::Rocket, 1);
    assert!(uses_item(&mut app, ai, ItemKind::Rocket, 64 * 3));
    assert_eq!(ai_goal(&app, ai), AiGoal::Raid { transport });
}

/// An EMP rocket stops an enemy that flies away; one that stays and fights isn't worth it.
#[test]
fn ai_stops_an_escaping_enemy_with_an_emp_rocket() {
    for (velocity, fires) in [(Vec2::new(0.0, 7.0), true), (Vec2::ZERO, false)] {
        let mut app = empty_app();
        let ai = spawn_sharp_ai(&mut app, Vec2::ZERO);
        let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 18.0));
        app.update();
        give_items(&mut app, ai, ItemKind::EmpRocket, 1);
        fly_on(&mut app, enemy, velocity);
        assert_eq!(
            uses_item(&mut app, ai, ItemKind::EmpRocket, 64 * 2),
            fires,
            "enemy flying at {velocity}"
        );
        if fires {
            run_until(&mut app, 128, |app| {
                controls(app, enemy) != ShipControls::Online
            });
            assert_ne!(controls(&app, enemy), ShipControls::Online, "stopped");
        }
    }
}

/// A fleeing pilot drops its mine in the path of the enemy that chases it, live by the time
/// the enemy gets there; one that only watches gets none.
#[test]
fn ai_mines_the_path_of_a_chaser() {
    for (velocity, drops) in [(Vec2::new(0.0, 8.0), true), (Vec2::ZERO, false)] {
        for kind in [ItemKind::Mine, ItemKind::EmpMine] {
            let mut app = empty_app();
            let ai = spawn_test_ai(&mut app, Vec2::ZERO);
            let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, -26.0));
            app.update();
            app.world_mut().get_mut::<Shield>(ai).unwrap().charge = 0.0;
            give_items(&mut app, ai, kind, 1);
            fly_on(&mut app, enemy, velocity);
            assert_eq!(
                uses_item(&mut app, ai, kind, 64 * 3),
                drops,
                "{kind:?}, enemy flying at {velocity}"
            );
            if drops {
                let full = shield(&app, enemy);
                run_until(&mut app, 64 * 6, |app| {
                    shield(app, enemy) < full || controls(app, enemy) != ShipControls::Online
                });
                assert!(
                    shield(&app, enemy) < full || controls(&app, enemy) != ShipControls::Online,
                    "{kind:?} catches the chaser"
                );
                assert_eq!(controls(&app, ai), ShipControls::Online, "clear of it");
            }
        }
    }
}

/// Getting away unseen, a pilot mines the gap between two rocks it leaves through, not open
/// space.
#[test]
fn ai_mines_a_choke_it_leaves_through() {
    use avian2d::prelude::Position;
    let mut app = empty_app();
    let threat = spawn_test_ship(&mut app, Vec2::new(0.0, -150.0));
    for x in [-7.5, 7.5] {
        spawn_test_asteroid(&mut app, Vec2::new(x, 20.0), 4.0);
    }
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ai, ItemKind::Mine, 1);
    set_ai_goal(
        &mut app,
        ai,
        AiGoal::Flee {
            reason: FleeReason::Outmatched,
            threat,
            hide_at: Vec2::new(0.0, 60.0),
            until_tick: u64::MAX,
        },
    );
    assert!(uses_item(&mut app, ai, ItemKind::Mine, 64 * 6));
    let mine = app
        .world_mut()
        .query_filtered::<&Position, With<Mine>>()
        .single(app.world())
        .unwrap()
        .0;
    assert!(
        mine.distance(Vec2::new(0.0, 20.0)) < 7.0,
        "in the gap or its mouth: {mine}"
    );
}

/// Once a rock stands between it and the enemy, a fleeing pilot sends its decoy off to where
/// it isn't going itself; in the open it keeps it.
#[test]
fn ai_sends_a_decoy_off_its_course_when_breaking_contact() {
    use avian2d::prelude::LinearVelocity;
    use kyper_sim::light::{Contact, ContactKind};
    for covered in [true, false] {
        let mut app = empty_app();
        let threat = spawn_test_ship(&mut app, Vec2::new(0.0, -150.0));
        if covered {
            spawn_test_asteroid(&mut app, Vec2::ZERO, 5.0);
        }
        let ai = spawn_test_ai(&mut app, Vec2::new(0.0, 12.0));
        app.update();
        give_items(&mut app, ai, ItemKind::Decoy, 1);
        set_velocity(&mut app, ai, Vec2::new(0.0, 10.0));
        set_ai_goal(
            &mut app,
            ai,
            AiGoal::Flee {
                reason: FleeReason::Outmatched,
                threat,
                hide_at: Vec2::new(0.0, 60.0),
                until_tick: u64::MAX,
            },
        );
        let tick = tick(&app);
        app.world_mut()
            .get_mut::<Sight>(ai)
            .unwrap()
            .remember(Contact {
                ship: threat,
                position: Vec2::new(0.0, -15.0),
                velocity: Vec2::ZERO,
                tick,
                kind: ContactKind::LostSight,
            });
        assert_eq!(uses_item(&mut app, ai, ItemKind::Decoy, 32), covered);
        if covered {
            app.update();
            let flight = app
                .world_mut()
                .query_filtered::<&LinearVelocity, With<Decoy>>()
                .single(app.world())
                .unwrap()
                .0;
            let course = app.world().get::<LinearVelocity>(ai).unwrap().0;
            assert!(
                flight.angle_to(course).abs() > 0.6,
                "off its own course {course}: {flight}"
            );
        }
    }
}

/// Star towards +X, so a rock at (10, 0) shades (4, 0). A searching pilot shoots its flare
/// there, where it burns near the spot, but not to a spot in starlight.
#[test]
fn ai_lights_a_dark_spot_it_searches_with_a_flare() {
    use avian2d::prelude::Position;
    for (point, fires) in [(Vec2::new(4.0, 0.0), true), (Vec2::new(4.0, -14.0), false)] {
        let mut app = empty_app();
        app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
        spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
        let ai = spawn_test_ai(&mut app, point + Vec2::new(0.0, 30.0));
        app.update();
        give_items(&mut app, ai, ItemKind::Flare, 1);
        set_ai_goal(
            &mut app,
            ai,
            AiGoal::Search {
                lead: point,
                heading: Vec2::ZERO,
                point,
                until_tick: u64::MAX,
            },
        );
        assert_eq!(
            uses_item(&mut app, ai, ItemKind::Flare, 32),
            fires,
            "{point}"
        );
        if fires {
            for _ in 0..64 * 4 {
                app.update();
            }
            let flare = app
                .world_mut()
                .query_filtered::<&Position, With<Flare>>()
                .single(app.world())
                .unwrap()
                .0;
            let radius = app.world().resource::<FlareConfig>().light_radius;
            assert!(flare.distance(point) < radius, "lights the spot: {flare}");
        }
    }
}

/// A pilot that lost the enemy it fought behind a rock's shadow sends a probe after it, whose
/// ping it follows.
#[test]
fn ai_looks_for_a_lost_enemy_with_a_probe() {
    on_several_seeds(|seed| {
        let (mut app, observer, target) = visibility_scene();
        app.insert_resource(SimRng::from_seed(seed));
        app.world_mut().despawn(observer);
        // Too far from the shadow to find the enemy there by itself.
        let ai = spawn_test_ai(&mut app, Vec2::new(4.0, 26.0));
        app.update();
        give_items(&mut app, ai, ItemKind::BasicProbe, 1);
        teleport(&mut app, target, Vec2::new(4.0, 8.0));
        run_until(&mut app, 64, |app| {
            matches!(ai_goal(app, ai), AiGoal::Engage { .. })
        });
        // Once it has reacted, it launches things.
        let reaction_ticks = app.world().resource::<AiConfig>().reaction_ticks;
        run_ticks(&mut app, reaction_ticks);
        assert_eq!(item_count(&app, ai, ItemKind::BasicProbe), 1);
        teleport(&mut app, target, Vec2::new(4.0, 0.0));
        assert!(uses_item(&mut app, ai, ItemKind::BasicProbe, 64 * 3));
        run_until(&mut app, 64, |app| {
            !app.world().get::<Sight>(ai).unwrap().tracks.is_empty()
        });
        let tracks = &app.world().get::<Sight>(ai).unwrap().tracks;
        assert!(tracks.iter().any(|track| track.ship == target), "pinged");
    });
}

/// With a full hold, a pilot sends a probe ahead to a zone it can't see into; not to one in
/// plain view.
#[test]
fn ai_probes_an_unseen_zone_before_it_brings_its_load_there() {
    for (zone, launches) in [(Vec2::new(150.0, 0.0), true), (Vec2::new(60.0, 0.0), false)] {
        let mut app = empty_app();
        spawn_test_zone(&mut app, zone);
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        app.update();
        let heavy = heavy_load(&app, ai);
        app.world_mut()
            .get_mut::<Hold>(ai)
            .unwrap()
            .set_substances(brack(heavy));
        give_items(&mut app, ai, ItemKind::BasicProbe, 1);
        assert_eq!(
            uses_item(&mut app, ai, ItemKind::BasicProbe, 64),
            launches,
            "zone at {zone}"
        );
    }
}
