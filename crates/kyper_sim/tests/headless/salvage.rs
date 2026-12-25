//! Derelicts and their hatches.

use bevy::prelude::*;
use kyper_sim::fitting::Engine;
use kyper_sim::prelude::*;
use kyper_sim::salvage::{HatchPart, Stowage};

use crate::common::*;

fn spent_spots(app: &App, derelict: Entity) -> usize {
    let derelict = app.world().get::<Derelict>(derelict).unwrap();
    derelict
        .spots
        .iter()
        .filter(|spot| spot.state == SpotState::Open)
        .count()
}

fn hatch_contents(app: &App, derelict: Entity, spot: usize) -> kyper_sim::salvage::Loot {
    app.world()
        .get::<kyper_sim::salvage::HatchContents>(derelict)
        .unwrap()
        .of(spot)
        .loot
}

/// A beam on a satellite opens its hatch, which keeps what it holds until the ship takes
/// it.
#[test]
fn a_beam_on_a_satellite_opens_it_and_the_ship_takes_its_loot() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let satellite = spawn_test_derelict(
        &mut app,
        DerelictKind::Satellite,
        Vec2::new(0.0, 12.0),
        Loot::Item(ItemKind::RepairKit),
    );
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    assert_eq!(
        hatch_contents(&app, satellite, 0),
        Loot::Nothing,
        "a sealed hatch shows nothing"
    );
    hold_beam(&mut app, ship, Vec2::Y, true);
    app.update();
    app.update();
    assert!(
        matches!(salvage_state(&app, ship), Salvage::Working { body, spot: 0, .. } if body == satellite)
    );
    let tick = app.world().resource::<SimTick>().0;
    assert!(
        app.world().get::<Exposure>(ship).unwrap().until_tick > tick,
        "salvaging exposes"
    );

    let ticks = app.world().resource::<SalvageConfig>().satellite_ticks;
    run_until(&mut app, ticks + 8, |app| {
        spot_state(app, satellite) == SpotState::Open
    });
    assert_eq!(spot_state(&app, satellite), SpotState::Open);
    for _ in 0..8 {
        app.update();
    }
    assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 0, "it stays");
    assert_eq!(
        hatch_contents(&app, satellite, 0),
        Loot::Item(ItemKind::RepairKit)
    );
    assert_eq!(
        loose_items(&mut app, ItemKind::RepairKit),
        0,
        "nothing spills"
    );
    assert_eq!(
        salvage_state(&app, ship),
        Salvage::Idle,
        "an opened derelict leaves the beam idle"
    );

    press_inventory(
        &mut app,
        ship,
        InventoryAction::TakeFromHatch {
            derelict: satellite,
            spot: 0,
            part: HatchPart::Loot,
        },
    );
    assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 1);
    assert_eq!(hatch_contents(&app, satellite, 0), Loot::Nothing);
}

/// Taking from a hatch needs the beam on its derelict.
#[test]
fn taking_from_a_hatch_needs_the_beam_on_it() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let satellite = spawn_test_derelict(
        &mut app,
        DerelictKind::Satellite,
        Vec2::new(0.0, 12.0),
        Loot::Item(ItemKind::Flare),
    );
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    hold_beam(&mut app, ship, Vec2::Y, true);
    let ticks = app.world().resource::<SalvageConfig>().satellite_ticks;
    run_until(&mut app, ticks + 8, |app| {
        spot_state(app, satellite) == SpotState::Open
    });
    hold_beam(&mut app, ship, Vec2::Y, false);
    app.update();
    press_inventory(
        &mut app,
        ship,
        InventoryAction::TakeFromHatch {
            derelict: satellite,
            spot: 0,
            part: HatchPart::Loot,
        },
    );
    assert_eq!(item_count(&app, ship, ItemKind::Flare), 0);
    assert_eq!(
        hatch_contents(&app, satellite, 0),
        Loot::Item(ItemKind::Flare)
    );
}

