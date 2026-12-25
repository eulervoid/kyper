//! Loadouts and hauls.

use std::time::Duration;

use bevy::prelude::*;
use bevy::time::TimeUpdateStrategy;
use kyper_sim::fitting::{Bow, Core, Engine, Jets};
use kyper_sim::prelude::*;

use crate::common::*;

/// A ram bow, a frame with one engine and strong stern jets of the player's own; the rest is the
/// free ship's, its cannon too.
fn mixed_loadout() -> Loadout {
    let whole = ConditionPercent::WHOLE;
    Loadout {
        fitting: LoadoutFitting::new(OwnParts {
            bow: Some(Bow::Ram),
            fore: vec![OwnSegment::Frame {
                left: Some(OwnPart {
                    kind: Engine::Small,
                    condition: whole,
                }),
                right: None,
            }],
            stern_jets: Some(OwnPart {
                kind: Jets::Strong,
                condition: whole,
            }),
            ..default()
        })
        .unwrap(),
        ..default()
    }
}

#[test]
fn a_ship_takes_in_its_loadout_and_others_fly_the_free_one() {
    let mut app = empty_app();
    let ship = spawn_outfitted_ship(&mut app, Vec2::ZERO);
    let other = spawn_test_ship(&mut app, Vec2::new(10.0, 0.0));
    app.update();
    assert_eq!(
        app.world().get::<Weapons>(ship).unwrap().active().kind(),
        WeaponKind::GrenadeLauncher
    );
    assert_eq!(
        app.world()
            .get::<Hold>(ship)
            .unwrap()
            .count(ItemKind::ShieldCharge),
        1
    );
    assert_eq!(app.world().get::<Loadout>(ship), Some(&test_loadout()));
    // Built from the loadout's fitting: the light one has no cargo pod.
    assert_eq!(
        app.world().get::<Fitting>(ship),
        Some(&StockFitting::Light.fitting())
    );
    let hold = |ship| substance_capacity(&app, ship);
    assert!(hold(ship) < hold(other), "{} {}", hold(ship), hold(other));
    assert!(
        is_free(&app, other),
        "a ship not listed flies the free loadout"
    );
    assert_eq!(app.world().get::<Fitting>(other), Some(&Fitting::default()));
}

#[test]
fn an_extracted_ship_brings_its_loadout_out_and_comes_back_free() {
    let mut app = small_arena_app();
    let ship = spawn_outfitted_ship(&mut app, Vec2::new(0.0, -12.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(7));
    start_docking(&mut app, ship, transport);
    run_until(&mut app, 64 * 15, |app| {
        app.world().get::<ShipInactive>(ship).is_some()
    });
    assert_eq!(
        app.world().get::<ShipInactive>(ship),
        Some(&ShipInactive::Aboard)
    );
    hand_to_pilot(&mut app, ship);
    run_until(&mut app, 64 * 25, |app| {
        app.world().get_entity(transport).is_err()
    });
    assert!(matches!(
        app.world().get::<ShipInactive>(ship),
        Some(ShipInactive::Extracted { banked, .. }) if banked.units() == 7
    ));
    let haul_parts = app
        .world()
        .get::<Haul>(ship)
        .unwrap()
        .extracted_parts
        .clone();
    assert_eq!(
        app.world().get::<Haul>(ship),
        Some(&Haul {
            extracted: Gear {
                substances: brack(7),
                ..test_loadout().gear()
            },
            extracted_parts: haul_parts,
        })
    );
    assert!(is_free(&app, ship), "it left everything in the haul");
    assert_eq!(taken_in(&app, ship), test_loadout().gear());

    run_until_next_run(&mut app, ship);
    assert!(is_free(&app, ship), "it comes back with the free loadout");
    app.update();
    assert_eq!(
        app.world().get::<Fitting>(ship),
        Some(&Fitting::default()),
        "and the free fitting: its own modules went into the haul"
    );

    // Its next run takes nothing in and, lost, takes nothing away.
    destroy_ship(&mut app, ship);
    assert_eq!(taken_in(&app, ship), test_loadout().gear());
    let extracted = &app.world().get::<Haul>(ship).unwrap().extracted;
    assert_eq!(extracted.substances, brack(7));
    assert_eq!(extracted.count(ItemKind::ShieldCharge), 1);
}

#[test]
fn a_destroyed_ship_loses_its_loadout() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_outfitted_ship(&mut app, Vec2::ZERO);
    hand_to_pilot(&mut app, ship);
    destroy_ship(&mut app, ship);
    assert_eq!(app.world().get::<Haul>(ship), Some(&Haul::default()));
    assert_eq!(taken_in(&app, ship), test_loadout().gear());
    assert!(is_free(&app, ship));
    let mut dropped = app.world_mut().query::<&Pickup>();
    let mut dropped: Vec<Pickup> = dropped.iter(app.world()).cloned().collect();
    dropped.sort_by_key(|pickup| format!("{pickup:?}"));
    assert_eq!(
        dropped,
        [
            Pickup::Item(ItemKind::ShieldCharge),
            Pickup::Module(Module::Bow(Bow::Basic)),
            Pickup::Module(Module::Core(Core::Basic)),
            Pickup::Module(Module::Engine(Engine::Large)),
            Pickup::Module(Module::Jets(Jets::Basic)),
            Pickup::Module(Module::Jets(Jets::Basic)),
            Pickup::Module(Module::Stern),
            Pickup::Weapon(WeaponKind::GrenadeLauncher)
        ],
        "what it carried and its own modules drop for others to find"
    );

    // A pilot's next run is with the free loadout, which costs nothing to lose.
    run_until_next_run(&mut app, ship);
    destroy_ship(&mut app, ship);
    assert_eq!(
        taken_in(&app, ship),
        test_loadout().gear(),
        "taken in once, for the first run"
    );
}

