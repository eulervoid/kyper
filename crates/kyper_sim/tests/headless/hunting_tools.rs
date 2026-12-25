//! The ion cannon, the scanner bow and the salvage bow.

use bevy::prelude::*;
use kyper_sim::fitting::Bow;
use kyper_sim::health::DamageKind;
use kyper_sim::prelude::*;

use crate::common::*;

fn ionization(app: &App, ship: Entity) -> Ionization {
    *app.world().get::<Ionization>(ship).unwrap()
}

/// Every part's condition added up, the main ones too.
fn hull_left(app: &App, ship: Entity) -> f32 {
    let parts = app.world().get::<PartConditions>(ship).unwrap();
    health(app, ship) + parts.iter().map(|part| part.current).sum::<f32>()
}

/// The ion cannon breaks a full shield with its third hit, and the next one slows the engines
/// but hardly hurts the parts.
#[test]
fn an_ion_cannon_breaks_a_shield_and_then_slows_the_engines() {
    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 14.0));
    fit_weapon(&mut app, shooter, WeaponKind::IonCannon);
    app.update();
    let config = app.world().resource::<IonCannonConfig>().clone();
    let whole = hull_left(&app, target);
    let fire = |app: &mut App| {
        app.world_mut().entity_mut(shooter).insert(ShipInput {
            aim: Vec2::Y,
            fire: true,
            brake: true,
            ..default()
        });
        app.update();
    };
    let mut ticks = 0;
    while shield(&app, target) > 0.0 {
        assert_eq!(ionization(&app, target), Ionization::Clear);
        fire(&mut app);
        ticks += 1;
        assert!(ticks < 64 * 4, "shield: {}", shield(&app, target));
    }
    assert!(
        ticks > 2 * config.cooldown_ticks,
        "takes more than two hits: {ticks} ticks"
    );
    assert_eq!(hull_left(&app, target), whole, "none carried over");
    while ionization(&app, target) == Ionization::Clear {
        fire(&mut app);
        ticks += 1;
        assert!(ticks < 64 * 8, "never reached the hull");
    }
    assert!((hull_left(&app, target) - (whole - config.hull_damage)).abs() < 1e-3);
}

/// Hits a ship whose shield is down with an ion shot in every one of `ticks` and has it thrust
/// ahead; returns how fast it got.
fn speed_under_ion_fire(app: &mut App, ship: Entity, ticks: u32, hits: bool) -> f32 {
    for _ in 0..ticks {
        app.world_mut().get_mut::<Shield>(ship).unwrap().charge = 0.0;
        if hits {
            let point = pos(app, ship);
            app.world_mut().write_message(kyper_sim::health::Damage {
                target: ship,
                amount: 34.0,
                point,
                direction: Vec2::X,
                area: HitArea::Point,
                source: None,
                // Only what it does to the engines.
                kind: DamageKind::Ion { hull_damage: 0.0 },
            });
        }
        app.world_mut().entity_mut(ship).insert(ShipInput {
            steering: Steering::Absolute { thrust: Vec2::Y },
            ..default()
        });
        app.update();
    }
    app.world()
        .get::<avian2d::prelude::LinearVelocity>(ship)
        .unwrap()
        .0
        .length()
}

/// Hit all the time, a ship is slowed only for a moment, then flies in full for longer than
/// that before it can be slowed again.
#[test]
fn ion_shots_slow_a_ship_but_never_lock_it() {
    let mut app = empty_app();
    let config = app.world().resource::<IonizationConfig>().clone();
    let slowed = spawn_test_ship(&mut app, Vec2::new(-20.0, 0.0));
    let slowed_speed = speed_under_ion_fire(&mut app, slowed, 48, true);
    let Ionization::Slowed { until_tick } = ionization(&app, slowed) else {
        panic!("slowed: {:?}", ionization(&app, slowed))
    };
    let mut slowed_ticks = 48;
    while let Ionization::Slowed { until_tick: until } = ionization(&app, slowed) {
        assert_eq!(until, until_tick, "further hits don't make it longer");
        speed_under_ion_fire(&mut app, slowed, 1, true);
        slowed_ticks += 1;
    }
    assert!(slowed_ticks <= config.slowed_ticks + 3, "{slowed_ticks}");
    let mut immune_ticks = 0;
    while let Ionization::Immune { .. } = ionization(&app, slowed) {
        speed_under_ion_fire(&mut app, slowed, 1, true);
        immune_ticks += 1;
    }
    assert!(immune_ticks > slowed_ticks, "{immune_ticks}");

    let unharmed = spawn_test_ship(&mut app, Vec2::new(20.0, 0.0));
    let full_speed = speed_under_ion_fire(&mut app, unharmed, 48, false);
    assert!(
        slowed_speed > 0.2 * full_speed && slowed_speed < 0.7 * full_speed,
        "{slowed_speed} of {full_speed} m/s"
    );
}

