//! Impacts and ramming.

use bevy::prelude::*;
use kyper_sim::fitting::Bow;
use kyper_sim::prelude::*;

use crate::common::*;

/// Shield a still ship loses to a rock of `radius` thrown at it at `speed`.
fn shield_lost_to_rock(radius: f32, speed: f32) -> f32 {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, radius + 4.0), radius);
    app.update();
    set_velocity(&mut app, rock, Vec2::new(0.0, -speed));
    for _ in 0..96 {
        app.update();
    }
    100.0 - shield(&app, ship)
}

/// The same closing speed hurts more from a heavier body, by the square root of its mass.
#[test]
fn heavier_bodies_hit_harder() {
    let config = ImpactConfig::default();
    let (small, big) = (
        shield_lost_to_rock(1.0, 14.0),
        shield_lost_to_rock(2.0, 14.0),
    );
    assert!(small > 0.0, "a small rock at 14 m/s hurts");
    let mut app = empty_app();
    let small_rock = spawn_test_asteroid(&mut app, Vec2::ZERO, 1.0);
    let big_rock = spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 2.0);
    app.update();
    let expected = (mass(&app, big_rock) / mass(&app, small_rock)).sqrt();
    assert!(
        (big / small - expected).abs() < 0.1 * expected,
        "ratio {} should be about {expected}",
        big / small
    );
    assert!(small <= config.damage(14.0, mass(&app, small_rock)) + 1e-3);
}

/// Flying into a still rock hurts exactly as much as being hit by it at the same speed.
#[test]
fn flying_into_a_rock_equals_being_hit_by_it() {
    let shield_after = |ship_moves: bool| {
        let mut app = empty_app();
        // Without drag, so the ship flying in still closes at the full 14 m/s.
        app.world_mut().resource_mut::<ShipConfig>().linear_damping = 0.0;
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.0), 2.0);
        app.update();
        if ship_moves {
            set_velocity(&mut app, ship, Vec2::new(0.0, 14.0));
        } else {
            set_velocity(&mut app, rock, Vec2::new(0.0, -14.0));
        }
        for _ in 0..96 {
            app.update();
        }
        shield(&app, ship)
    };
    let (flying, hit) = (shield_after(true), shield_after(false));
    assert!(flying < 100.0, "the hit should hurt");
    assert!(
        (flying - hit).abs() < 0.5,
        "flying in: {flying}, being hit: {hit}"
    );
}

/// Slow contact and the drifting field deal nothing.
#[test]
fn slow_contact_and_the_drifting_field_are_harmless() {
    assert_eq!(
        shield_lost_to_rock(4.0, 9.0),
        0.0,
        "9 m/s is below the threshold"
    );

    let mut app = headless_app();
    log_impacts(&mut app);
    for _ in 0..64 * 8 {
        app.update();
    }
    let log = &app.world().resource::<ImpactLog>().0;
    assert!(
        log.is_empty(),
        "drifting rocks shouldn't chip each other: {log:?}"
    );
}

/// A thrown rock sets off a mine and splits an asteroid through the point of impact.
#[test]
fn thrown_rocks_set_off_mines_and_split_asteroids() {
    let mut app = empty_app();
    log_impacts(&mut app);
    let mine = spawn_test_mine(&mut app, Vec2::new(-20.0, 0.0));
    let mine_rock = spawn_test_asteroid(&mut app, Vec2::new(-20.0, -4.0), 1.0);
    let target = spawn_test_asteroid(&mut app, Vec2::new(20.0, 0.0), 1.5);
    let thrown = spawn_test_asteroid(&mut app, Vec2::new(20.0, -6.0), 2.5);
    app.update();
    set_velocity(&mut app, mine_rock, Vec2::new(0.0, 12.0));
    set_velocity(&mut app, thrown, Vec2::new(0.0, 14.0));
    run_until(&mut app, 64, |app| {
        app.world().get_entity(mine).is_err() && app.world().get_entity(target).is_err()
    });
    assert!(
        app.world().get_entity(mine).is_err(),
        "the mine should have gone off"
    );
    assert!(
        app.world().get_entity(target).is_err(),
        "the asteroid should have split"
    );

    let hit = impacts_on(&app, target)[0];
    assert!(
        hit.point.y < 0.0 && hit.point.x.abs() > 19.0,
        "hit on the near side: {:?}",
        hit.point
    );
    assert!(
        hit.direction.y > 0.9,
        "pushed along the throw: {:?}",
        hit.direction
    );
    assert_eq!(hit.source, Some(thrown));
}

/// What a ship with `bow`, facing `+Y`, takes and deals when it flies at `velocity` into
/// what `spawn_target` puts in its way: the first impact damage on each, and both masses.
struct RamTest {
    ship_damage: f32,
    target_damage: f32,
    ship_mass: f32,
}

fn ram_test(bow: Bow, velocity: Vec2, spawn_target: impl FnOnce(&mut App) -> Entity) -> RamTest {
    let mut app = empty_app();
    log_impacts(&mut app);
    app.world_mut().resource_mut::<ShipConfig>().linear_damping = 0.0;
    let ship = spawn_test_ship_of(&mut app, medium_with(bow), Vec2::ZERO);
    let target = spawn_target(&mut app);
    app.update();
    set_velocity(&mut app, ship, velocity);
    run_until(&mut app, 96, |app| {
        !impacts_on(app, ship).is_empty() && !impacts_on(app, target).is_empty()
    });
    let first = |entity| {
        impacts_on(&app, entity)
            .first()
            .map_or(0.0, |hit| hit.amount)
    };
    RamTest {
        ship_damage: first(ship),
        target_damage: first(target),
        ship_mass: mass(&app, ship),
    }
}

