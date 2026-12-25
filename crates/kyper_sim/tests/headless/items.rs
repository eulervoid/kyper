//! Items, weapons and materials that ships carry.

use bevy::prelude::*;
use kyper_sim::prelude::*;
use kyper_sim::salvage::{HatchPart, Stowage};

use crate::common::*;

#[test]
fn shield_charge_refills_a_broken_shield_after_a_second() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::ShieldCharge, 1);
    hit(&mut app, ship, 1000.0);
    app.update();
    assert_eq!(shield(&app, ship), 0.0, "the shield should be broken");
    // Let the break's exposure run out, so only the item use exposes the ship.
    for _ in 0..app.world().resource::<LightConfig>().exposure_ticks {
        app.update();
    }

    press_use(&mut app, ship, ItemKind::ShieldCharge);
    for _ in 0..use_ticks(&app) / 2 {
        app.update();
    }
    assert!(matches!(
        item_use(&app, ship),
        ItemUse::Using {
            kind: ItemKind::ShieldCharge,
            ..
        }
    ));
    let tick = app.world().resource::<SimTick>().0;
    assert!(
        app.world().get::<Exposure>(ship).unwrap().until_tick > tick,
        "using an item should expose the ship"
    );
    // Damage doesn't interrupt the use.
    hit(&mut app, ship, 5.0);
    app.update();
    assert!(matches!(item_use(&app, ship), ItemUse::Using { .. }));
    assert_eq!(shield(&app, ship), 0.0);
    assert_eq!(
        item_count(&app, ship, ItemKind::ShieldCharge),
        1,
        "used up only once done"
    );

    for _ in 0..use_ticks(&app) / 2 {
        app.update();
    }
    assert_eq!(item_use(&app, ship), ItemUse::Idle);
    assert_eq!(
        shield(&app, ship),
        app.world().resource::<ItemConfig>().shield_charge_amount
    );
    assert_eq!(item_count(&app, ship, ItemKind::ShieldCharge), 0);
}

#[test]
fn repair_kit_mends_the_main_parts() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::RepairKit, 1);
    hit(&mut app, ship, 1000.0);
    app.update();
    hit(&mut app, ship, 20.0);
    app.update();
    let max = main_strength(&app, ship);
    assert_eq!(health(&app, ship), max - 20.0);

    press_use(&mut app, ship, ItemKind::RepairKit);
    for _ in 0..use_ticks(&app) {
        app.update();
    }
    assert_eq!(health(&app, ship), max);
    assert_eq!(shield(&app, ship), 0.0, "a kit mends the parts only");
    assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 0);
}

fn warp_beacon_ticks(app: &App) -> u32 {
    app.world().resource::<ItemConfig>().warp_beacon_ticks
}

/// A warp beacon takes the ship out where it is, hits or not, with what a transport would have
/// taken out. An AI pilot comes back with the free loadout.
#[test]
fn a_warp_beacon_takes_the_ship_out_on_the_spot() {
    let mut app = empty_app();
    let ship = spawn_outfitted_ship(&mut app, Vec2::new(3.0, -5.0));
    give_items(&mut app, ship, ItemKind::WarpBeacon, 1);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(7));

    press_use(&mut app, ship, ItemKind::WarpBeacon);
    for _ in 0..warp_beacon_ticks(&app) / 2 {
        app.update();
    }
    let now = *app.world().resource::<SimTick>();
    let ears = pos(&app, ship) + Vec2::X * 75.0;
    let listener = app.world_mut().spawn_empty().id();
    let heard = app.world().resource::<Noises>().heard_last_tick(
        listener,
        ears,
        &Sight::default(),
        SimTick(now.0 + 1),
    );
    assert_eq!(heard.map(|noise| noise.source), Some(ship), "heard afar");
    assert!(app.world().get::<Exposure>(ship).unwrap().until_tick > now.0);
    hit(&mut app, ship, 5.0);
    for _ in 0..warp_beacon_ticks(&app) / 2 - 2 {
        app.update();
    }
    assert!(app.world().get::<ShipInactive>(ship).is_none(), "not yet");
    let spot = pos(&app, ship);
    hand_to_pilot(&mut app, ship);
    run_until(&mut app, 4, |app| {
        app.world().get::<ShipInactive>(ship).is_some()
    });

    assert!(matches!(
        app.world().get::<ShipInactive>(ship),
        Some(ShipInactive::Extracted { banked }) if banked.units() == 7
    ));
    let warp_out = app.world_mut().query::<&WarpOut>().single(app.world());
    assert_eq!(warp_out.unwrap().traveller, WarpOutTraveller::Ship);
    assert!(warp_outs(&mut app)[0].distance(spot) < 0.5);
    let extracted = Gear {
        substances: brack(7),
        ..test_loadout().gear()
    };
    assert_eq!(app.world().get::<Haul>(ship).unwrap().extracted, extracted);

    run_until_next_run(&mut app, ship);
    app.update();
    assert!(is_free(&app, ship), "it comes back with the free loadout");
    assert_eq!(item_use(&app, ship), ItemUse::Idle);
    assert_eq!(app.world().get::<Haul>(ship).unwrap().extracted, extracted);
}

