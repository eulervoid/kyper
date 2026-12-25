//! Guard scouts.

use bevy::prelude::*;
use kyper_sim::arena::{ArenaConfig, ArenaPart};
use kyper_sim::prelude::*;

use crate::common::*;

fn scout_state(app: &App, scout: Entity) -> GuardScout {
    *app.world().get::<GuardScout>(scout).unwrap()
}

fn intel_on(app: &App, ship: Entity) -> Option<GuardContact> {
    app.world().resource::<GuardIntel>().contact(ship).copied()
}

/// Runs until `scout` signals, and checks that it does.
fn until_signalling(app: &mut App, scout: Entity) {
    run_until(app, 8, |app| {
        matches!(scout_state(app, scout), GuardScout::Signalling { .. })
    });
    assert!(
        matches!(scout_state(app, scout), GuardScout::Signalling { .. }),
        "it signals: {:?}",
        scout_state(app, scout)
    );
}

/// A scout that sees a ship signals; only once the signal is done do the Guards learn of
/// the ship, and then the scout shadows the ship and keeps reporting it.
#[test]
fn a_finished_scout_signal_enters_the_sighting_into_the_intel() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let scout = spawn_test_scout(&mut app, Vec2::new(0.0, 30.0));
    until_signalling(&mut app, scout);
    let GuardScout::Signalling { target, done_tick } = scout_state(&app, scout) else {
        unreachable!()
    };
    assert_eq!(target, ship);
    while tick(&app) < done_tick {
        assert!(intel_on(&app, ship).is_none(), "nothing before it is done");
        app.update();
    }
    app.update();
    let contact = intel_on(&app, ship).expect("reported once done");
    assert_eq!(contact.source, IntelSource::Scouted { by: scout });
    assert_eq!(
        scout_state(&app, scout),
        GuardScout::Shadowing { target: ship }
    );
    for _ in 0..64 {
        app.update();
    }
    assert_eq!(
        intel_on(&app, ship).unwrap().tick,
        tick(&app),
        "keeps reporting"
    );
    let shadow_range = app.world().resource::<GuardConfig>().scout.shadow_range;
    let distance = pos(&app, scout).distance(pos(&app, ship));
    assert!(
        (shadow_range * 0.6..shadow_range * 1.3).contains(&distance),
        "keeps its distance: {distance}"
    );
}

/// Killing the scout, or getting out of its sight, before its signal is done: nobody
/// learns of the ship.
#[test]
fn an_interrupted_scout_signal_tells_the_guards_nothing() {
    let signal_ticks = GuardConfig::default().scout.signal_ticks;

    // Shot down halfway.
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let scout = spawn_test_scout(&mut app, Vec2::new(0.0, 30.0));
    until_signalling(&mut app, scout);
    for _ in 0..signal_ticks / 2 {
        app.update();
    }
    hit(&mut app, scout, 1000.0);
    for _ in 0..signal_ticks {
        app.update();
    }
    assert!(app.world().get_entity(scout).is_err(), "shot down");
    assert!(intel_on(&app, ship).is_none());

    // Out of sight halfway: it goes to look where it lost the ship instead.
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let scout = spawn_test_scout(&mut app, Vec2::new(0.0, 30.0));
    until_signalling(&mut app, scout);
    for _ in 0..signal_ticks / 2 {
        app.update();
    }
    app.world_mut()
        .entity_mut(ship)
        .insert(avian2d::prelude::Position(Vec2::new(0.0, -150.0)));
    for _ in 0..signal_ticks {
        app.update();
    }
    assert!(matches!(
        scout_state(&app, scout),
        GuardScout::Investigating { .. }
    ));
    assert!(intel_on(&app, ship).is_none());
}

/// A scout flies to a noise it hears but can't see the source of.
#[test]
fn a_scout_flies_to_a_noise() {
    let mut app = empty_app();
    let scout = spawn_test_scout(&mut app, Vec2::new(0.0, 25.0));
    // Behind a rock, within earshot of a shot.
    spawn_test_asteroid(&mut app, Vec2::ZERO, 6.0);
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -15.0));
    fit_weapon(&mut app, ship, WeaponKind::Cannon);
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        aim: Vec2::NEG_Y,
        ..default()
    });
    run_until(&mut app, 32, |app| {
        matches!(scout_state(app, scout), GuardScout::Investigating { .. })
    });
    let GuardScout::Investigating { point, .. } = scout_state(&app, scout) else {
        panic!("it investigates: {:?}", scout_state(&app, scout));
    };
    assert!(point.y < 0.0, "where the shot was: {point}");
}

/// AI ships shoot a scout signalling about them, before anything else; a mine arms for a
/// scout like for a ship.
#[test]
fn ai_ships_shoot_a_signalling_scout_and_mines_arm_for_scouts() {
    for weapon in [WeaponKind::Cannon, WeaponKind::ChargeCannon] {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        fit_weapon(&mut app, ai, weapon);
        let scout = spawn_test_scout(&mut app, Vec2::new(0.0, 25.0));
        run_until(&mut app, 32, |app| {
            matches!(ai_goal(app, ai), AiGoal::ShootScout { .. })
        });
        assert!(
            matches!(ai_goal(&app, ai), AiGoal::ShootScout { scout: shooting, .. } if shooting == scout)
        );
        run_until(&mut app, 64 * 3, |app| {
            app.world().get_entity(scout).is_err()
        });
        // After its reaction time, so most often only once the signal is done.
        assert!(
            app.world().get_entity(scout).is_err(),
            "shot down with the {weapon:?}"
        );
    }

    let mut app = empty_app();
    spawn_test_scout(&mut app, Vec2::ZERO);
    let mine = spawn_test_mine(&mut app, Vec2::new(1.5, 0.0));
    for _ in 0..3 {
        app.update();
    }
    assert!(matches!(
        app.world().get::<Mine>(mine),
        Some(Mine::Armed { .. })
    ));
}

/// Scouts come in at the edge up to the stage's cap.
#[test]
fn lockdown_brings_in_scouts_up_to_its_cap() {
    let mut app = guard_match_app(GuardSchedule::Fixed(GuardAlert::Lockdown), 60);
    {
        let mut config = app.world_mut().resource_mut::<GuardConfig>();
        config.scout.arrival_interval_ticks = 2;
        // Only the scouts.
        config.lockdown.squads = 0;
        config.lockdown.probes = 0;
    }
    for _ in 0..20 {
        app.update();
    }
    let config = app.world().resource::<GuardConfig>().clone();
    assert_eq!(count::<GuardScout>(&mut app), config.lockdown.scouts);
    let arena = app.world().resource::<ArenaConfig>().clone();
    let mut q = app.world_mut().query_filtered::<Entity, With<GuardScout>>();
    let scouts: Vec<Entity> = q.iter(app.world()).collect();
    for scout in scouts {
        let from_edge = arena.distance_to_edge(ArenaPart::Whole, pos(&app, scout));
        assert!(from_edge < config.edge_inset + 4.0);
    }
}