#[test]
fn a_beam_on_a_wreck_opens_its_hatches_one_by_one_in_order() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let wreck = spawn_test_derelict(&mut app, DerelictKind::Wreck, Vec2::ZERO, Loot::Nothing);
    app.world_mut()
        .get_mut::<kyper_sim::salvage::DerelictLoot>(wreck)
        .unwrap()
        .0
        .fill(Stowage::from(Loot::Substances {
            kind: SubstanceKind::Brack,
            units: 5,
        }));
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -15.0));
    app.update();
    hold_beam(&mut app, ship, Vec2::Y, true);
    app.update();
    app.update();
    let Salvage::Working { spot: first, .. } = salvage_state(&app, ship) else {
        panic!("the beam starts salvaging");
    };
    assert_eq!(first, 0);
    let revealed = |app: &App| -> Vec<bool> {
        app.world()
            .get::<kyper_sim::salvage::HatchContents>(wreck)
            .unwrap()
            .0
            .iter()
            .map(Option::is_some)
            .collect()
    };
    assert!(!revealed(&app).contains(&true), "nothing is known yet");

    let hatches = app.world().get::<Derelict>(wreck).unwrap().spots.len();
    let ticks = app.world().resource::<SalvageConfig>().wreck_ticks;
    run_until(&mut app, ticks + 4, |app| spent_spots(app, wreck) == 1);
    assert_eq!(spent_spots(&app, wreck), 1, "one hatch at a time");
    app.update();
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances().units(),
        0,
        "the substances stay in the hatch"
    );
    assert_eq!(
        revealed(&app).iter().filter(|known| **known).count(),
        1,
        "only the open hatch shows what it holds"
    );
    assert_eq!(
        hatch_contents(&app, wreck, first),
        Loot::Substances {
            kind: SubstanceKind::Brack,
            units: 5
        }
    );
    assert!(
        matches!(salvage_state(&app, ship), Salvage::Working { spot, .. } if spot != first),
        "on to the next"
    );
    run_until(&mut app, ticks * hatches as u32 + 16, |app| {
        spent_spots(app, wreck) == hatches
    });
    assert_eq!(
        spent_spots(&app, wreck),
        hatches,
        "the beam empties the wreck"
    );
}

#[test]
fn releasing_the_beam_resets_the_hatch_in_progress() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let wreck = spawn_test_derelict(&mut app, DerelictKind::Wreck, Vec2::ZERO, Loot::Nothing);
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -15.0));
    app.update();

    hold_beam(&mut app, ship, Vec2::Y, true);
    app.update();
    app.update();
    let Salvage::Working {
        done_tick: first, ..
    } = salvage_state(&app, ship)
    else {
        panic!("the beam starts salvaging");
    };
    for _ in 0..60 {
        app.update();
    }
    hold_beam(&mut app, ship, Vec2::Y, false);
    app.update();
    assert_eq!(salvage_state(&app, ship), Salvage::Idle, "releasing stops");
    hold_beam(&mut app, ship, Vec2::Y, true);
    app.update();
    app.update();
    let Salvage::Working {
        done_tick: again, ..
    } = salvage_state(&app, ship)
    else {
        panic!("beaming again starts over");
    };
    assert!(again > first + 60, "progress resets");
    assert_eq!(spent_spots(&app, wreck), 0);
}

/// What a ship has no room for stays in the hatch, for anyone whose beam holds the
/// derelict; substances go in as far as they fit, and the rest stays.
#[test]
fn a_hatch_keeps_what_does_not_fit_for_anyone() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let satellite = spawn_test_derelict(
        &mut app,
        DerelictKind::Satellite,
        Vec2::new(0.0, 12.0),
        Loot::Nothing,
    );
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rival = spawn_test_ship(&mut app, Vec2::new(0.0, 24.0));
    let capacity = substance_capacity(&app, ship);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(capacity - 4));
    app.update();
    hold_beam(&mut app, ship, Vec2::Y, true);
    let ticks = app.world().resource::<SalvageConfig>().satellite_ticks;
    run_until(&mut app, ticks + 8, |app| {
        spot_state(app, satellite) == SpotState::Open
    });
    // A hatch of substances: as many as fit go in.
    let rare = |units| Loot::Substances {
        kind: SubstanceKind::Halcene,
        units,
    };
    app.world_mut()
        .get_mut::<kyper_sim::salvage::HatchContents>(satellite)
        .unwrap()
        .0[0] = Some(rare(10).into());
    let take = InventoryAction::TakeFromHatch {
        derelict: satellite,
        spot: 0,
        part: HatchPart::Loot,
    };
    press_inventory(&mut app, ship, take);
    let hold = app.world().get::<Hold>(ship).unwrap().substances();
    assert_eq!(hold.units_of(SubstanceKind::Halcene), 4, "as many as fit");
    assert_eq!(hatch_contents(&app, satellite, 0), rare(6));
    assert_eq!(loose_units(&mut app), 0, "nothing spills");

    // The rest is anyone's: a rival beams the satellite from the other side and takes it.
    hold_beam(&mut app, ship, Vec2::Y, false);
    hold_beam(&mut app, rival, Vec2::NEG_Y, true);
    run_until(&mut app, 64, |app| {
        app.world().get::<TractorBeam>(rival).unwrap().target() == Some(satellite)
    });
    press_inventory(&mut app, rival, take);
    let hold = app.world().get::<Hold>(rival).unwrap().substances();
    assert_eq!(hold.units_of(SubstanceKind::Halcene), 6);
    assert_eq!(hatch_contents(&app, satellite, 0), Loot::Nothing);
}