#[test]
fn a_warp_beacon_banks_the_canisters_on_the_ships_mounts() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::WarpBeacon, 1);
    load_substances(&mut app, ship, 5);
    mount_canister(&mut app, ship, 0, 40);
    press_use(&mut app, ship, ItemKind::WarpBeacon);
    let ticks = warp_beacon_ticks(&app);
    run_until(&mut app, ticks + 4, |app| {
        app.world().get::<ShipInactive>(ship).is_some()
    });
    let haul = app.world().get::<Haul>(ship).unwrap();
    assert_eq!(haul.extracted.substances.units(), 45);
    assert_eq!(mounts(&app, ship).mounted().count(), 0);
}

#[test]
fn a_ship_destroyed_while_space_gathers_stays_and_drops_its_warp_beacon() {
    let mut app = empty_app();
    spawn_bystander(&mut app);
    let ship = spawn_outfitted_ship(&mut app, Vec2::ZERO);
    spare_what_is_aboard(&mut app);
    give_items(&mut app, ship, ItemKind::WarpBeacon, 1);
    press_use(&mut app, ship, ItemKind::WarpBeacon);
    for _ in 0..warp_beacon_ticks(&app) / 2 {
        app.update();
    }
    destroy_ship(&mut app, ship);
    let dropped = app
        .world_mut()
        .query::<&Pickup>()
        .iter(app.world())
        .filter(|pickup| **pickup == Pickup::Item(ItemKind::WarpBeacon))
        .count();
    assert_eq!(dropped, 1, "for the hunter");
    for _ in 0..warp_beacon_ticks(&app) {
        app.update();
        assert!(warp_outs(&mut app).is_empty());
    }
    assert_eq!(app.world().get::<Haul>(ship), Some(&Haul::default()));
}

/// It ends the run, and the results tell of an extraction.
#[test]
fn a_warp_beacon_ends_the_run() {
    let mut app = empty_app();
    let ship = spawn_outfitted_ship(&mut app, Vec2::ZERO);
    give_items(&mut app, ship, ItemKind::WarpBeacon, 2);
    press_use(&mut app, ship, ItemKind::WarpBeacon);
    let ticks = warp_beacon_ticks(&app);
    run_until(&mut app, ticks + 4, |app| {
        app.world().get::<ShipInactive>(ship).is_some()
    });
    assert!(matches!(
        app.world().get::<ShipInactive>(ship),
        Some(ShipInactive::Extracted { .. })
    ));
    run_until(&mut app, 64 * 4, |app| {
        app.world().contains_resource::<MatchResults>()
    });
    let result = &app.world().resource::<MatchResults>().ships[0];
    assert_eq!(result.fate, ShipFate::Extracted);
    assert_eq!(
        result.haul.extracted.count(ItemKind::WarpBeacon),
        1,
        "the used one is gone, the spare comes out"
    );
}

/// A pilot that would lose a fight leaves with its warp beacon; one with an even chance keeps it.
#[test]
fn ai_leaves_with_a_warp_beacon_when_it_is_outmatched() {
    for (charge, leaves) in [(30.0, true), (100.0, false)] {
        let mut app = empty_app();
        let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
        spawn_test_ship(&mut app, Vec2::new(0.0, 18.0));
        app.update();
        app.world_mut().get_mut::<Shield>(pilot).unwrap().charge = charge;
        give_items(&mut app, pilot, ItemKind::WarpBeacon, 1);
        let uses_it = happens_within(&mut app, 64 * 2, |app| {
            item_use(app, pilot) != ItemUse::Idle
        });
        assert_eq!(uses_it, leaves, "{charge}");
        if leaves {
            let ticks = warp_beacon_ticks(&app);
            run_until(&mut app, ticks + 4, |app| {
                app.world().get::<ShipInactive>(pilot).is_some()
            });
            assert!(matches!(
                app.world().get::<ShipInactive>(pilot),
                Some(ShipInactive::Extracted { .. })
            ));
        }
    }
}

