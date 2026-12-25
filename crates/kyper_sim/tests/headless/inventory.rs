//! Taking things in, throwing them out and swapping weapons.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// However near, a pickup is taken only while the ship's beam holds it.
#[test]
fn taking_needs_the_beam() {
    let stow_radius = InventoryConfig::default().stow_radius;
    for distance in [stow_radius - 1.0, stow_radius + 3.0] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let flare = spawn_test_pickup(
            &mut app,
            Vec2::new(0.0, distance),
            Pickup::Item(ItemKind::Flare),
        );
        app.update();
        press_inventory(&mut app, ship, InventoryAction::Take(flare));
        assert_eq!(item_count(&app, ship, ItemKind::Flare), 0, "no beam");

        beam_pickup(&mut app, ship, flare);
        press_inventory(&mut app, ship, InventoryAction::Take(flare));
        run_until(&mut app, 32, |app| app.world().get_entity(flare).is_err());
        assert_eq!(item_count(&app, ship, ItemKind::Flare), 1, "on the beam");
        assert!(app.world().get_entity(flare).is_err());
    }
}

/// Making room for a pickup that the beam holds behind the ship: what goes out of the back flies
/// past it, so it neither cuts the beam nor blocks the way in.
#[test]
fn throwing_out_to_make_room_keeps_the_pickup_on_the_beam() {
    let spare = Thing::Item(ItemKind::ShieldCharge);
    let substances = Thing::Substance(SubstanceKind::Brack);
    for (thrown, count) in [(spare, 1), (substances, 60)] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let kit = spawn_test_pickup(
            &mut app,
            Vec2::new(0.0, -12.0),
            Pickup::Item(ItemKind::RepairKit),
        );
        app.update();
        let config = HoldConfig::default();
        let mut hold = Hold::with_capacity(count * config.grams(thrown));
        assert_eq!(hold.add_up_to(thrown, count, &config), count);
        let kit_fits_after =
            hold.capacity_grams() >= config.grams(Thing::Item(ItemKind::RepairKit));
        assert!(kit_fits_after, "{thrown:?}");
        app.world_mut().entity_mut(ship).insert(hold);
        beam_pickup(&mut app, ship, kit);
        press_inventory(
            &mut app,
            ship,
            InventoryAction::Drop {
                thing: thrown,
                count,
            },
        );
        assert_eq!(beam_target(&app, ship), Some(kit), "{thrown:?}");
        press_inventory(&mut app, ship, InventoryAction::Take(kit));
        run_until(&mut app, 96, |app| app.world().get_entity(kit).is_err());
        assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 1, "{thrown:?}");
    }
}

/// Throwing a thing out of the back: it leaves the hold and floats off behind the ship,
/// with its velocity and a push backwards.
#[test]
fn a_dropped_thing_goes_out_of_the_back() {
    use avian2d::prelude::{LinearVelocity, Rotation};
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::Decoy, 1);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .add(Thing::Module(Module::CargoPod), &HoldConfig::default());
    app.world_mut()
        .entity_mut(ship)
        .insert(LinearVelocity(Vec2::new(2.0, 0.0)));
    app.update();
    let behind = *app.world().get::<Rotation>(ship).unwrap() * Vec2::NEG_Y;

    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: Thing::Item(ItemKind::Decoy),
            count: 1,
        },
    );
    assert_eq!(item_count(&app, ship, ItemKind::Decoy), 0);
    let ship_position = pos(&app, ship);
    let ship_velocity = app.world().get::<LinearVelocity>(ship).unwrap().0;
    let (position, velocity) = app
        .world_mut()
        .query::<(&Pickup, &Transform, &LinearVelocity)>()
        .iter(app.world())
        .find(|(pickup, ..)| **pickup == Pickup::Item(ItemKind::Decoy))
        .map(|(_, transform, velocity)| (transform.translation.truncate(), velocity.0))
        .expect("the decoy floats loose");
    assert!(
        (position - ship_position).dot(behind) > 1.0,
        "behind the ship: {position} from {ship_position}"
    );
    assert!(
        (velocity - ship_velocity).dot(behind) > 0.5,
        "pushed backwards: {velocity} at {ship_velocity}"
    );

    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: Thing::Module(Module::CargoPod),
            count: 1,
        },
    );
    assert!(app.world().get::<Hold>(ship).unwrap().modules().is_empty());
    assert_eq!(
        app.world_mut()
            .query::<&Pickup>()
            .iter(app.world())
            .filter(|pickup| **pickup == Pickup::Module(Module::CargoPod))
            .count(),
        1
    );
    // Nothing of it in the hold: nothing goes out.
    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: Thing::Item(ItemKind::Decoy),
            count: 1,
        },
    );
    assert_eq!(loose_items(&mut app, ItemKind::Decoy), 1);
}

