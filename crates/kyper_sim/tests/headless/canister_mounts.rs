//! Canisters on the mounts of a ship.

use bevy::prelude::*;
use kyper_sim::health::DamageKind;
use kyper_sim::prelude::*;

use crate::common::*;

/// Reeled all the way in, a canister clamps onto the nearest free mount and the beam lets
/// go; with no mount free, it stays on the beam.
#[test]
fn reeling_a_canister_in_mounts_it_until_the_mounts_are_full() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let canister = spawn_loose_canister(&mut app, Vec2::new(8.0, 0.0), 12);
    app.update();
    assert_eq!(
        mounts(&app, ship).slots().len(),
        2,
        "the free fitting has 2"
    );
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::X,
        reel: 1.0,
        brake: true,
        ..default()
    });
    run_until(&mut app, 64 * 4, |app| {
        app.world().get_entity(canister).is_err()
    });
    assert!(app.world().get_entity(canister).is_err(), "it went on");
    let on = mounts(&app, ship);
    // The right flank's, nearest to where it came from.
    assert_eq!(on.slots()[0], None);
    assert_eq!(on.get(1).unwrap().substances, brack(12));
    assert!(!matches!(
        app.world().get::<TractorBeam>(ship).unwrap(),
        TractorBeam::Attached { .. }
    ));
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances().units(),
        0,
        "not in the hold"
    );

    // Both mounts taken: the next one stays on the beam.
    mount_canister(&mut app, ship, 0, 0);
    let third = spawn_loose_canister(&mut app, Vec2::new(-8.0, 0.0), 3);
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::NEG_X,
        reel: 1.0,
        brake: true,
        ..default()
    });
    for _ in 0..64 * 3 {
        app.update();
    }
    assert!(app.world().get_entity(third).is_ok());
    assert_eq!(
        app.world().get::<TractorBeam>(ship).unwrap().target(),
        Some(third)
    );
}

/// Mounted canisters take no room in the hold, but weigh on the ship: a full pair makes it
/// much heavier and slower to turn.
#[test]
fn a_full_pair_of_mounted_canisters_flies_heavier() {
    use avian2d::prelude::{AngularInertia, Mass};
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let empty = app.world().get::<Mass>(ship).unwrap().0;
    let empty_inertia = app.world().get::<AngularInertia>(ship).unwrap().0;
    let capacity = app.world().resource::<CanisterConfig>().capacity;
    mount_canister(&mut app, ship, 0, capacity);
    mount_canister(&mut app, ship, 1, capacity);
    app.update();
    let full = app.world().get::<Mass>(ship).unwrap().0;
    let full_inertia = app.world().get::<AngularInertia>(ship).unwrap().0;
    assert!(full > 1.7 * empty, "{full} vs {empty}");
    assert!(full_inertia > 1.7 * empty_inertia);
    assert_eq!(
        app.world()
            .get::<Hold>(ship)
            .unwrap()
            .free_grams(&HoldConfig::default()),
        app.world().get::<Hold>(ship).unwrap().capacity_grams()
    );
}

/// Filling and emptying a mounted canister needs no beam; throwing it out releases it out
/// of the back, with what it holds.
#[test]
fn a_mounted_canister_fills_empties_and_goes_out_of_the_back() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    mount_canister(&mut app, ship, 0, 0);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(20));
    let fill_ticks = app.world().resource::<CanisterConfig>().fill_ticks;
    let transfer = |canister: InventoryAction| ShipInput {
        inventory: Some(canister),
        ..default()
    };
    app.world_mut()
        .entity_mut(ship)
        .insert(transfer(InventoryAction::FillCanister {
            canister: CarriedCanister::Mounted(0),
            kind: SubstanceKind::Brack,
        }));
    for _ in 0..fill_ticks * 10 {
        app.update();
    }
    let units = mounts(&app, ship).get(0).unwrap().substances.units();
    assert!((9..=11).contains(&units), "about ten units in: {units}");
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances().units() + units,
        20
    );
    app.world_mut()
        .entity_mut(ship)
        .insert(transfer(InventoryAction::EmptyCanister {
            canister: CarriedCanister::Mounted(0),
            kind: SubstanceKind::Brack,
        }));
    for _ in 0..fill_ticks * 4 {
        app.update();
    }
    assert!(mounts(&app, ship).get(0).unwrap().substances.units() < units);
    // An empty mount moves nothing.
    app.world_mut()
        .entity_mut(ship)
        .insert(transfer(InventoryAction::FillCanister {
            canister: CarriedCanister::Mounted(1),
            kind: SubstanceKind::Brack,
        }));
    let before = app.world().get::<Hold>(ship).unwrap().substances();
    for _ in 0..fill_ticks * 4 {
        app.update();
    }
    assert_eq!(app.world().get::<Hold>(ship).unwrap().substances(), before);

    let on_mount = mounts(&app, ship).get(0).unwrap().substances;
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    press(
        &mut app,
        ship,
        transfer(InventoryAction::DropCanister { mount: 0 }),
    );
    app.update();
    assert_eq!(mounts(&app, ship).get(0), None);
    let out = canisters(&mut app);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].1.substances, on_mount);
    assert!(pos(&app, out[0].0).y < -1.0, "out of the back");
}