#[test]
fn using_an_item_that_cannot_help_costs_nothing() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::ShieldCharge, 1);
    give_items(&mut app, ship, ItemKind::RepairKit, 1);
    let used = [ItemKind::ShieldCharge, ItemKind::RepairKit];
    for kind in used {
        press_use(&mut app, ship, kind);
        assert_eq!(item_use(&app, ship), ItemUse::Idle);
    }
    for _ in 0..use_ticks(&app) {
        app.update();
    }
    for kind in used {
        assert_eq!(item_count(&app, ship, kind), 1);
    }
}

/// Items don't go into the hold on contact: a press takes the one on the beam, and only if it
/// fits.
#[test]
fn taking_is_deliberate_and_needs_room() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    // Room for one item, not two.
    let config = app.world().resource::<HoldConfig>().clone();
    let item_units = config.shield_charge_grams.div_ceil(config.substance_grams);
    let capacity = substance_capacity(&app, ship);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(capacity - item_units));
    let pickups = [(ItemKind::ShieldCharge, 1.0), (ItemKind::RepairKit, -1.0)]
        .map(|(kind, x)| spawn_test_pickup(&mut app, Vec2::new(x, 0.0), Pickup::Item(kind)));
    for _ in 0..32 {
        app.update();
    }
    assert!(
        pickups
            .iter()
            .all(|&pickup| app.world().get_entity(pickup).is_ok()),
        "touching the ship takes nothing"
    );
    for pickup in pickups {
        beam_pickup(&mut app, ship, pickup);
        press_inventory(&mut app, ship, InventoryAction::Take(pickup));
    }
    let left = pickups
        .iter()
        .filter(|&&pickup| app.world().get_entity(pickup).is_ok())
        .count();
    assert_eq!(left, 1, "no room for the second: it should stay");
    let carried = item_count(&app, ship, ItemKind::ShieldCharge)
        + item_count(&app, ship, ItemKind::RepairKit);
    assert_eq!(carried, 1);
}

fn relative_speed(app: &App, body: Entity, ship: Entity) -> f32 {
    use avian2d::prelude::LinearVelocity;
    let velocity = |entity| app.world().get::<LinearVelocity>(entity).unwrap().0;
    velocity(body).distance(velocity(ship))
}

/// A pickup on the beam flies to the ship after a tap, closing in all the way, and goes into
/// the hold at the hull, without touching the ship.
#[test]
fn a_beamed_pickup_flies_to_the_ship_before_it_is_in_the_hold() {
    for (distance, max_ticks) in [(8.0, 32), (20.0, 40), (38.0, 56)] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let kit = spawn_test_pickup(
            &mut app,
            Vec2::new(0.0, distance),
            Pickup::Item(ItemKind::RepairKit),
        );
        app.update();
        beam_pickup(&mut app, ship, kit);
        tap_take(&mut app, ship, kit);
        assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 0);
        let mut ticks = 0;
        let mut last_distance = distance;
        while app.world().get_entity(kit).is_ok() {
            assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 0);
            app.update();
            ticks += 1;
            assert!(ticks <= max_ticks, "{distance} m takes too long");
            if app.world().get_entity(kit).is_ok() {
                let now = pos(&app, kit).distance(pos(&app, ship));
                assert!(now < last_distance + 0.01, "{last_distance} -> {now}");
                last_distance = now;
            }
        }
        assert!(ticks > 8, "{distance} m: no flight, {ticks} ticks");
        assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 1);
        assert!(speed(&app, ship) < 0.1, "shoved: {}", speed(&app, ship));
        app.update();
        assert_eq!(
            app.world().get::<TractorBeam>(ship),
            Some(&TractorBeam::Idle)
        );
    }
}

