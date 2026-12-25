//! AI pilots among hazards, items and salvage.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// A mine sits right between an AI pilot and a pickup. The pilot flies around it without
/// arming it.
#[test]
fn ai_routes_around_a_mine_in_its_path() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let mine = spawn_test_mine(&mut app, Vec2::new(0.0, 15.0));
    spawn_test_pickup(
        &mut app,
        Vec2::new(0.0, 30.0),
        Pickup::Substances {
            kind: SubstanceKind::Brack,
            units: 3,
        },
    );
    run_until(&mut app, 64 * 10, |app| {
        assert_eq!(
            app.world().get::<Mine>(mine),
            Some(&Mine::Idle),
            "the pilot armed the mine"
        );
        app.world().get::<Hold>(ai).unwrap().substances().units() > 0
    });
    assert_eq!(
        app.world().get::<Hold>(ai).unwrap().substances().units(),
        3,
        "the pilot should reach the pickup"
    );
}

/// A pilot beams substances it wants from afar instead of flying onto them, takes as many as it has
/// room for, and leaves the rest alone.
#[test]
fn ai_beams_the_substances_it_has_room_for() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let chunk = spawn_test_pickup(&mut app, Vec2::new(0.0, 30.0), test_substances(10));
    app.update();
    let capacity = substance_capacity(&app, ai);
    // It would leave with a hold this full otherwise.
    app.world_mut().resource_mut::<AiConfig>().evacuate_fill = 2.0;
    load_substances(&mut app, ai, capacity - 4);
    run_until(&mut app, 64 * 10, |app| units_in(app, chunk) < 10);
    assert_eq!(units_in(&app, chunk), 6);
    assert_eq!(held_substances(&app, ai), capacity);
    let distance = pos(&app, ai).distance(Vec2::new(0.0, 30.0));
    assert!(distance > 10.0, "it flew up to them: {distance} m");
    run_ticks(&mut app, 32);
    assert_ne!(ai_goal(&app, ai), AiGoal::Collect { pickup: chunk });
}

/// Rocks lie, and drift, across the way to a pickup, too close together to miss by luck. The
/// pilot gets there without a hit.
#[test]
fn ai_threads_a_field_of_drifting_rocks() {
    let mut app = empty_app();
    log_impacts(&mut app);
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    for (index, (x, y, radius)) in [
        (0.5, 10.0, 2.5),
        (-8.0, 12.0, 2.0),
        (8.5, 13.0, 2.5),
        (-3.5, 21.0, 2.0),
        (4.5, 22.0, 2.5),
        (-11.0, 23.0, 2.5),
    ]
    .into_iter()
    .enumerate()
    {
        let rock = spawn_test_asteroid(&mut app, Vec2::new(x, y), radius);
        let drift = if index % 2 == 0 { 1.5 } else { -1.5 };
        set_velocity(&mut app, rock, Vec2::new(drift, 0.0));
    }
    spawn_test_pickup(&mut app, Vec2::new(0.0, 34.0), test_substances(3));
    run_until(&mut app, 64 * 12, |app| held_substances(app, ai) > 0);
    assert_eq!(
        held_substances(&app, ai),
        3,
        "it gets there: {}",
        pos(&app, ai)
    );
    assert!(impacts_on(&app, ai).is_empty(), "unharmed");
}

/// A pickup walled in by rocks: the pilot looks for a way in for a while, then leaves it
/// alone and does something else.
#[test]
fn ai_gives_up_on_what_it_cannot_reach() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let walled_in = Vec2::new(0.0, 25.0);
    for index in 0..8 {
        let direction = Vec2::from_angle(index as f32 * std::f32::consts::TAU / 8.0);
        spawn_test_asteroid(&mut app, walled_in + direction * 9.0, 4.5);
    }
    let pickup = spawn_test_pickup(&mut app, walled_in, test_substances(3));
    app.update();
    assert_eq!(ai_goal(&app, ai), AiGoal::Collect { pickup });
    let gave_up = |app: &mut App| ai_goal(app, ai) != AiGoal::Collect { pickup };
    run_until(&mut app, 64 * 30, gave_up);
    assert!(gave_up(&mut app), "still at it, at {}", pos(&app, ai));
    for _ in 0..64 * 5 {
        app.update();
        assert!(gave_up(&mut app), "back at it, at {}", pos(&app, ai));
    }
}