/// A hit on the flank a canister hangs on knocks it loose, anybody's, and spares the
/// shield; one that breaks it spills its substances.
#[test]
fn a_hit_knocks_a_mounted_canister_loose_or_spills_it() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    mount_canister(&mut app, ship, 0, 10);
    mount_canister(&mut app, ship, 1, 20);
    let full_shield = shield(&app, ship);
    let max_health = app.world().resource::<CanisterConfig>().max_health;
    let flank = mount_flank(&app, ship, 1);
    app.world_mut().write_message(kyper_sim::health::Damage {
        target: ship,
        amount: 10.0,
        point: flank,
        direction: Vec2::X,
        area: HitArea::Point,
        source: None,
        kind: DamageKind::Force,
    });
    app.update();
    app.update();
    assert_eq!(shield(&app, ship), full_shield, "the canister took it");
    assert_eq!(mounts(&app, ship).get(1), None);
    assert!(mounts(&app, ship).get(0).is_some(), "the other stays on");
    let loose = canisters(&mut app);
    assert_eq!(loose.len(), 1);
    assert_eq!(loose[0].1.substances, brack(20));
    assert_eq!(
        app.world().get::<Health>(loose[0].0).unwrap().current,
        max_health - 10.0
    );

    // Broken, it spills.
    let flank = mount_flank(&app, ship, 0);
    app.world_mut().write_message(kyper_sim::health::Damage {
        target: ship,
        amount: max_health,
        point: flank,
        direction: Vec2::NEG_X,
        area: HitArea::Point,
        source: None,
        kind: DamageKind::Force,
    });
    app.update();
    app.update();
    assert_eq!(mounts(&app, ship).get(0), None);
    assert_eq!(canisters(&mut app).len(), 1);
    let broken = breakups(&mut app);
    assert_eq!(broken.len(), 1);
    assert_eq!(broken[0].0.of, Breakable::Canister);
    // Loose, or already drawn into the ship's hold beside them.
    let hold_units = app.world().get::<Hold>(ship).unwrap().substances().units();
    assert_eq!(loose_units(&mut app) + hold_units, 10);
    assert_eq!(shield(&app, ship), full_shield);
}

/// A destroyed ship's canisters come off loose, with what they hold.
#[test]
fn a_destroyed_ships_canisters_come_off_loose() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    mount_canister(&mut app, ship, 0, 10);
    mount_canister(&mut app, ship, 1, 0);
    destroy_ship(&mut app, ship);
    assert!(mounts(&app, ship).mounted().next().is_none());
    let mut loads: Vec<u32> = canisters(&mut app)
        .iter()
        .map(|(_, canister)| canister.substances.units())
        .collect();
    loads.sort();
    assert_eq!(loads, [0, 10]);
}

/// Docking takes the mounted canisters aboard with the hold.
#[test]
fn docking_takes_mounted_canisters_aboard() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -12.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    app.update();
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(7));
    mount_canister(&mut app, ship, 0, 30);
    start_docking(&mut app, ship, transport);
    run_until(&mut app, 64 * 9, |app| is_aboard(app, ship));
    assert!(is_aboard(&app, ship));
    assert_eq!(load(&app, transport), 37);
    assert!(mounts(&app, ship).mounted().next().is_none());
}