/// A rock in the way or the ship's death ends the flight: the pickup stays in the world, no
/// longer fast. Letting go of the beam doesn't (see above).
#[test]
fn a_pickup_being_taken_in_is_dropped_when_cut_off() {
    #[derive(Clone, Copy, Debug)]
    enum Interruption {
        Rock,
        Death,
    }
    for interruption in [Interruption::Rock, Interruption::Death] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let kit = spawn_test_pickup(
            &mut app,
            Vec2::new(0.0, 30.0),
            Pickup::Item(ItemKind::RepairKit),
        );
        app.update();
        beam_pickup(&mut app, ship, kit);
        tap_take(&mut app, ship, kit);
        for _ in 0..20 {
            app.update();
        }
        assert!(relative_speed(&app, kit, ship) > 30.0);
        match interruption {
            Interruption::Rock => {
                spawn_test_asteroid(&mut app, Vec2::new(0.0, 8.0), 2.0);
            }
            Interruption::Death => destroy_ship(&mut app, ship),
        }
        for _ in 0..3 {
            app.update();
        }
        assert!(app.world().get_entity(kit).is_ok(), "{interruption:?}");
        assert_eq!(beam_target(&app, ship), None, "{interruption:?}");
        assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 0);
        let max = app.world().resource::<BeamConfig>().reel_speed;
        assert!(speed(&app, kit) <= max + 0.1, "{interruption:?}");
    }
}

/// Two beams on one pickup: the first press gets it, the other's beam breaks. A ship right
/// beside it that doesn't beam it gets nothing.
#[test]
fn a_contested_pickup_ends_up_in_one_hold() {
    let mut app = empty_app();
    let [first, second] = [-20.0, 20.0].map(|y| spawn_test_ship(&mut app, Vec2::new(0.0, y)));
    let kit = spawn_test_pickup(&mut app, Vec2::ZERO, Pickup::Item(ItemKind::RepairKit));
    app.update();
    beam_pickup(&mut app, first, kit);
    beam_pickup(&mut app, second, kit);
    tap_take(&mut app, first, kit);
    press_inventory(&mut app, second, InventoryAction::Take(kit));
    for _ in 0..64 {
        app.update();
    }
    let kits = |app: &App, ships: [Entity; 2]| {
        ships.map(|ship| item_count(app, ship, ItemKind::RepairKit))
    };
    assert_eq!(kits(&app, [first, second]), [1, 0]);
    assert_eq!(beam_target(&app, second), None);

    let kit = spawn_test_pickup(&mut app, Vec2::ZERO, Pickup::Item(ItemKind::RepairKit));
    let bystander = spawn_test_ship(&mut app, Vec2::new(3.0, 0.0));
    app.update();
    beam_pickup(&mut app, first, kit);
    tap_take(&mut app, first, kit);
    tap_take(&mut app, bystander, kit);
    for _ in 0..64 {
        app.update();
    }
    assert_eq!(kits(&app, [first, bystander]), [2, 0]);
    assert!(app.world().get_entity(kit).is_err());
}

/// If the hold fills up during the flight, the pickup stays beside the ship.
#[test]
fn a_pickup_without_room_on_arrival_stays_beside_the_ship() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let kit = spawn_test_pickup(
        &mut app,
        Vec2::new(0.0, 20.0),
        Pickup::Item(ItemKind::RepairKit),
    );
    app.update();
    beam_pickup(&mut app, ship, kit);
    tap_take(&mut app, ship, kit);
    let capacity = substance_capacity(&app, ship);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(capacity));
    for _ in 0..64 {
        app.update();
    }
    assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 0);
    assert_eq!(beam_target(&app, ship), None);
    assert!(relative_speed(&app, kit, ship) < 0.1);
    assert!(pos(&app, kit).distance(pos(&app, ship)) < 5.0);
}

#[test]
fn ship_death_drops_items() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::ShieldCharge, 2);
    give_items(&mut app, ship, ItemKind::RepairKit, 1);
    destroy_ship(&mut app, ship);
    for kind in ItemKind::ALL {
        assert_eq!(item_count(&app, ship, kind), 0);
    }
    let mut dropped: Vec<ItemKind> = app
        .world_mut()
        .query::<&Pickup>()
        .iter(app.world())
        .filter_map(|pickup| match pickup {
            Pickup::Item(kind) => Some(*kind),
            Pickup::Substances { .. }
            | Pickup::Weapon(_)
            | Pickup::Module(_)
            | Pickup::DamagedPart(_)
            | Pickup::Valuable(_)
            | Pickup::Material(_) => None,
        })
        .collect();
    dropped.sort_by_key(|kind| *kind as u8);
    assert_eq!(
        dropped,
        [
            ItemKind::ShieldCharge,
            ItemKind::ShieldCharge,
            ItemKind::RepairKit
        ]
    );
}