/// The modules in `gear`, sorted.
fn sorted_modules(gear: &Gear) -> Vec<Module> {
    let mut modules = gear.modules.clone();
    modules.sort();
    modules
}

/// Destroyed, abandoned, stranded or extracted: only the player's own parts are lost, dropped,
/// salvaged or banked, whatever became of the free ones, and the next run is on the free ship.
#[test]
fn free_parts_leave_a_match_by_no_way() {
    let own = sorted_modules(&mixed_loadout().gear());
    assert_eq!(own.len(), 4);

    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_ship_with(&mut app, Vec2::ZERO, mixed_loadout());
    app.update();
    assert_eq!(
        app.world().get::<Fitting>(ship),
        Some(&mixed_loadout().fitting.fitting())
    );
    assert_eq!(sorted_modules(&taken_in(&app, ship)), own);
    hand_to_pilot(&mut app, ship);
    destroy_ship(&mut app, ship);
    let mut dropped = Gear::default();
    for pickup in pickups(&mut app) {
        let Pickup::Module(module) = pickup else {
            panic!("{pickup:?} dropped");
        };
        dropped.modules.push(module);
    }
    assert_eq!(sorted_modules(&dropped), own, "destroyed");
    assert_eq!(app.world().get::<Haul>(ship), Some(&Haul::default()));
    run_until_next_run(&mut app, ship);
    app.update();
    assert!(is_free(&app, ship));
    assert_eq!(app.world().get::<Fitting>(ship), Some(&Fitting::default()));
    destroy_ship(&mut app, ship);
    assert_eq!(pickups(&mut app).len(), own.len(), "nothing more");

    let mut app = empty_app();
    let ship = spawn_ship_with(&mut app, Vec2::ZERO, mixed_loadout());
    app.update();
    app.world_mut()
        .trigger(kyper_sim::salvage::AbandonShip { entity: ship });
    app.world_mut().flush();
    let mut loot = app.world_mut().query::<&kyper_sim::salvage::DerelictLoot>();
    let mut left = Gear::default();
    for stowage in &loot.single(app.world()).unwrap().0 {
        let kyper_sim::salvage::Loot::Module(module) = stowage.loot else {
            panic!("{stowage:?} left aboard");
        };
        left.modules.push(module);
    }
    assert_eq!(sorted_modules(&left), own, "abandoned");

    let mut app = empty_app();
    end_match_in_ticks(&mut app, 4);
    spawn_ship_with(&mut app, Vec2::ZERO, mixed_loadout());
    run_until(&mut app, 16, |app| match_state(app) == MatchState::Idle);
    let results = app.world().resource::<MatchResults>();
    let result = results.ships.iter().find(|ship| ship.name == "P1").unwrap();
    assert_eq!(result.fate, ShipFate::Stranded);
    assert_eq!(sorted_modules(&result.taken_in), own);
    assert_eq!(result.haul, Haul::default());

    let mut app = small_arena_app();
    let ship = spawn_ship_with(&mut app, Vec2::new(4.0, -14.0), mixed_loadout());
    app.update();
    // The free ship's engine, pod and bow jets among them.
    damage_parts(&mut app, ship, 0.5, |_| true);
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    start_docking(&mut app, ship, transport);
    run_until(&mut app, 64 * 40, |app| {
        app.world().get_entity(transport).is_err()
    });
    let haul = app.world().get::<Haul>(ship).unwrap();
    assert_eq!(
        sorted_modules(&haul.extracted),
        [Module::Bow(Bow::Ram), Module::Frame]
    );
    let engine = Module::Engine(Engine::Small);
    let jets = Module::Jets(Jets::Strong);
    let mut parts = haul.extracted.damaged_parts.clone();
    parts.sort();
    assert_eq!(parts, [damaged_part(engine, 50), damaged_part(jets, 50)]);
    assert!(haul.extracted.weapons.is_empty());
    let listed = haul.extracted_parts.iter().map(|part| part.module);
    assert_eq!(listed.collect::<Vec<_>>(), [engine, jets]);
    assert!(is_free(&app, ship));
}

