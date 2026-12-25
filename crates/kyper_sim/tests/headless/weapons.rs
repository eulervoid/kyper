//! Guns and the mining laser, and what their hits do to rocks and ships.

use bevy::prelude::*;
use kyper_sim::health::DamageKind;
use kyper_sim::prelude::*;

use crate::common::*;

#[test]
fn shooting_damages_and_splits_asteroid() {
    let mut app = empty_app();
    let config = app.world().resource::<ShipConfig>().clone();
    let ship = {
        let mut commands = app.world_mut().commands();
        spawn_ship(&mut commands, &config, Vec2::ZERO)
    };
    app.world_mut().flush();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 15.0), 2.0);
    app.update();
    let (_, area_before) = total_asteroid_area(&mut app);
    let hp_before = app.world().get::<Health>(rock).unwrap().current;

    // Ship faces +Y by default; hold fire.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        ..default()
    });
    for _ in 0..30 {
        app.update();
    }
    let hp_now = app.world().get::<Health>(rock).map(|h| h.current);
    assert!(
        hp_now.is_none_or(|hp| hp < hp_before),
        "rock should take damage"
    );

    // Keep firing until the rock is destroyed.
    for _ in 0..600 {
        app.update();
        if app.world().get_entity(rock).is_err() {
            break;
        }
    }
    assert!(
        app.world().get_entity(rock).is_err(),
        "rock should be destroyed"
    );
    app.update();
    let (count, area_after) = total_asteroid_area(&mut app);
    assert!(count >= 1, "rock should leave fragments, got {count}");
    assert!(
        area_after <= area_before + 1e-3 && area_after > area_before * 0.5,
        "fragments should keep most of the area: {area_before} -> {area_after}"
    );
}

#[test]
fn glancing_hit_breaks_a_rock_into_two_real_pieces() {
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 15.0), 4.0);
    app.update();
    let parent = app.world().get::<AsteroidShape>(rock).unwrap().clone();
    // A shot along +X that grazes the top of the rock.
    let top = parent.vertices.iter().map(|v| v.y).fold(f32::MIN, f32::max);
    let position = app
        .world()
        .get::<avian2d::prelude::Position>(rock)
        .unwrap()
        .0;
    app.world_mut().write_message(kyper_sim::health::Destroyed {
        damage: 1000.0,
        area: HitArea::Point,
        entity: rock,
        point: position + Vec2::new(0.0, top * 0.9),
        direction: Vec2::X,
        source: None,
        kind: DamageKind::Force,
    });
    app.update();

    let mut shapes = app.world_mut().query::<&AsteroidShape>();
    let fragments: Vec<AsteroidShape> = shapes.iter(app.world()).cloned().collect();
    assert_eq!(fragments.len(), 2, "both sides survive");
    for fragment in &fragments {
        assert!(
            fragment.area() > parent.area() * 0.15,
            "no sliver: {} of {}",
            fragment.area(),
            parent.area()
        );
        assert!(
            fragment.thickness() > parent.thickness() * 0.2,
            "no sliver: {} thick of {}",
            fragment.thickness(),
            parent.thickness()
        );
        assert!(fragment.height <= parent.height);
    }
}

#[test]
fn shots_drain_the_shield_before_the_hull() {
    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 10.0));
    app.update();
    app.world_mut().entity_mut(shooter).insert(ShipInput {
        fire: true,
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }
    let config = ShipConfig::default();
    let charge = shield(&app, target);
    assert!(
        charge < config.max_shield,
        "shots should drain the shield (charge {charge})"
    );
    assert!(charge > 0.0, "a second of fire shouldn't break it yet");
    assert_eq!(
        health(&app, target),
        main_strength(&app, target),
        "the parts are behind the shield"
    );
}

/// The mining laser burns what its beam reaches every tick:
/// rock fast, a shield slowly, a bare hull at full strength; rock weaker the farther it is,
/// and nothing beyond its range.
#[test]
fn the_mining_laser_burns_rock_fast_and_shields_slowly() {
    let laser = MiningLaserConfig::default();
    let secs = 0.5;
    let ticks = (secs * 64.0) as u32;
    let fire = ShipInput {
        fire: true,
        ..default()
    };

    let rock_burnt_at = |distance: f32, radius: f32| {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        fit_weapon(&mut app, ship, WeaponKind::MiningLaser);
        let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, distance), radius);
        app.update();
        let health = |app: &App| app.world().get::<Health>(rock).unwrap().current;
        let before = health(&app);
        app.world_mut().entity_mut(ship).insert(fire);
        run_ticks(&mut app, ticks);
        let shots = app
            .world_mut()
            .query::<&Projectile>()
            .iter(app.world())
            .count();
        assert_eq!(shots, 0, "a beam, no shots");
        before - health(&app)
    };
    // Rock faces about 4 m and 23 m from the muzzle.
    let near = rock_burnt_at(12.0, 6.0);
    let far = rock_burnt_at(31.0, 6.0);
    let expected = laser.rock_damage_per_second * secs;
    assert!(
        (near - expected).abs() < expected * 0.1,
        "rock: {near} of about {expected}"
    );
    assert!(
        far > 0.0 && far < near * 0.7,
        "far burns less: {far} against {near}"
    );
    let out_of_reach = laser.muzzle_offset + laser.range + 4.0;
    assert_eq!(rock_burnt_at(out_of_reach + 2.0, 2.0), 0.0, "out of reach");

    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, ship, WeaponKind::MiningLaser);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 8.0));
    app.update();
    let shield = |app: &App| app.world().get::<Shield>(target).unwrap().charge;
    let before = shield(&app);
    app.world_mut().entity_mut(ship).insert(fire);
    for _ in 0..ticks {
        app.update();
    }
    let worn = before - shield(&app);
    let expected = laser.shield_damage_per_second * secs;
    assert!(
        (worn - expected).abs() < expected * 0.1,
        "shield: {worn} of about {expected}"
    );
    app.world_mut().get_mut::<Shield>(target).unwrap().charge = 0.0;
    // What the main parts and the part it burns have left.
    let hull = |app: &App| {
        let absorbing = part_conditions(app, target, |module| module != Module::CargoPod);
        let left: f32 = absorbing.iter().map(|part| part.current).sum();
        app.world().get::<Health>(target).unwrap().current + left
    };
    let before = hull(&app);
    for _ in 0..16 {
        app.update();
    }
    let expected = laser.hull_damage_per_second * 0.25;
    assert!(
        (before - hull(&app) - expected).abs() < expected * 0.1,
        "bare hull: {} of about {expected}",
        before - hull(&app)
    );
}