/// Substances go out of the back by kind, in as many canisters as it takes, as far as the hold
/// has them.
#[test]
fn substances_go_out_of_the_back_in_canisters() {
    let mut app = empty_app();
    let ship = spawn_test_ship_of(&mut app, StockFitting::Heavy.fitting(), Vec2::ZERO);
    app.update();
    let mut substances = brack(30);
    substances.add(Substances::of(SubstanceKind::Halcene, 100));
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(substances);
    let capacity = app.world().resource::<CanisterConfig>().capacity;

    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: Thing::Substance(SubstanceKind::Brack),
            count: 10,
        },
    );
    let loads: Vec<Substances> = canisters(&mut app)
        .into_iter()
        .map(|(_, canister)| canister.substances)
        .collect();
    assert_eq!(loads, [brack(10)]);

    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: Thing::Substance(SubstanceKind::Halcene),
            count: 1000,
        },
    );
    let mut rare: Vec<u32> = canisters(&mut app)
        .into_iter()
        .map(|(_, canister)| canister.substances.units_of(SubstanceKind::Halcene))
        .filter(|&units| units > 0)
        .collect();
    rare.sort();
    assert_eq!(rare, [100 - capacity, capacity]);
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances(),
        brack(20)
    );
    assert_eq!(loose_units(&mut app), 0);
}

/// Equipping a spare weapon swaps it with the fitted one at once, but the gun can't fire
/// for `equip_ticks`.
#[test]
fn an_equipped_weapon_fires_only_after_a_moment() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    app.world_mut()
        .get_mut::<Weapons>(ship)
        .unwrap()
        .fit(WeaponKind::GrenadeLauncher);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .add(Thing::Weapon(WeaponKind::Cannon), &HoldConfig::default());
    let equip_ticks = app.world().resource::<InventoryConfig>().equip_ticks;
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        aim: Vec2::Y,
        inventory: Some(InventoryAction::Equip(WeaponKind::Cannon)),
        ..default()
    });
    let shots = |app: &mut App| {
        app.world_mut()
            .query::<&Projectile>()
            .iter(app.world())
            .count()
    };
    let pressed = tick(&app) + 1;
    let first_shot = (0..equip_ticks + 32).find_map(|_| {
        app.update();
        (shots(&mut app) > 0).then(|| tick(&app))
    });
    assert_eq!(active_weapon(&app, ship), WeaponKind::Cannon);
    assert_eq!(spare_weapons(&app, ship), [WeaponKind::GrenadeLauncher]);
    let first_shot = first_shot.expect("the cannon fires once ready");
    assert!(
        first_shot >= pressed + equip_ticks as u64,
        "no shot while equipping: pressed at {pressed}, fired at {first_shot}"
    );
    assert!(first_shot <= pressed + equip_ticks as u64 + 2);
    assert!(app.world().get::<Weapons>(ship).unwrap().is_ready());
}

/// Moving substances to a canister goes by kind: the others stay in the hold.
#[test]
fn canister_transfers_move_one_kind() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let canister = spawn_loose_canister(&mut app, Vec2::new(0.0, 5.0), 0);
    app.update();
    let mut substances = brack(20);
    substances.add(Substances::of(SubstanceKind::Halcene, 5));
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(substances);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        ..default()
    });
    run_until(&mut app, 64, |app| {
        app.world().get::<TractorBeam>(ship).unwrap().target() == Some(canister)
    });
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        inventory: Some(InventoryAction::FillCanister {
            canister: CarriedCanister::Towed(canister),
            kind: SubstanceKind::Halcene,
        }),
        ..default()
    });
    let fill_ticks = app.world().resource::<CanisterConfig>().fill_ticks;
    for _ in 0..fill_ticks * 12 {
        app.update();
    }
    assert_eq!(
        app.world().get::<Canister>(canister).unwrap().substances,
        Substances::of(SubstanceKind::Halcene, 5)
    );
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances(),
        brack(20)
    );
}