/// Anyone has the free loadout for nothing, so it isn't loot: neither the free fitting's
/// modules nor its cannon drop, or are lost.
#[test]
fn the_free_loadout_drops_nothing() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    destroy_ship(&mut app, ship);
    assert_eq!(pickups(&mut app), []);
    assert_eq!(app.world().get::<Haul>(ship), Some(&Haul::default()));
    assert!(taken_in(&app, ship).is_empty());
}

/// Of two cannons aboard the free ship one is the ship's own; the found one is real.
#[test]
fn a_cannon_found_with_the_free_ship_drops() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_spare(&mut app, ship, WeaponKind::Cannon);
    destroy_ship(&mut app, ship);
    assert_eq!(pickups(&mut app), [Pickup::Weapon(WeaponKind::Cannon)]);
    assert!(taken_in(&app, ship).is_empty());
}

/// What the free ship at (0, -12) banks when it leaves on a transport with `spares`.
fn weapons_extracted_with(spares: &[WeaponKind]) -> Vec<WeaponKind> {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -12.0));
    app.update();
    for &kind in spares {
        give_spare(&mut app, ship, kind);
    }
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::Y * 0.5,
        },
        ..default()
    });
    run_until(&mut app, 64 * 25, |app| {
        app.world().get_entity(transport).is_err()
    });
    assert!(matches!(
        app.world().get::<ShipInactive>(ship),
        Some(ShipInactive::Extracted { .. })
    ));
    assert!(is_free(&app, ship));
    app.world()
        .get::<Haul>(ship)
        .unwrap()
        .extracted
        .weapons
        .clone()
}

#[test]
fn extracting_banks_found_cannons_but_not_the_free_one() {
    assert_eq!(weapons_extracted_with(&[]), []);
    assert_eq!(
        weapons_extracted_with(&[WeaponKind::Cannon]),
        [WeaponKind::Cannon]
    );
}

/// Thrown out, the free ship's cannon is gone, or a friend could sell it; a found one is a
/// pickup.
#[test]
fn the_free_cannon_cannot_be_handed_on() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_spare(&mut app, ship, WeaponKind::ChargeCannon);
    give_spare(&mut app, ship, WeaponKind::Cannon);
    press_inventory(
        &mut app,
        ship,
        InventoryAction::Equip(WeaponKind::ChargeCannon),
    );
    let throw_out = InventoryAction::Drop {
        thing: Thing::Weapon(WeaponKind::Cannon),
        count: 1,
    };
    press_inventory(&mut app, ship, throw_out);
    assert_eq!(pickups(&mut app), [Pickup::Weapon(WeaponKind::Cannon)]);
    press_inventory(&mut app, ship, throw_out);
    assert!(spare_weapons(&app, ship).is_empty());
    assert_eq!(
        pickups(&mut app).len(),
        1,
        "the last one was the ship's own"
    );
}

