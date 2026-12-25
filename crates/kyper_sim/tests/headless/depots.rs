//! Canister depots and their collectors.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// The collectors fetch what their owner's machines pushed out, from round the rock too, and
/// moor it. They leave alone what is someone else's, nobody's, empty or too far off, and wait
/// on their perches in between.
#[test]
fn collectors_moor_the_canisters_of_their_owner() {
    let (mut app, _, depot) = depot_setup();
    let own = [
        Vec2::new(20.0, -8.0),
        Vec2::new(-15.0, 4.0),
        // Behind the rock.
        Vec2::new(1.0, 17.0),
        Vec2::new(5.0, -12.0),
        Vec2::new(-30.0, 25.0),
    ]
    .map(|at| spawn_pushed_out_canister(&mut app, "Owner", at, 12));
    let others = [
        spawn_pushed_out_canister(&mut app, "Rival", Vec2::new(12.0, -4.0), 12),
        spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(14.0, -12.0), 0),
        spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(66.0, -8.0), 12),
        spawn_loose_canister(&mut app, Vec2::new(-12.0, -8.0), 12),
    ];
    let custody_before = others.map(|canister| custody(&app, canister).clone());
    run_until(&mut app, 64 * 60, |app| {
        own.iter().all(|&canister| is_moored(app, canister))
    });
    for canister in own {
        assert!(
            is_moored(&app, canister),
            "{:?} at {}",
            custody(&app, canister),
            pos(&app, canister)
        );
        assert!(pos(&app, canister).distance(pos(&app, depot)) < 3.0);
    }
    let health_before = health(&app, depot);
    for _ in 0..64 * 5 {
        app.update();
    }
    for (canister, before) in others.into_iter().zip(custody_before) {
        assert_eq!(*custody(&app, canister), before);
    }
    assert_eq!(health(&app, depot), health_before);
    let config = app.world().resource::<DepotConfig>().clone();
    let facing = *app
        .world()
        .get::<avian2d::prelude::Rotation>(depot)
        .unwrap();
    for drone in collectors(&mut app) {
        assert_eq!(task(&app, drone), TugTask::Waiting);
        let perched = (0..config.moorings.collectors)
            .map(|perch| pos(&app, depot) + facing * config.moorings.perch(perch))
            .any(|perch| pos(&app, drone).distance(perch) < 1.0);
        assert!(perched, "{} is on its perch", pos(&app, drone));
    }
}

/// Filling a depot leaves its rock about where it is: what the collectors bring bumps into it at
/// times, but what is moored doesn't push it along.
#[test]
fn a_depot_at_work_stays_put() {
    use avian2d::prelude::LinearVelocity;
    let (mut app, _, depot) = depot_setup();
    let rock = app.world().get::<Machine>(depot).unwrap().rock().unwrap();
    let rock_at = pos(&app, rock);
    let units = app.world().resource::<CanisterConfig>().capacity;
    let own = [0, 1, 2, 3, 4, 5, 6, 7].map(|index| {
        let angle = (index as f32 + 0.5) / 4.0 - 1.0;
        let away = Rot2::radians(angle) * Vec2::NEG_Y * (14.0 + 3.0 * index as f32);
        spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(0.0, 2.5) + away, units)
    });
    run_until(&mut app, 64 * 60, |app| {
        own.iter().all(|&canister| is_moored(app, canister))
    });
    let moored = own.iter().filter(|&&own| is_moored(&app, own)).count();
    assert_eq!(moored, 8);
    let speed = app.world().get::<LinearVelocity>(rock).unwrap().length();
    let moved = pos(&app, rock).distance(rock_at);
    assert!(speed < 0.3 && moved < 5.0, "{speed} m/s, {moved} m");
}