/// A found charge cannon is taken into the hold, equipping fits it, and a destroyed ship
/// drops it for the next ship to take.
#[test]
fn a_found_weapon_goes_into_the_hold_swaps_in_and_drops_on_death() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rival = spawn_test_ship(&mut app, Vec2::new(40.0, 0.0));
    app.update();
    assert_eq!(active_weapon(&app, ship), Loadout::FREE_WEAPON);
    let pickup = spawn_test_pickup(
        &mut app,
        Vec2::new(1.0, 0.0),
        Pickup::Weapon(WeaponKind::ChargeCannon),
    );
    beam_pickup(&mut app, ship, pickup);
    press_inventory(&mut app, ship, InventoryAction::Take(pickup));
    assert!(app.world().get_entity(pickup).is_err(), "the ship takes it");
    assert_eq!(active_weapon(&app, ship), Loadout::FREE_WEAPON);
    assert_eq!(spare_weapons(&app, ship), [WeaponKind::ChargeCannon]);

    // A press swaps once, however long it is held.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        inventory: Some(InventoryAction::Equip(WeaponKind::ChargeCannon)),
        ..default()
    });
    for _ in 0..4 {
        app.update();
    }
    assert_eq!(active_weapon(&app, ship), WeaponKind::ChargeCannon);
    assert_eq!(spare_weapons(&app, ship), [Loadout::FREE_WEAPON]);
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());

    destroy_ship(&mut app, ship);
    assert_eq!(
        active_weapon(&app, ship),
        Loadout::FREE_WEAPON,
        "it comes back with the free loadout's weapon"
    );
    assert!(spare_weapons(&app, ship).is_empty());
    let dropped: Vec<(Entity, WeaponKind)> = app
        .world_mut()
        .query::<(Entity, &Pickup)>()
        .iter(app.world())
        .filter_map(|(entity, pickup)| match pickup {
            Pickup::Weapon(kind) => Some((entity, *kind)),
            Pickup::Substances { .. }
            | Pickup::Item(_)
            | Pickup::Module(_)
            | Pickup::DamagedPart(_)
            | Pickup::Valuable(_)
            | Pickup::Material(_) => None,
        })
        .collect();
    let [(cannon, WeaponKind::ChargeCannon)] = dropped[..] else {
        panic!("the fitted charge cannon drops, but not the free ship's cannon: {dropped:?}")
    };

    // The rival flies up to it and takes it.
    let at = pos(&app, cannon);
    app.world_mut()
        .entity_mut(rival)
        .insert(avian2d::prelude::Position(at + at.normalize() * 3.0));
    beam_pickup(&mut app, rival, cannon);
    press_inventory(&mut app, rival, InventoryAction::Take(cannon));
    assert!(spare_weapons(&app, rival).contains(&WeaponKind::ChargeCannon));
}

/// Everything in the hold weighs: weapons and items take room substances would have taken.
#[test]
fn weapons_and_items_take_room_in_the_hold() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let capacity = substance_capacity(&app, ship);
    let config = app.world().resource::<HoldConfig>().clone();
    let weapon_units = config.weapon_grams / config.substance_grams;
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(capacity - weapon_units + 1));
    let pickup = spawn_test_pickup(
        &mut app,
        Vec2::new(1.0, 0.0),
        Pickup::Weapon(WeaponKind::Cannon),
    );
    beam_pickup(&mut app, ship, pickup);
    press_inventory(&mut app, ship, InventoryAction::Take(pickup));
    assert!(app.world().get_entity(pickup).is_ok(), "no room for it");
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .take_substances(1);
    press_inventory(&mut app, ship, InventoryAction::Take(pickup));
    assert!(app.world().get_entity(pickup).is_err(), "just fits");
    assert_eq!(
        app.world()
            .get::<Hold>(ship)
            .unwrap()
            .room_for_substances(&config),
        0
    );
}

/// Holding the charge cannon's trigger fires nothing until it is let go; then one shot,
/// harder than a bolt.
#[test]
fn the_charge_cannon_fires_when_let_go() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    app.world_mut()
        .get_mut::<Weapons>(ship)
        .unwrap()
        .fit(WeaponKind::ChargeCannon);
    let shots = |app: &mut App| {
        let mut shots = app.world_mut().query::<&Projectile>();
        shots
            .iter(app.world())
            .map(|shot| match shot.payload {
                Payload::Impact { damage, .. } => damage,
                Payload::Ion { .. } => panic!("a charged shot is no ion shot"),
                Payload::Burst(_) => panic!("a charged shot doesn't explode"),
            })
            .collect::<Vec<_>>()
    };
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        fire: true,
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }
    assert!(shots(&mut app).is_empty(), "charging, not firing");
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        ..default()
    });
    app.update();
    let fired = shots(&mut app);
    assert_eq!(fired.len(), 1, "one shot on letting go");
    assert!(
        fired[0] > CannonConfig::default().damage * 2.0,
        "two thirds charged hits hard: {}",
        fired[0]
    );
}