/// An AI ship that starts with another weapon carries a cannon to fall back on, still has
/// room to mine into with a mining rig aboard, and a kill drops both weapons, the rig and its
/// own modules.
#[test]
fn an_ai_ship_starts_with_gear_of_its_own_and_drops_it() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, SimPlugin::default()))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / kyper_sim::TICK_HZ,
        )))
        .insert_resource(MatchSettings {
            ai_count: 1,
            seed: Some(1),
            ..default()
        })
        .insert_resource(AiConfig {
            starting_gear: StartingGearOdds {
                weapons: vec![(1.0, WeaponKind::ChargeCannon)],
                shapes: vec![(1.0, StockFitting::Light)],
                bows: vec![(1.0, Bow::Ram)],
                mining_rig_chance: 1.0,
                prospector_chance: 1.0,
                ..default()
            },
            ..default()
        });
    spare_what_is_aboard(&mut app);
    app.finish();
    app.cleanup();
    run_on_one_thread(&mut app);
    start_match(&mut app);
    app.update();
    app.update();
    let ship = app
        .world_mut()
        .query_filtered::<Entity, With<AiPilot>>()
        .single(app.world())
        .unwrap();
    assert_eq!(active_weapon(&app, ship), WeaponKind::ChargeCannon);
    assert_eq!(spare_weapons(&app, ship), [WeaponKind::Cannon]);
    let loadout = app.world().get::<Loadout>(ship).unwrap().clone();
    assert_eq!(loadout.own_weapon, Some(WeaponKind::ChargeCannon));
    let fitting = app.world().get::<Fitting>(ship).unwrap().clone();
    assert_eq!(fitting.spine().bow, Bow::Ram);
    assert_eq!(fitting.spine().segment_count(), 0, "the light shape");
    assert_eq!(loadout.fitting, LoadoutFitting::whole(&fitting));
    assert_eq!(
        loadout.carried.items,
        [ItemKind::MiningRig, ItemKind::Prospector]
    );
    assert_eq!(item_count(&app, ship, ItemKind::MiningRig), 1);
    assert_eq!(item_count(&app, ship, ItemKind::Prospector), 1);
    assert_eq!(taken_in(&app, ship), loadout.gear());
    // The spare goes into the hold the fitting sized, not one without room.
    let hold_config = app.world().resource::<HoldConfig>().clone();
    let hold = app.world().get::<Hold>(ship).unwrap();
    assert!(hold.room_for_substances(&hold_config) > 0);
    assert!(hold.fill(&hold_config) < app.world().resource::<AiConfig>().evacuate_fill);

    destroy_ship(&mut app, ship);
    let mut dropped_weapons = Vec::new();
    let mut dropped_modules = Vec::new();
    let mut dropped_items = Vec::new();
    for pickup in app.world_mut().query::<&Pickup>().iter(app.world()) {
        match pickup {
            Pickup::Weapon(kind) => dropped_weapons.push(*kind),
            Pickup::Module(module) => dropped_modules.push(*module),
            Pickup::Item(kind) => dropped_items.push(*kind),
            Pickup::DamagedPart(part) => panic!("{part:?} of an unhurt ship"),
            Pickup::Valuable(kind) => panic!("{kind:?} of a ship without any"),
            Pickup::Material(kind) => panic!("{kind:?} of a ship without any"),
            Pickup::Substances { .. } => {}
        }
    }
    dropped_weapons.sort();
    assert_eq!(
        dropped_weapons,
        [WeaponKind::Cannon, WeaponKind::ChargeCannon]
    );
    dropped_items.sort_by_key(|kind| *kind as usize);
    let mut carried_items = loadout.carried.items.clone();
    carried_items.sort_by_key(|kind| *kind as usize);
    assert_eq!(dropped_items, carried_items);
    let mut own_modules = fitting.spine().modules();
    own_modules.sort();
    dropped_modules.sort();
    assert_eq!(dropped_modules, own_modules);
    assert!(dropped_modules.contains(&Module::Bow(Bow::Ram)));
}