/// A ram bow flown head on into a ship or a rock takes a quarter of what a basic bow does,
/// and deals twice as much (and a bit more, from its weight).
#[test]
fn a_ram_bow_takes_less_and_deals_more_head_on() {
    let config = ImpactConfig::default();
    let targets: [(&str, fn(&mut App) -> Entity); 2] = [
        ("ship", |app| spawn_test_ship(app, Vec2::new(0.0, 6.0))),
        ("rock", |app| {
            spawn_test_asteroid(app, Vec2::new(0.0, 5.0), 2.0)
        }),
    ];
    for (what, spawn_target) in targets {
        let velocity = Vec2::new(0.0, 20.0);
        let basic = ram_test(Bow::Basic, velocity, spawn_target);
        let ram = ram_test(Bow::Ram, velocity, spawn_target);
        assert!(
            basic.ship_damage > 0.0 && basic.target_damage > 0.0,
            "{what}"
        );
        assert_near(
            ram.ship_damage,
            basic.ship_damage * config.ram_bow.taken,
            &format!("{what}: the ram ship's damage"),
        );
        let heavier = (ram.ship_mass / basic.ship_mass).sqrt();
        assert_near(
            ram.target_damage,
            basic.target_damage * config.ram_bow.dealt * heavier,
            &format!("{what}: the {what}'s damage"),
        );
    }
}

/// Rammed at cruise speed, a ship loses its full shield but keeps its hull (the breaking
/// hit doesn't carry over); with its shield down, the same ram destroys it.
#[test]
fn a_ram_at_cruise_speed_breaks_a_shield_and_kills_without_one() {
    for shield_up in [true, false] {
        let mut app = empty_app();
        log_impacts(&mut app);
        app.world_mut().resource_mut::<ShipConfig>().linear_damping = 0.0;
        let rammer = spawn_test_ship_of(&mut app, medium_with(Bow::Ram), Vec2::ZERO);
        let rammed = spawn_test_ship(&mut app, Vec2::new(0.0, 6.0));
        app.update();
        if !shield_up {
            app.world_mut().get_mut::<Shield>(rammed).unwrap().charge = 0.0;
        }
        let max_shield = shield(&app, rammer);
        let whole = health(&app, rammed);
        set_velocity(&mut app, rammer, Vec2::new(0.0, 20.0));
        run_until(&mut app, 96, |app| !impacts_on(app, rammed).is_empty());
        app.update(); // damage is applied the tick after the impact

        let destroyed = app.world().get::<ShipInactive>(rammed).is_some();
        assert_eq!(shield(&app, rammed), 0.0, "shield up: {shield_up}");
        assert_eq!(destroyed, !shield_up, "shield up: {shield_up}");
        if shield_up {
            assert_eq!(health(&app, rammed), whole, "the hull is unhurt");
        }
        let left = shield(&app, rammer);
        assert!(left > 0.75 * max_shield, "costs the rammer little: {left}");
    }
}

/// A hit on a ram ship's side counts as on any other ship's.
#[test]
fn a_hit_on_a_ram_ships_side_is_plain() {
    // The still ship is the one with the bow under test; a basic one flies into its side.
    let side_hit = |bow: Bow| {
        let mut app = empty_app();
        log_impacts(&mut app);
        app.world_mut().resource_mut::<ShipConfig>().linear_damping = 0.0;
        let still = spawn_test_ship_of(&mut app, medium_with(bow), Vec2::ZERO);
        let flying = spawn_test_ship(&mut app, Vec2::new(-5.0, 0.0));
        app.update();
        set_velocity(&mut app, flying, Vec2::new(20.0, 0.0));
        run_until(&mut app, 96, |app| !impacts_on(app, still).is_empty());
        impacts_on(&app, still)[0].amount
    };
    let (basic, ram) = (side_hit(Bow::Basic), side_hit(Bow::Ram));
    assert!(basic > 0.0);
    assert_near(ram, basic, "the side hit on the ram ship");
}

/// Hits by a towed rock, and by one released a moment ago, are credited to the ship that
/// threw it; the record expires a few seconds after release.
#[test]
fn hurled_rocks_are_credited_to_the_thrower() {
    let mut app = empty_app();
    log_impacts(&mut app);
    let thrower = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 5.0), 1.0);
    let victim = spawn_test_ship(&mut app, Vec2::new(0.0, 25.0));
    app.update();
    app.world_mut().entity_mut(thrower).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        ..default()
    });
    app.update();
    app.update();
    app.world_mut()
        .entity_mut(thrower)
        .insert(ShipInput::default());
    app.update();
    assert!(
        matches!(
            app.world().get::<TractorBeam>(thrower),
            Some(TractorBeam::Idle)
        ),
        "released"
    );
    assert_eq!(
        app.world()
            .get::<ThrownBy>(rock)
            .map(|thrown| thrown.holder),
        Some(thrower)
    );

    set_velocity(&mut app, rock, Vec2::new(0.0, 15.0));
    run_until(&mut app, 128, |app| !impacts_on(app, victim).is_empty());
    let hits = impacts_on(&app, victim);
    assert!(!hits.is_empty(), "the rock should hit the victim");
    assert_eq!(hits[0].source, Some(thrower), "credit goes to the thrower");

    let credit_ticks = app.world().resource::<BeamConfig>().throw_credit_ticks;
    for _ in 0..credit_ticks {
        app.update();
    }
    assert!(
        app.world().get::<ThrownBy>(rock).is_none(),
        "the record expires"
    );
}