/// What an ion shot finishes off goes dead, however much there is aboard that explodes.
#[test]
fn an_ion_shot_leaves_a_derelict_ship() {
    for kind in [DamageKind::Force, DamageKind::Ion { hull_damage: 500.0 }] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        app.update();
        give_items(&mut app, ship, ItemKind::Rocket, 4);
        app.world_mut().get_mut::<Shield>(ship).unwrap().charge = 0.0;
        app.world_mut().write_message(kyper_sim::health::Damage {
            target: ship,
            amount: 500.0,
            point: Vec2::ZERO,
            direction: Vec2::X,
            area: HitArea::Point,
            source: None,
            kind,
        });
        app.update();
        app.update();
        let Some(&ShipInactive::Destroyed { end, .. }) = app.world().get::<ShipInactive>(ship)
        else {
            panic!("destroyed by {kind:?}")
        };
        match kind {
            DamageKind::Force | DamageKind::Collision { .. } => {
                assert!(matches!(end, ShipEnd::Explosion))
            }
            DamageKind::Ion { .. } => assert!(matches!(end, ShipEnd::Derelict)),
        }
    }
}

fn cargo_scan(app: &App, ship: Entity) -> CargoScan {
    *app.world().get::<CargoScan>(ship).unwrap()
}

fn last_scanned(app: &App, ship: Entity) -> LastScanned {
    *app.world().get::<LastScanned>(ship).unwrap()
}

/// A ship with `bow` and one `distance` (m) ahead of it with a warp beacon in its hold.
fn scan_scene(bow: Bow, distance: f32) -> (App, Entity, Entity) {
    let mut app = empty_app();
    let scanner = spawn_test_ship_of(&mut app, medium_with(bow), Vec2::ZERO);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, distance));
    app.update();
    give_items(&mut app, target, ItemKind::RepairKit, 1);
    give_items(&mut app, target, ItemKind::WarpBeacon, 1);
    (app, scanner, target)
}

/// Turns the turret of `ship` to `aim` for `ticks`.
fn point_turret(app: &mut App, ship: Entity, aim: Vec2, ticks: u32) {
    for _ in 0..ticks {
        app.world_mut()
            .entity_mut(ship)
            .insert(ShipInput { aim, ..default() });
        app.update();
    }
}

/// The scan takes a moment with the turret on the ship, tells the rarest thing aboard and the
/// scanned ship that it happened, and stays while the ship is in sight.
#[test]
fn a_scanner_bow_reads_the_cargo_of_the_ship_the_turret_is_on() {
    let (mut app, scanner, target) = scan_scene(Bow::Scanner, 20.0);
    let scan_ticks = app.world().resource::<ScanConfig>().scan_ticks;
    point_turret(&mut app, scanner, Vec2::Y, scan_ticks / 2);
    assert!(matches!(
        cargo_scan(&app, scanner),
        CargoScan::Scanning { target: on, .. } if on == target
    ));
    assert_eq!(last_scanned(&app, target), LastScanned(None));

    // Off it, it starts over.
    point_turret(&mut app, scanner, Vec2::X, 48);
    assert_eq!(cargo_scan(&app, scanner), CargoScan::Idle);
    point_turret(&mut app, scanner, Vec2::Y, scan_ticks / 2);
    assert!(matches!(
        cargo_scan(&app, scanner),
        CargoScan::Scanning { .. }
    ));
    point_turret(&mut app, scanner, Vec2::Y, scan_ticks);
    let CargoScan::Done {
        target: scanned,
        report: CargoReport::Carries {
            rarest,
            rough_worth,
        },
    } = cargo_scan(&app, scanner)
    else {
        panic!("done: {:?}", cargo_scan(&app, scanner))
    };
    assert_eq!(scanned, target);
    assert_eq!(rarest, Thing::Item(ItemKind::WarpBeacon));
    assert!(rough_worth > 0);
    assert!(
        last_scanned(&app, target).0.is_some(),
        "its pilot learns it"
    );
    assert_eq!(last_scanned(&app, scanner), LastScanned(None));

    point_turret(&mut app, scanner, Vec2::X, 48);
    assert!(
        matches!(cargo_scan(&app, scanner), CargoScan::Done { .. }),
        "still known while it is in sight"
    );
}