/// With all berths taken the rest stays outside, until one is free again.
#[test]
fn a_depot_moors_as_many_as_it_has_berths() {
    let (mut app, _, depot) = depot_setup();
    let moored = moor_canisters(&mut app, depot, 7, 12);
    let more =
        [10.0, 14.0].map(|x| spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(x, -8.0), 12));
    let moored_of = |app: &App| more.iter().filter(|&&more| is_moored(app, more)).count();
    run_until(&mut app, 64 * 30, |app| moored_of(app) == 1);
    for _ in 0..64 * 5 {
        app.update();
    }
    assert_eq!(moored_of(&app), 1, "no berth for the other");
    assert!(moored.iter().all(|&canister| is_moored(&app, canister)));
    app.world_mut().despawn(moored[3]);
    run_until(&mut app, 64 * 30, |app| moored_of(app) == 2);
    assert_eq!(moored_of(&app), 2);
}

/// A canister belongs to whose machine pushed it out until another ship has it on its beam. Its
/// owner may move it about.
#[test]
fn another_ship_takes_a_canister_over() {
    let mut app = empty_app();
    let owner = spawn_test_ship(&mut app, Vec2::ZERO);
    let thief = spawn_test_ship(&mut app, Vec2::new(20.0, 0.0));
    for (ship, name) in [(owner, "Owner"), (thief, "Thief")] {
        app.world_mut().entity_mut(ship).insert(Name::new(name));
    }
    let canister = spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(10.0, 0.0), 12);
    app.update();
    hold_beam(&mut app, owner, Vec2::X, true);
    run_until(&mut app, 64, |app| {
        beam_target(app, owner) == Some(canister)
    });
    app.update();
    hold_beam(&mut app, owner, Vec2::X, false);
    app.update();
    app.update();
    assert_eq!(custody(&app, canister).owner(), Some(&Name::new("Owner")));
    hold_beam(&mut app, thief, Vec2::NEG_X, true);
    run_until(&mut app, 64, |app| {
        beam_target(app, thief) == Some(canister)
    });
    app.update();
    assert_eq!(*custody(&app, canister), Custody::Unowned);
}

/// Any ship takes a moored canister with its beam, onto its mounts too.
#[test]
fn a_thief_mounts_a_moored_canister() {
    let (mut app, _, depot) = depot_setup();
    let moored = moor_canisters(&mut app, depot, 8, 12);
    let at = pos(&app, moored[7]);
    let thief = spawn_test_ship(&mut app, at + Vec2::new(8.0, 0.0));
    app.update();
    app.world_mut().entity_mut(thief).insert(ShipInput {
        beam: true,
        aim: Vec2::NEG_X,
        reel: 1.0,
        brake: true,
        ..default()
    });
    run_until(&mut app, 64 * 5, |app| {
        mounts(app, thief).slots().iter().any(Option::is_some)
    });
    let taken = mounts(&app, thief).slots().iter().flatten().count();
    assert_eq!(taken, 1);
    let left = moored
        .iter()
        .filter(|&&canister| app.world().get_entity(canister).is_ok())
        .count();
    assert_eq!(left, 7);
}

/// A transport that waits close by takes the moored canisters within its reach aboard.
#[test]
fn a_transport_takes_moored_canisters_aboard() {
    let (mut app, ship, depot) = depot_setup();
    let moored = moor_canisters(&mut app, depot, 4, 3);
    let transport = spawn_test_transport(&mut app, ship, Vec2::new(8.0, -3.0));
    run_until(&mut app, 64 * 15, |app| load(app, transport) == 6);
    assert_eq!(load(&app, transport), 6, "the two on its side");
    let left: Vec<bool> = moored
        .iter()
        .filter(|&&canister| app.world().get_entity(canister).is_ok())
        .map(|&canister| is_moored(&app, canister))
        .collect();
    assert_eq!(left, [true, true]);
    assert!(app.world().get::<Machine>(depot).unwrap().is_working());
}

/// Packed up, a depot takes its collectors along and lets the canisters go, still its owner's.
#[test]
fn a_depot_packed_up_lets_its_canisters_go() {
    let (mut app, ship, depot) = depot_setup();
    let moored = moor_canisters(&mut app, depot, 8, 12);
    // The collectors on their perches leave the way to its tip free.
    teleport(&mut app, ship, Vec2::new(0.0, -10.0));
    set_velocity(&mut app, ship, Vec2::ZERO);
    let ticks = app.world().resource::<MachineConfig>().pack_ticks;
    let taken = pack_up(&mut app, ship, depot, ticks + 5);
    assert!(taken.is_some(), "packed up");
    app.update();
    assert_eq!(item_count(&app, ship, ItemKind::CanisterDepot), 1);
    assert_eq!(collectors(&mut app), []);
    for canister in moored {
        assert_eq!(
            *custody(&app, canister),
            Custody::PushedOut {
                owner: Name::new("Owner")
            }
        );
    }
}