/// A network client predicts what its inventory actions do to the hold, but leaves
/// spawning and despawning to the server.
#[test]
fn a_client_predicts_inventory_actions_in_the_hold() {
    let mut app = client_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let flare = spawn_test_pickup(&mut app, Vec2::new(1.5, 0.0), Pickup::Item(ItemKind::Flare));
    app.update();
    app.world_mut().get_mut::<Hold>(ship).unwrap().add(
        Thing::Weapon(WeaponKind::MiningLaser),
        &HoldConfig::default(),
    );

    beam_pickup(&mut app, ship, flare);
    press_inventory(&mut app, ship, InventoryAction::Take(flare));
    assert_eq!(item_count(&app, ship, ItemKind::Flare), 1, "predicted");
    assert!(
        app.world().get_entity(flare).is_ok(),
        "the server despawns it"
    );

    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: Thing::Item(ItemKind::Flare),
            count: 1,
        },
    );
    assert_eq!(item_count(&app, ship, ItemKind::Flare), 0, "predicted");
    assert_eq!(
        loose_items(&mut app, ItemKind::Flare),
        1,
        "only the old one"
    );

    press_inventory(
        &mut app,
        ship,
        InventoryAction::Equip(WeaponKind::MiningLaser),
    );
    assert_eq!(active_weapon(&app, ship), WeaponKind::MiningLaser);
}

/// An AI pilot takes what it can use and leaves gear it can't (a module: it keeps no
/// stash).
#[test]
fn ai_takes_what_it_can_use_and_leaves_the_rest() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let pod = spawn_test_pickup(
        &mut app,
        Vec2::new(5.0, 0.0),
        Pickup::Module(Module::CargoPod),
    );
    let kit = spawn_test_pickup(
        &mut app,
        Vec2::new(-12.0, 0.0),
        Pickup::Item(ItemKind::RepairKit),
    );
    run_until(&mut app, 64 * 10, |app| {
        item_count(app, ai, ItemKind::RepairKit) > 0
    });
    assert_eq!(item_count(&app, ai, ItemKind::RepairKit), 1);
    assert!(app.world().get_entity(kit).is_err());
    assert!(app.world().get_entity(pod).is_ok(), "the pod stays");
    assert!(app.world().get::<Hold>(ai).unwrap().modules().is_empty());
}

/// A pilot whose beam caught what it is after takes it in with one press and waits for it.
#[test]
fn ai_waits_for_a_beamed_pickup_to_arrive() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let kit = spawn_test_pickup(
        &mut app,
        Vec2::new(-25.0, 0.0),
        Pickup::Item(ItemKind::RepairKit),
    );
    let collects = |app: &App| {
        matches!(app.world().get::<AiPilot>(ai).unwrap().goal,
            AiGoal::Collect { pickup } if pickup == kit)
    };
    run_until(&mut app, 64 * 2, |app| collects(app));
    assert!(collects(&app));
    app.world_mut()
        .entity_mut(ai)
        .insert(TractorBeam::Attached {
            target: kit,
            local_anchor: Vec2::ZERO,
            pull: BeamPull::Rope { length: 30.0 },
            tension: 0.0,
        });
    let mut presses = 0;
    run_until(&mut app, 64, |app| {
        presses += app
            .world()
            .get::<ShipInput>(ai)
            .unwrap()
            .inventory
            .is_some() as u32;
        item_count(app, ai, ItemKind::RepairKit) > 0
    });
    assert_eq!(item_count(&app, ai, ItemKind::RepairKit), 1);
    assert_eq!(presses, 1);
}

/// A pilot with a full hold throws out Brack, in a canister, to make room for a
/// found weapon worth more.
#[test]
fn ai_throws_out_commons_for_a_better_find() {
    let mut app = empty_app();
    // Not off to bank the full hold: here it only collects.
    app.insert_resource(AiConfig {
        evacuate_fill: 2.0,
        ..default()
    });
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    app.update();
    let capacity = substance_capacity(&app, ai);
    app.world_mut()
        .get_mut::<Hold>(ai)
        .unwrap()
        .set_substances(brack(capacity));
    let laser = spawn_test_pickup(
        &mut app,
        Vec2::new(8.0, 0.0),
        Pickup::Weapon(WeaponKind::MiningLaser),
    );
    run_until(&mut app, 64 * 10, |app| {
        app.world().get_entity(laser).is_err()
    });
    assert!(spare_weapons(&app, ai).contains(&WeaponKind::MiningLaser));
    let thrown: u32 = canisters(&mut app)
        .iter()
        .map(|(_, canister)| canister.substances.units_of(SubstanceKind::Brack))
        .sum();
    let held = app.world().get::<Hold>(ai).unwrap().substances().units();
    assert!(thrown > 0, "brack went out in a canister");
    assert_eq!(held + thrown, capacity, "no more than needed: {thrown}");
}