/// A player who leaves mid-match leaves their ship behind as a derelict, drifting on, with
/// what it carried behind its hatches.
#[test]
fn an_abandoned_ship_becomes_a_derelict_holding_what_it_carried() {
    use avian2d::prelude::LinearVelocity;
    use kyper_sim::item::ItemKind;
    use kyper_sim::salvage::{DerelictLoot, Loot};
    use kyper_sim::weapon::{WeaponKind, Weapons};
    let mut app = empty_app();
    let heavy = StockFitting::Heavy.fitting();
    let ship = spawn_test_ship_of(&mut app, heavy.clone(), Vec2::new(3.0, 4.0));
    let hold_config = app.world().resource::<HoldConfig>().clone();
    let mut entity = app.world_mut().entity_mut(ship);
    let mut hold = entity.get_mut::<Hold>().unwrap();
    hold.set_substances(brack(12));
    assert!(hold.add(Thing::Item(ItemKind::RepairKit), &hold_config));
    assert!(hold.add(Thing::Module(Module::CargoPod), &hold_config));
    entity
        .get_mut::<Weapons>()
        .unwrap()
        .fit(WeaponKind::GrenadeLauncher);
    entity.insert(LinearVelocity(Vec2::new(1.5, 0.0)));

    app.world_mut().trigger(AbandonShip { entity: ship });
    app.world_mut().flush();

    assert!(app.world().get_entity(ship).is_err(), "the ship is gone");
    let (derelict, loot, velocity) = app
        .world_mut()
        .query::<(&Derelict, &DerelictLoot, &LinearVelocity)>()
        .single(app.world())
        .unwrap();
    assert_eq!(derelict.kind, DerelictKind::Ship(heavy));
    let loot: Vec<Loot> = loot.0.iter().map(|stowage| stowage.loot).collect();
    assert_eq!(
        loot,
        [
            Loot::Substances {
                kind: SubstanceKind::Brack,
                units: 12
            },
            Loot::Item(ItemKind::RepairKit),
            Loot::Weapon(WeaponKind::GrenadeLauncher),
            Loot::Module(Module::CargoPod),
        ]
    );
    assert_eq!(derelict.spots.len(), 4);
    assert!(
        derelict
            .spots
            .iter()
            .all(|spot| spot.state == SpotState::Sealed)
    );
    assert_eq!(velocity.0, Vec2::new(1.5, 0.0), "it drifts on");
}

/// The canisters on the mounts of a player who leaves mid-match come off loose with what they
/// hold, for anyone to take.
#[test]
fn an_abandoned_ship_lets_its_mounted_canisters_go() {
    use avian2d::prelude::Position;
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(3.0, 4.0));
    app.update();
    mount_canister(&mut app, ship, 0, 7);
    mount_canister(&mut app, ship, 1, 5);
    let hung = [0, 1].map(|mount| mount_flank(&app, ship, mount));

    app.world_mut().trigger(AbandonShip { entity: ship });
    app.world_mut().flush();

    let mut canisters: Vec<(u32, Vec2)> = app
        .world_mut()
        .query::<(&Canister, &Position)>()
        .iter(app.world())
        .map(|(canister, position)| {
            assert_eq!(canister.custody.owner(), None, "anyone's");
            (canister.substances.units(), position.0)
        })
        .collect();
    canisters.sort_by_key(|(units, _)| std::cmp::Reverse(*units));
    assert_eq!(
        canisters
            .iter()
            .map(|(units, _)| *units)
            .collect::<Vec<_>>(),
        [7, 5]
    );
    for ((_, position), hung) in canisters.iter().zip(hung) {
        assert!(
            position.distance(hung) < 1.5,
            "{position} instead of {hung}"
        );
    }
}