/// Destroyed, a depot leaves its canisters behind, and its collectors break up with it.
#[test]
fn a_depot_destroyed_lets_its_canisters_go() {
    let (mut app, _, depot) = depot_setup();
    let moored = moor_canisters(&mut app, depot, 3, 12);
    hit(&mut app, depot, 1e4);
    for _ in 0..4 {
        app.update();
    }
    assert!(app.world().get_entity(depot).is_err());
    assert_eq!(collectors(&mut app), []);
    for canister in moored {
        assert_eq!(custody(&app, canister).berth(), None);
    }
}

/// A collector shot down is gone for good and drops what it tows; the others carry on.
#[test]
fn collectors_can_be_shot_down() {
    let (mut app, _, _) = depot_setup();
    let canister = spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(25.0, -10.0), 12);
    let towing = |app: &mut App| {
        collectors(app)
            .into_iter()
            .find(|&drone| task(app, drone).load() == Some(canister))
    };
    run_until(&mut app, 64 * 10, |app| towing(app).is_some());
    let first = towing(&mut app).expect("one tows it");
    hit(&mut app, first, 1e3);
    run_until(&mut app, 64 * 40, |app| is_moored(app, canister));
    assert!(is_moored(&app, canister), "another one brought it");
    assert_eq!(collectors(&mut app).len(), 2);
}

/// What a collector can't get to it gives up on, and fetches something else.
#[test]
fn a_collector_gives_up_on_what_it_cannot_reach() {
    let (mut app, _, _) = depot_setup();
    app.world_mut().resource_mut::<TugConfig>().fetch_ticks = 64 * 5;
    let at = Vec2::new(30.0, -20.0);
    // Walled in by rocks.
    for index in 0..8 {
        let around = Rot2::radians(index as f32 * std::f32::consts::FRAC_PI_4) * Vec2::X;
        spawn_test_asteroid(&mut app, at + around * 7.0, 3.2);
    }
    let walled_in = spawn_pushed_out_canister(&mut app, "Owner", at, 12);
    let drones = collectors(&mut app);
    let after_it = |app: &App| {
        drones
            .iter()
            .any(|&drone| task(app, drone).loot() == Some(walled_in))
    };
    run_until(&mut app, 64, |app| after_it(app));
    assert!(after_it(&app));
    run_until(&mut app, 64 * 6, |app| !after_it(app));
    assert!(!after_it(&app), "gave up");
    for _ in 0..64 * 5 {
        app.update();
        assert!(!after_it(&app), "leaves it alone for a while");
    }
}

/// A depot needs a rock within reach and room for its canisters and collectors.
#[test]
fn a_depot_needs_room() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -6.5));
    app.update();
    assert_eq!(set_test_depot(&mut app, ship), None, "no rock");
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.5), 4.0);
    let beside = spawn_test_asteroid(&mut app, Vec2::new(3.0, -0.5), 2.0);
    app.update();
    assert_eq!(set_test_depot(&mut app, ship), None, "a rock in the way");
    assert_eq!(item_count(&app, ship, ItemKind::CanisterDepot), 2);
    app.world_mut().despawn(beside);
    app.update();
    assert!(set_test_depot(&mut app, ship).is_some());
}

/// Scavengers take what floats about, but not what a depot has moored.
#[test]
fn scavengers_leave_moored_canisters() {
    let (mut app, _, depot) = depot_setup();
    let moored = moor_canisters(&mut app, depot, 2, 12);
    let (_, drone) = spawn_test_nest(&mut app, Vec2::new(25.0, -10.0));
    for _ in 0..64 * 3 {
        app.update();
        assert_eq!(task(&app, drone), TugTask::Waiting);
    }
    assert!(moored.iter().all(|&canister| is_moored(&app, canister)));
}