/// Every shot leaves a hit marker saying what took it: the shield while it has charge,
/// the hit that empties it too, then the hull; a rock is rock.
#[test]
fn shots_leave_a_hit_saying_what_took_it() {
    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, shooter, WeaponKind::Cannon);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 10.0));
    app.update();
    // One shot short of breaking it.
    let damage = app.world().resource::<CannonConfig>().damage;
    app.world_mut().get_mut::<Shield>(target).unwrap().charge = damage * 0.5;
    app.world_mut().entity_mut(shooter).insert(ShipInput {
        fire: true,
        ..default()
    });
    let mut seen = Vec::new();
    for _ in 0..40 {
        app.update();
        for surface in hit_surfaces(&mut app, target) {
            if seen.len() < 2 && seen.last() != Some(&surface) {
                seen.push(surface);
            }
        }
    }
    assert_eq!(seen, vec![HitSurface::Shield, HitSurface::Hull]);

    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, shooter, WeaponKind::Cannon);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 15.0), 2.0);
    app.update();
    app.world_mut().entity_mut(shooter).insert(ShipInput {
        fire: true,
        ..default()
    });
    for _ in 0..20 {
        app.update();
    }
    let surfaces = hit_surfaces(&mut app, rock);
    assert!(
        !surfaces.is_empty() && surfaces.iter().all(|&surface| surface == HitSurface::Rock),
        "{surfaces:?}"
    );
}

/// The hit that breaks the shield is absorbed whole and exposes the ship; after that,
/// the hull lasts about three gun hits.
#[test]
fn breaking_the_shield_is_a_warning_then_the_hull_goes_fast() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let config = ShipConfig::default();
    let gun_damage = CannonConfig::default().damage;

    hit(&mut app, ship, config.max_shield - 1.0);
    app.update();
    assert_eq!(shield(&app, ship), 1.0);
    let tick = app.world().resource::<SimTick>().0;
    assert!(
        app.world().get::<Exposure>(ship).unwrap().until_tick <= tick,
        "not exposed yet"
    );

    hit(&mut app, ship, 50.0);
    app.update();
    assert_eq!(shield(&app, ship), 0.0, "the shield breaks");
    assert_eq!(
        health(&app, ship),
        main_strength(&app, ship),
        "the breaking hit doesn't carry over"
    );
    let tick = app.world().resource::<SimTick>().0;
    assert!(
        app.world().get::<Exposure>(ship).unwrap().until_tick > tick,
        "the break exposes the ship"
    );

    for _ in 0..3 {
        hit(&mut app, ship, gun_damage);
        app.update();
    }
    assert!(
        app.world().get::<ShipInactive>(ship).is_none(),
        "three hits on the bare core aren't fatal"
    );
    hit(&mut app, ship, gun_damage);
    app.update();
    app.update();
    assert!(
        app.world().get::<ShipInactive>(ship).is_some(),
        "the fourth hit is"
    );
}

#[test]
fn ramming_a_rock_hurts_but_touching_does_not() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 6.0);
    app.update();

    // Fly into it slowly: no damage.
    app.world_mut()
        .entity_mut(ship)
        .insert(avian2d::prelude::LinearVelocity(Vec2::new(0.0, 2.0)));
    for _ in 0..256 {
        app.update();
    }
    assert_eq!(shield(&app, ship), 100.0, "slow contact should not hurt");

    // Back off, then ram it fast.
    app.world_mut().entity_mut(ship).insert((
        avian2d::prelude::Position(Vec2::new(0.0, -10.0)),
        avian2d::prelude::LinearVelocity(Vec2::new(0.0, 25.0)),
    ));
    for _ in 0..128 {
        app.update();
    }
    let charge = shield(&app, ship);
    assert!(
        charge < 100.0,
        "fast impact should hurt the shield (charge {charge})"
    );
    assert_eq!(
        health(&app, ship),
        main_strength(&app, ship),
        "the parts are behind the shield"
    );
}