/// A sentry's reach lies between a pilot and a pickup: the pilot flies round it. It leaves
/// a pickup right in front of the gun alone, though that is nearer.
#[test]
fn ai_keeps_out_of_a_sentrys_reach() {
    let mut app = empty_app();
    let mount = spawn_test_asteroid(&mut app, Vec2::ZERO, 4.0);
    let sentry = spawn_test_sentry(&mut app, mount, Vec2::Y);
    let ai = spawn_test_ai(&mut app, Vec2::new(-19.0, 31.5));
    // Too far to beam before the pilot has seen the sentry.
    spawn_test_pickup(&mut app, Vec2::new(-2.0, 18.0), test_substances(5));
    spawn_test_pickup(&mut app, Vec2::new(20.0, 33.5), test_substances(3));
    run_until(&mut app, 64 * 20, |app| {
        assert_eq!(sentry_target(app, sentry), None, "at {}", pos(app, ai));
        held_substances(app, ai) > 0
    });
    assert_eq!(held_substances(&app, ai), 3, "from {}", pos(&app, ai));
    assert_eq!(shield(&app, ai), 100.0);
}

/// A grappler comes for a pilot with nothing else to do but collect: the pilot shoots it
/// down first. One that already holds the ship fares no better.
#[test]
fn ai_shoots_down_a_grappler_that_comes_for_it_or_holds_it() {
    for distance in [28.0, 8.0] {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        // What it would be dragged into.
        spawn_test_asteroid(&mut app, Vec2::new(25.0, 0.0), 4.0);
        let drone = spawn_test_grappler(&mut app, Vec2::new(0.0, distance));
        run_until(&mut app, 64 * 10, |app| {
            app.world().get_entity(drone).is_err()
        });
        assert!(
            app.world().get_entity(drone).is_err(),
            "from {distance} m: {:?}, the pilot on {:?}",
            grappler(&app, drone),
            ai_goal(&app, ai)
        );
        assert_eq!(shield(&app, ai), 100.0, "from {distance} m");
    }
}

/// A scavenger tows substances home past a pilot, which shoots it down and takes them.
#[test]
fn ai_shoots_a_scavenger_for_its_substances() {
    let mut app = empty_app();
    let (_, drone) = spawn_test_nest(&mut app, Vec2::new(0.0, 60.0));
    let substances = spawn_test_pickup(&mut app, Vec2::new(0.0, 115.0), test_substances(4));
    run_until(&mut app, 64 * 15, |app| {
        task(app, drone).load() == Some(substances)
    });
    assert_eq!(task(&app, drone).load(), Some(substances));
    let beside_it = pos(&app, drone) - Vec2::new(20.0, 0.0);
    let ai = spawn_test_ai(&mut app, beside_it);
    run_until(&mut app, 64 * 15, |app| held_substances(app, ai) > 0);
    assert!(
        app.world().get_entity(drone).is_err(),
        "shot down: the pilot at {} is on {:?}, the drone at {} on {:?}",
        pos(&app, ai),
        ai_goal(&app, ai),
        pos(&app, drone),
        task(&app, drone)
    );
    assert_eq!(held_substances(&app, ai), 4);
}

/// A seeker comes for an AI pilot in the open; the pilot shoots it before it gets close.
#[test]
fn ai_shoots_down_a_seeker_hunting_it() {
    for weapon in [WeaponKind::Cannon, WeaponKind::ChargeCannon] {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        fit_weapon(&mut app, ai, weapon);
        let seeker = spawn_test_seeker(&mut app, Vec2::new(0.0, 25.0));
        run_until(&mut app, 64 * 5, |app| {
            app.world().get_entity(seeker).is_err()
        });
        assert!(
            app.world().get_entity(seeker).is_err(),
            "the seeker should be gone ({weapon:?})"
        );
        for _ in 0..4 {
            app.update();
        }
        assert!(
            shield(&app, ai) >= 90.0,
            "the seeker should go off out of reach of the {weapon:?}: {}",
            shield(&app, ai)
        );
    }
}

/// In a fight, a pilot charges its charge cannon fully for every shot, after its reaction
/// time.
#[test]
fn ai_charges_fully_for_every_shot_in_a_fight() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 20.0));
    fit_weapon(&mut app, ai, WeaponKind::ChargeCannon);
    let mut charges = std::collections::BTreeMap::new();
    for _ in 0..64 * 12 {
        app.update();
        // Neither wears down.
        for ship in [ai, enemy] {
            let mut shield = app.world_mut().get_mut::<Shield>(ship).unwrap();
            shield.charge = shield.max;
        }
        let mut shots = app.world_mut().query::<&Projectile>();
        for shot in shots.iter(app.world()).filter(|shot| shot.shooter == ai) {
            let ProjectileKind::Charged { charge } = shot.kind else {
                panic!("a charge cannon fires charged shots, not {:?}", shot.kind);
            };
            charges.insert(shot.fired_tick, charge);
        }
    }
    assert!(
        charges.len() >= 4 && charges.values().all(|&charge| charge == 1.0),
        "fired at tick, charge: {charges:?}"
    );
    let first = *charges.keys().next().unwrap();
    let earliest = app.world().resource::<AiConfig>().reaction_ticks
        + app
            .world()
            .resource::<ChargeCannonConfig>()
            .full_charge_ticks;
    assert!(first >= earliest as u64, "it reacts first: {first}");
}