/// Fits `ship` with a grenade launcher and fires one shell along `aim`.
fn fire_one_shell(app: &mut App, ship: Entity, aim: Vec2) {
    app.world_mut()
        .get_mut::<Weapons>(ship)
        .unwrap()
        .fit(WeaponKind::GrenadeLauncher);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim,
        fire: true,
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput { aim, ..default() });
}

/// Runs one tick and adds the explosions not `seen` yet: (entity, where).
fn collect_explosions(app: &mut App, seen: &mut Vec<(Entity, Vec2)>) {
    app.update();
    let mut explosions = app
        .world_mut()
        .query_filtered::<(Entity, &avian2d::prelude::Position), With<Explosion>>();
    for (entity, position) in explosions.iter(app.world()) {
        if !seen.iter().any(|(known, _)| *known == entity) {
            seen.push((entity, position.0));
        }
    }
}

/// Every explosion seen while running `ticks` ticks, once each: (entity, where).
fn run_collecting_explosions(app: &mut App, ticks: usize) -> Vec<(Entity, Vec2)> {
    let mut seen = Vec::new();
    for _ in 0..ticks {
        collect_explosions(app, &mut seen);
    }
    seen
}

/// A shell that hits a ship explodes on it, and its blast takes a lot of the shield;
/// the shooter, well out of the blast, is unharmed.
#[test]
fn a_shell_explodes_on_the_ship_it_hits() {
    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 15.0));
    app.update();
    let full = ShipConfig::default().max_shield;
    fire_one_shell(&mut app, shooter, Vec2::Y);
    let explosions = run_collecting_explosions(&mut app, 64);
    let [(_, at)] = explosions[..] else {
        panic!("one explosion: {explosions:?}")
    };
    // The target's engine reaches 2.4 m aft.
    assert!(
        at.distance(Vec2::new(0.0, 15.0)) < 3.0,
        "on the target: {at}"
    );
    let blast = app.world().resource::<GrenadeLauncherConfig>().blast;
    assert!(
        full - shield(&app, target) > blast.damage * 0.8,
        "a direct hit: {}",
        shield(&app, target)
    );
    assert_eq!(
        shield(&app, shooter),
        full,
        "the shooter was out of the blast"
    );
}

/// The blast spares nobody: fired point-blank, it hurts the shooter too.
#[test]
fn a_shell_fired_point_blank_hurts_the_shooter() {
    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 4.0));
    app.update();
    let full = ShipConfig::default().max_shield;
    fire_one_shell(&mut app, shooter, Vec2::Y);
    run_collecting_explosions(&mut app, 16);
    assert!(shield(&app, target) < full);
    assert!(shield(&app, shooter) < full, "caught in its own blast");
}

/// A shell that hits nothing explodes where it runs out.
#[test]
fn a_shell_that_runs_out_explodes_where_it_is() {
    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    fire_one_shell(&mut app, shooter, Vec2::X);
    let config = app.world().resource::<GrenadeLauncherConfig>().clone();
    let mut last_seen = None;
    let mut explosions = Vec::new();
    for _ in 0..config.lifetime_ticks + 8 {
        let mut shells = app
            .world_mut()
            .query_filtered::<&avian2d::prelude::Position, With<Projectile>>();
        last_seen = shells
            .iter(app.world())
            .next()
            .map(|position| position.0)
            .or(last_seen);
        collect_explosions(&mut app, &mut explosions);
    }
    let last_seen = last_seen.expect("a shell flew");
    let [(_, at)] = explosions[..] else {
        panic!("one explosion: {explosions:?}")
    };
    assert!(
        at.distance(last_seen) < 1.0,
        "where it ran out: {at} {last_seen}"
    );
    let range = config.muzzle_speed * config.lifetime_ticks as f32 / 64.0;
    assert!((at.x - range).abs() < 6.0, "about {range} m out: {at}");
}