#[test]
fn a_scan_needs_the_scanner_bow_range_and_sight() {
    let range = ScanConfig::default().range;
    for (bow, distance, scans) in [
        (Bow::Scanner, range - 5.0, true),
        (Bow::Scanner, range + 5.0, false),
        (Bow::Basic, 20.0, false),
        (Bow::Salvage, 20.0, false),
    ] {
        let (mut app, scanner, _) = scan_scene(bow, distance);
        point_turret(&mut app, scanner, Vec2::Y, 32);
        assert_eq!(
            cargo_scan(&app, scanner) != CargoScan::Idle,
            scans,
            "{bow:?} at {distance} m"
        );
    }
    let (mut app, scanner, target) = scan_scene(Bow::Scanner, 24.0);
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 5.0);
    point_turret(&mut app, scanner, Vec2::Y, 32);
    assert!(!sees(&app, scanner, target), "a rock in between");
    assert_eq!(cargo_scan(&app, scanner), CargoScan::Idle);
}

/// How long a ship with `bow` takes to open a satellite's hatch.
fn ticks_to_open_a_hatch(bow: Bow) -> u32 {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let satellite = spawn_test_derelict(
        &mut app,
        DerelictKind::Satellite,
        Vec2::new(0.0, 12.0),
        Loot::Nothing,
    );
    let ship = spawn_test_ship_of(&mut app, medium_with(bow), Vec2::ZERO);
    app.update();
    hold_beam(&mut app, ship, Vec2::Y, true);
    run_until(&mut app, 64, |app| {
        matches!(salvage_state(app, ship), Salvage::Working { .. })
    });
    let mut ticks = 0;
    run_until(&mut app, 64 * 30, |app| {
        ticks += 1;
        spot_state(app, satellite) == SpotState::Open
    });
    assert_eq!(spot_state(&app, satellite), SpotState::Open);
    ticks
}

#[test]
fn a_salvage_bow_opens_hatches_twice_as_fast() {
    let (basic, salvage) = (
        ticks_to_open_a_hatch(Bow::Basic),
        ticks_to_open_a_hatch(Bow::Salvage),
    );
    assert!(
        (basic as i32 - 2 * salvage as i32).abs() <= 3,
        "{salvage} ticks, {basic} with a basic bow"
    );
}

/// An AI pilot takes the ion cannon to an enemy's shield, and its other weapon to the hull.
#[test]
fn ai_swaps_the_ion_cannon_out_once_the_shield_is_down() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, ai, WeaponKind::Cannon);
    let config = app.world().resource::<HoldConfig>().clone();
    app.update();
    let mut hold = app.world_mut().get_mut::<Hold>(ai).unwrap();
    assert!(hold.add(Thing::Weapon(WeaponKind::IonCannon), &config));
    let enemy = spawn_test_ship(&mut app, Vec2::new(5.0, 18.0));
    let fitted = |app: &App| app.world().get::<Weapons>(ai).unwrap().fitted();
    let set_shield = |app: &mut App, share: f32| {
        let mut shield = app.world_mut().get_mut::<Shield>(enemy).unwrap();
        shield.charge = shield.max * share;
    };
    run_until(&mut app, 64 * 2, |app| {
        set_shield(app, 1.0);
        fitted(app) == WeaponKind::IonCannon
    });
    assert_eq!(fitted(&app), WeaponKind::IonCannon, "against the shield");
    run_until(&mut app, 64 * 4, |app| {
        set_shield(app, 0.0);
        fitted(app) == WeaponKind::Cannon
    });
    assert_eq!(fitted(&app), WeaponKind::Cannon, "against the hull");
}