#[test]
fn ai_uses_a_shield_charge_once_the_shield_breaks() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    give_items(&mut app, ai, ItemKind::ShieldCharge, 2);
    app.update();
    hit(&mut app, ai, 150.0);
    run_until(&mut app, 64, |app| {
        matches!(item_use(app, ai), ItemUse::Using { .. })
    });
    assert!(matches!(
        item_use(&app, ai),
        ItemUse::Using {
            kind: ItemKind::ShieldCharge,
            ..
        }
    ));
    for _ in 0..use_ticks(&app) + 1 {
        app.update();
    }
    assert_eq!(shield(&app, ai), 50.0);
    assert_eq!(
        item_count(&app, ai, ItemKind::ShieldCharge),
        1,
        "one charge is enough to fix a broken shield"
    );
    for _ in 0..64 {
        app.update();
    }
    assert_eq!(
        item_count(&app, ai, ItemKind::ShieldCharge),
        1,
        "the pilot keeps the other for later"
    );
}

#[test]
fn ai_uses_a_repair_kit_when_the_hull_is_low() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    give_items(&mut app, ai, ItemKind::RepairKit, 1);
    app.update();
    app.world_mut().get_mut::<Health>(ai).unwrap().current = 10.0;
    for _ in 0..use_ticks(&app) + 4 {
        app.update();
    }
    assert_eq!(health(&app, ai), app.world().get::<Health>(ai).unwrap().max);
    assert_eq!(item_count(&app, ai, ItemKind::RepairKit), 0);
}

/// A failing engine is worth a kit though the main parts are whole; a broken one isn't, as no
/// kit brings it back.
#[test]
fn ai_repairs_a_failing_engine_but_not_a_broken_one() {
    for (share, kits_left) in [(0.7, 0), (1.0, 1)] {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        give_items(&mut app, ai, ItemKind::RepairKit, 1);
        app.update();
        damage_parts(&mut app, ai, share, is_engine);
        app.world_mut().get_mut::<Shield>(ai).unwrap().charge = 100.0;
        for _ in 0..use_ticks(&app) + 32 {
            app.update();
        }
        let left = item_count(&app, ai, ItemKind::RepairKit);
        assert_eq!(left, kits_left, "engine damaged by {share}");
    }
}

#[test]
fn ai_salvages_a_nearby_satellite() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let satellite = spawn_test_derelict(
        &mut app,
        DerelictKind::Satellite,
        Vec2::new(-12.0, 15.0),
        Loot::Item(ItemKind::RepairKit),
    );
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    run_until(&mut app, 64 * 15, |app| {
        item_count(app, ai, ItemKind::RepairKit) > 0
    });
    assert_eq!(
        spot_state(&app, satellite),
        SpotState::Open,
        "the pilot should salvage the hatch"
    );
    assert_eq!(
        item_count(&app, ai, ItemKind::RepairKit),
        1,
        "and pick up what was inside"
    );
}

/// Materials too, out of a hatch and loose.
#[test]
fn ai_collects_materials() {
    use kyper_sim::salvage::{DerelictLoot, Loot};
    let mut app = empty_app();
    let at = Vec2::new(-12.0, 15.0);
    let satellite = spawn_test_derelict(&mut app, DerelictKind::Satellite, at, Loot::Nothing);
    app.world_mut()
        .get_mut::<DerelictLoot>(satellite)
        .unwrap()
        .0[0]
        .materials = Materials::of(MaterialKind::Electronics, 3);
    let core = Pickup::Material(MaterialKind::DroneCore);
    spawn_test_pickup(&mut app, Vec2::new(14.0, 10.0), core);
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let held = |app: &App| app.world().get::<Hold>(ai).unwrap().materials();
    let mut wanted = Materials::of(MaterialKind::Electronics, 3);
    wanted.add(Materials::of(MaterialKind::DroneCore, 1));
    run_until(&mut app, 64 * 30, |app| held(app) == wanted);
    assert_eq!(held(&app), wanted);
}