/// Whoever salvages an abandoned free ship finds the cannon it had found, not its own.
#[test]
fn an_abandoned_free_ship_does_not_hold_its_cannon() {
    use kyper_sim::salvage::{DerelictLoot, Loot};
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_spare(&mut app, ship, WeaponKind::Cannon);
    app.world_mut().trigger(AbandonShip { entity: ship });
    app.world_mut().flush();
    let mut loot = app.world_mut().query::<&DerelictLoot>();
    let [stowage] = loot.single(app.world()).unwrap().0[..] else {
        panic!("one hatch, for the cannon")
    };
    assert_eq!(stowage.loot, Loot::Weapon(WeaponKind::Cannon));
}

/// A module taken from a hatch goes into the hold as gear, by its weight; it isn't fitted.
#[test]
fn a_salvaged_module_is_carried_not_fitted() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let satellite = spawn_test_derelict(
        &mut app,
        DerelictKind::Satellite,
        Vec2::new(0.0, 12.0),
        Loot::Module(Module::Engine(Engine::Large)),
    );
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    hold_beam(&mut app, ship, Vec2::Y, true);
    let ticks = app.world().resource::<SalvageConfig>().satellite_ticks;
    run_until(&mut app, ticks + 8, |app| {
        spot_state(app, satellite) == SpotState::Open
    });
    app.update();
    press_inventory(
        &mut app,
        ship,
        InventoryAction::TakeFromHatch {
            derelict: satellite,
            spot: 0,
            part: HatchPart::Loot,
        },
    );
    let hold_config = app.world().resource::<HoldConfig>().clone();
    let hold = app.world().get::<Hold>(ship).unwrap();
    assert_eq!(hold.modules(), [Module::Engine(Engine::Large)]);
    assert_eq!(
        hold.load_grams(&hold_config),
        hold_config.large_engine_grams
    );
    assert_eq!(
        app.world().get::<Fitting>(ship),
        Some(&Fitting::default()),
        "not fitted mid-raid"
    );
}

/// A ship that is out (destroyed, aboard or extracted) leaves nothing behind.
#[test]
fn an_abandoned_ship_that_is_out_leaves_no_derelict() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInactive::Aboard);

    app.world_mut().trigger(AbandonShip { entity: ship });
    app.world_mut().flush();

    assert!(app.world().get_entity(ship).is_err());
    let derelicts = app
        .world_mut()
        .query::<&Derelict>()
        .iter(app.world())
        .count();
    assert_eq!(derelicts, 0);
}

#[test]
fn two_beams_on_one_wreck_work_different_hatches() {
    use kyper_sim::salvage::DerelictLoot;
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let wreck = spawn_test_derelict(&mut app, DerelictKind::Wreck, Vec2::ZERO, Loot::Nothing);
    // All four hatches, whichever one the roll left out.
    let hatches = DerelictKind::Wreck.hatches(&ModuleConfig::default());
    app.world_mut().get_mut::<Derelict>(wreck).unwrap().spots = hatches
        .iter()
        .map(|&offset| SalvageSpot {
            offset,
            state: SpotState::Sealed,
        })
        .collect();
    app.world_mut().get_mut::<DerelictLoot>(wreck).unwrap().0 =
        vec![Loot::Nothing.into(); hatches.len()];
    let a = spawn_test_ship(&mut app, Vec2::new(-1.4, -15.0));
    let b = spawn_test_ship(&mut app, Vec2::new(-14.0, -3.0));
    app.update();
    hold_beam(&mut app, a, Vec2::Y, true);
    hold_beam(&mut app, b, Vec2::X, true);
    app.update();
    app.update();
    let (
        Salvage::Working {
            body: body_a,
            spot: spot_a,
            ..
        },
        Salvage::Working {
            body: body_b,
            spot: spot_b,
            ..
        },
    ) = (salvage_state(&app, a), salvage_state(&app, b))
    else {
        panic!(
            "both beams salvage: {:?}, {:?}",
            salvage_state(&app, a),
            salvage_state(&app, b)
        );
    };
    assert_eq!((body_a, body_b), (wreck, wreck));
    assert_ne!(spot_a, spot_b, "a hatch is worked by one beam at a time");
    assert_eq!(spot_a.min(spot_b), 0, "in order");
    assert_eq!(spot_a.max(spot_b), 1, "in order");
}