/// Materials lie beside a hatch's loot, whatever that is: the loot is as likely with them as
/// without, and none of them takes a hatch's place.
#[test]
fn hatches_hold_materials_beside_their_loot() {
    use kyper_sim::salvage::{DerelictLoot, Loot, derelict_bundle};
    let (config, modules) = (SalvageConfig::default(), ModuleConfig::default());
    let mut rng = SimRng::from_seed(7);
    let mut world = World::new();
    for (kind, scrap_each, electronics_each) in [
        (DerelictKind::Wreck, 1.5, 0.3),
        (DerelictKind::Satellite, 0.45, 1.2),
    ] {
        let mut hatches: Vec<Stowage> = Vec::new();
        while hatches.len() < 8000 {
            let bundle =
                derelict_bundle(&mut rng, &config, &modules, kind.clone(), Vec2::ZERO, 0.0);
            let derelict = world.spawn(bundle).id();
            hatches.extend(&world.get::<DerelictLoot>(derelict).unwrap().0);
            world.despawn(derelict);
        }
        let each = |material| {
            let units = hatches
                .iter()
                .map(|hatch| hatch.materials.units_of(material));
            units.sum::<u32>() as f32 / hatches.len() as f32
        };
        let (scrap, electronics) = (each(MaterialKind::Scrap), each(MaterialKind::Electronics));
        assert!((scrap - scrap_each).abs() < 0.08, "{kind:?}: {scrap}");
        assert!(
            (electronics - electronics_each).abs() < 0.08,
            "{kind:?}: {electronics}"
        );
        assert_eq!(each(MaterialKind::DroneCore), 0.0, "of machines only");

        let (with, without): (Vec<Stowage>, Vec<Stowage>) = hatches
            .iter()
            .partition(|hatch| !hatch.materials.is_empty());
        let kits = |hatches: &[Stowage]| {
            let kit = Loot::Item(ItemKind::RepairKit);
            let kits = hatches.iter().filter(|hatch| hatch.loot == kit).count();
            kits as f32 / hatches.len() as f32
        };
        let (with, without) = (kits(&with), kits(&without));
        assert!(
            (with - without).abs() < 0.03,
            "{kind:?}: {with} and {without}"
        );
    }
}

/// Each material in a hatch is taken on its own, as much as fits, and so is the loot.
#[test]
fn a_ship_takes_materials_and_loot_from_a_hatch_one_by_one() {
    use kyper_sim::salvage::{DerelictLoot, Loot};
    let mut app = empty_app();
    let kit = Loot::Item(ItemKind::RepairKit);
    let at = Vec2::new(0.0, 12.0);
    let satellite = spawn_test_derelict(&mut app, DerelictKind::Satellite, at, kit);
    let mut materials = Materials::of(MaterialKind::Scrap, 5);
    materials.add(Materials::of(MaterialKind::Electronics, 2));
    app.world_mut()
        .get_mut::<DerelictLoot>(satellite)
        .unwrap()
        .0[0]
        .materials = materials;
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let config = app.world().resource::<HoldConfig>().clone();
    let room = 3 * config.scrap_grams + config.electronics_grams;
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    let filled = (hold.capacity_grams() - room).div_ceil(config.substance_grams);
    hold.set_substances(brack(filled));
    hold_beam(&mut app, ship, Vec2::Y, true);
    let ticks = app.world().resource::<SalvageConfig>().satellite_ticks;
    run_until(&mut app, ticks + 8, |app| {
        spot_state(app, satellite) == SpotState::Open
    });

    let stowage = |app: &App| {
        let contents = app
            .world()
            .get::<kyper_sim::salvage::HatchContents>(satellite);
        contents.unwrap().of(0)
    };
    assert_eq!(
        stowage(&app),
        Stowage {
            loot: kit,
            materials
        }
    );
    let take = |part| InventoryAction::TakeFromHatch {
        derelict: satellite,
        spot: 0,
        part,
    };
    let held = |app: &App| app.world().get::<Hold>(ship).unwrap().materials();
    press_inventory(
        &mut app,
        ship,
        take(HatchPart::Material(MaterialKind::DroneCore)),
    );
    assert_eq!(
        stowage(&app),
        Stowage {
            loot: kit,
            materials
        },
        "there is none"
    );
    press_inventory(
        &mut app,
        ship,
        take(HatchPart::Material(MaterialKind::Scrap)),
    );
    assert_eq!(
        held(&app),
        Materials::of(MaterialKind::Scrap, 3),
        "as many as fit"
    );
    assert_eq!(stowage(&app).materials.units_of(MaterialKind::Scrap), 2);
    press_inventory(&mut app, ship, take(HatchPart::Loot));
    assert_eq!(stowage(&app).loot, kit, "no room for it");

    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    hold.set_substances(Substances::NONE);
    for part in [
        HatchPart::Loot,
        HatchPart::Material(MaterialKind::Scrap),
        HatchPart::Material(MaterialKind::Electronics),
    ] {
        press_inventory(&mut app, ship, take(part));
    }
    assert_eq!(held(&app), materials);
    assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 1);
    assert_eq!(stowage(&app), Stowage::EMPTY);
}