/// A ship named `P1` that takes in [`test_loadout`] and found a cargo pod.
fn spawn_outfitted_ship_with_found_pod(app: &mut App, position: Vec2) -> Entity {
    let ship = spawn_outfitted_ship(app, position);
    let hold_config = app.world().resource::<HoldConfig>().clone();
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    assert!(hold.add(Thing::Module(Module::CargoPod), &hold_config));
    ship
}

#[test]
fn an_extracted_ship_brings_out_the_modules_it_found() {
    let mut app = small_arena_app();
    let ship = spawn_outfitted_ship_with_found_pod(&mut app, Vec2::new(0.0, -12.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    start_docking(&mut app, ship, transport);
    run_until(&mut app, 64 * 25, |app| {
        app.world().get_entity(transport).is_err()
    });
    let haul = app.world().get::<Haul>(ship).unwrap();
    assert_eq!(haul.extracted.module_count(Module::CargoPod), 1, "the pod");
    let mut own = test_loadout().gear();
    own.modules.push(Module::CargoPod);
    assert_eq!(
        haul.extracted.modules.len(),
        own.modules.len(),
        "and its own modules"
    );
    assert_eq!(taken_in(&app, ship), test_loadout().gear());
    assert!(app.world().get::<Hold>(ship).unwrap().modules().is_empty());
}

#[test]
fn a_destroyed_ship_drops_the_modules_it_found_for_others() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_outfitted_ship_with_found_pod(&mut app, Vec2::ZERO);
    destroy_ship(&mut app, ship);
    assert_eq!(
        taken_in(&app, ship),
        test_loadout().gear(),
        "the pod was never the player's, so it is no loss"
    );
    let pods: Vec<Entity> = app
        .world_mut()
        .query::<(Entity, &Pickup)>()
        .iter(app.world())
        .filter(|(_, pickup)| **pickup == Pickup::Module(Module::CargoPod))
        .map(|(entity, _)| entity)
        .collect();
    let [pod] = pods[..] else {
        panic!("one pod dropped: {pods:?}")
    };

    // A rival flies up to it and takes it.
    let rival = spawn_test_ship(&mut app, Vec2::new(30.0, 0.0));
    app.update();
    let at = pos(&app, pod);
    app.world_mut()
        .entity_mut(rival)
        .insert(avian2d::prelude::Position(at + at.normalize() * 3.0));
    beam_pickup(&mut app, rival, pod);
    press_inventory(&mut app, rival, InventoryAction::Take(pod));
    assert!(app.world().get_entity(pod).is_err());
    assert!(
        app.world()
            .get::<Hold>(rival)
            .unwrap()
            .modules()
            .contains(&Module::CargoPod)
    );
}

/// Substances out of the stash go into the hold like anything else, and are lost like it: they
/// float loose in a canister.
#[test]
fn substances_taken_in_are_in_the_hold_and_lost_with_the_ship() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let mut loadout = test_loadout();
    loadout.carried.substances = brack(20);
    app.world_mut()
        .resource_mut::<MatchSettings>()
        .loadouts
        .insert("P1".into(), loadout.clone());
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.world_mut().entity_mut(ship).insert(Name::new("P1"));
    app.update();
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances(),
        brack(20)
    );

    destroy_ship(&mut app, ship);
    let haul = app.world().get::<Haul>(ship).unwrap();
    assert_eq!(taken_in(&app, ship).substances, brack(20));
    assert!(haul.extracted.is_empty());
    let loose: Vec<Substances> = canisters(&mut app)
        .into_iter()
        .map(|(_, canister)| canister.substances)
        .collect();
    assert_eq!(loose, [brack(20)]);
}

#[test]
fn the_results_say_what_a_stranded_ship_took_in_and_that_nothing_came_out() {
    let mut app = empty_app();
    end_match_in_ticks(&mut app, 4);
    spawn_outfitted_ship(&mut app, Vec2::ZERO);
    run_until(&mut app, 16, |app| match_state(app) == MatchState::Idle);
    let results = app.world().resource::<MatchResults>();
    let result = results.ships.iter().find(|ship| ship.name == "P1").unwrap();
    assert_eq!(result.fate, ShipFate::Stranded);
    assert_eq!(result.taken_in, test_loadout().gear());
    assert_eq!(result.haul, Haul::default());
}