/// Thrown out, materials float one by one, and go back in on a press.
#[test]
fn materials_are_thrown_out_and_taken_like_items() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let scrap = Thing::Material(MaterialKind::Scrap);
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    assert_eq!(hold.add_up_to(scrap, 3, &HoldConfig::default()), 3);
    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: scrap,
            count: 2,
        },
    );
    let held = |app: &App| {
        app.world()
            .get::<Hold>(ship)
            .unwrap()
            .gear()
            .count_of(scrap)
    };
    assert_eq!(held(&app), 1);
    assert_eq!(
        pickups(&mut app),
        [(); 2].map(|_| Pickup::Material(MaterialKind::Scrap))
    );
    let mut loose = app.world_mut().query_filtered::<Entity, With<Pickup>>();
    let gap = |pickup: &Entity| pos(&app, *pickup).distance(pos(&app, ship));
    let nearest = loose
        .iter(app.world())
        .min_by(|a, b| gap(a).total_cmp(&gap(b)))
        .unwrap();
    beam_pickup(&mut app, ship, nearest);
    press_inventory(&mut app, ship, InventoryAction::Take(nearest));
    assert_eq!(held(&app), 2);
    assert_eq!(pickups(&mut app).len(), 1);
}

/// Seekers, sentries, grapplers, nests and Guard scouts leave a drone core where they are
/// destroyed, near enough to find.
#[test]
fn destroyed_machines_leave_a_drone_core() {
    let at = Vec2::new(0.0, 30.0);
    let machines: [(&str, SpawnAt); 5] = [
        ("seeker", spawn_test_seeker),
        ("sentry", |app, at| {
            let rock = spawn_test_asteroid(app, at, 3.0);
            spawn_test_sentry(app, rock, Vec2::NEG_Y)
        }),
        ("grappler", spawn_test_grappler),
        ("nest", |app, at| spawn_test_nest(app, at).0),
        ("scout", spawn_test_scout),
    ];
    for (machine, spawn) in machines {
        let mut app = empty_app();
        let target = spawn(&mut app, at);
        app.update();
        let from = pos(&app, target);
        let velocity = app.world().get::<avian2d::prelude::LinearVelocity>(target);
        let speed = velocity.map_or(0.0, |velocity| velocity.length());
        hit(&mut app, target, 1000.0);
        app.update();
        let cores = |app: &mut App| {
            let mut loose = app.world_mut().query::<(Entity, &Pickup)>();
            let cores = loose
                .iter(app.world())
                .filter(|(_, pickup)| **pickup == Pickup::Material(MaterialKind::DroneCore))
                .map(|(entity, _)| entity);
            cores.collect::<Vec<_>>()
        };
        let left = cores(&mut app);
        assert_eq!(left.len(), 1, "{machine}");
        // Hit again, as a sentry's wreck can be.
        if app.world().get_entity(target).is_ok() {
            hit(&mut app, target, 1000.0);
        }
        run_ticks(&mut app, 128);
        assert_eq!(cores(&mut app), left, "{machine}");
        // It drifts on as the machine did, but no blast throws it.
        let strayed = pos(&app, left[0]).distance(from);
        let drift = 2.0 * speed;
        assert!(
            strayed < 5.0 + drift,
            "the {machine}'s core is {strayed} m off"
        );
    }
}

/// Neither a seeker that goes off at something nor a scavenger's drone leaves one.
#[test]
fn other_ends_leave_no_drone_core() {
    let mut app = empty_app();
    spawn_test_ship(&mut app, Vec2::ZERO);
    spawn_test_asteroid(&mut app, Vec2::new(4.0, 0.0), 1.5);
    let seeker = spawn_test_seeker(&mut app, Vec2::new(7.5, 0.0));
    let (_, drone) = spawn_test_nest(&mut app, Vec2::new(0.0, 60.0));
    app.update();
    hit(&mut app, drone, 1000.0);
    run_until(&mut app, 128, |app| app.world().get_entity(seeker).is_err());
    assert!(app.world().get_entity(seeker).is_err(), "it went off");
    assert!(app.world().get_entity(drone).is_err(), "shot down");
    app.update();
    let core = Pickup::Material(MaterialKind::DroneCore);
    assert!(!pickups(&mut app).contains(&core));
}
