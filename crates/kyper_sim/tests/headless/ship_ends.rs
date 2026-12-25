//! How ships end: in an explosion or as a derelict.

use bevy::prelude::*;
use kyper_sim::fitting::{Bow, Core, Jets};
use kyper_sim::prelude::*;

use crate::common::*;

/// Leaves `ship` without a shield and so weak that any hit destroys it.
fn weaken(app: &mut App, ship: Entity) {
    let mut entity = app.world_mut().entity_mut(ship);
    entity.get_mut::<Shield>().unwrap().charge = 0.0;
    entity.get_mut::<Health>().unwrap().current = 0.05;
    entity
        .get_mut::<PartConditions>()
        .unwrap()
        .set_shares(&[0.0; 16]);
}

/// How a ship ends that `attack` brings down, 20 m ahead of the attacker at the origin.
fn end_by(attack: impl FnOnce(&mut App, Entity, Entity)) -> ShipEnd {
    let mut app = empty_app();
    let attacker = spawn_test_ship(&mut app, Vec2::ZERO);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 20.0));
    app.update();
    weaken(&mut app, target);
    attack(&mut app, attacker, target);
    run_until(&mut app, 64 * 4, |app| ship_end(app, target).is_some());
    let end = ship_end(&app, target).expect("destroyed");
    let derelicts = match end {
        ShipEnd::Explosion => 0,
        ShipEnd::Derelict => 1,
    };
    assert_eq!(count::<Derelict>(&mut app), derelicts);
    end
}

/// Fires `kind` at what is ahead, its trigger held for `ticks`.
fn fire_ahead(app: &mut App, ship: Entity, kind: WeaponKind, ticks: u32) {
    fit_weapon(app, ship, kind);
    for fire in [true, false] {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            aim: Vec2::Y,
            fire,
            ..default()
        });
        if fire {
            run_ticks(app, ticks);
        }
    }
}

/// Bolts, weak charges and the mining laser leave a derelict; blasts and hard hits blow the
/// ship up.
#[test]
fn what_brings_a_ship_down_decides_how_it_ends() {
    use WeaponKind::{Cannon, ChargeCannon, GrenadeLauncher, MiningLaser};
    for (weapon, held_ticks, end) in [
        (Cannon, 2, ShipEnd::Derelict),
        (MiningLaser, 20, ShipEnd::Derelict),
        (ChargeCannon, 30, ShipEnd::Derelict),
        (ChargeCannon, 96, ShipEnd::Explosion),
        (GrenadeLauncher, 2, ShipEnd::Explosion),
    ] {
        let by_weapon = end_by(|app, ship, _| fire_ahead(app, ship, weapon, held_ticks));
        assert_eq!(by_weapon, end, "{weapon:?} held for {held_ticks} ticks");
    }
    let by_rocket = end_by(|app, ship, _| {
        give_items(app, ship, ItemKind::Rocket, 1);
        launch_item(app, ship, ItemKind::Rocket, Vec2::Y);
    });
    assert_eq!(by_rocket, ShipEnd::Explosion);
    let by_mine = end_by(|app, _, target| {
        let mine = spawn_test_mine(app, pos(app, target) + Vec2::X * 4.0);
        app.update();
        hit(app, mine, 1000.0);
    });
    assert_eq!(by_mine, ShipEnd::Explosion);
    for (speed, end) in [(11.0, ShipEnd::Derelict), (30.0, ShipEnd::Explosion)] {
        let by_rock = end_by(|app, _, target| {
            let rock = spawn_test_asteroid(app, pos(app, target) + Vec2::Y * 6.0, 2.0);
            app.update();
            set_velocity(app, rock, Vec2::NEG_Y * speed);
        });
        assert_eq!(by_rock, end, "a rock at {speed} m/s");
    }
}

/// Four rockets and mines aboard go off with a single bolt.
#[test]
fn a_ship_full_of_rockets_and_mines_blows_up_from_a_bolt() {
    for (each, end) in [(1, ShipEnd::Derelict), (2, ShipEnd::Explosion)] {
        let by_bolt = end_by(|app, ship, target| {
            give_items(app, target, ItemKind::Rocket, each);
            give_items(app, target, ItemKind::Mine, each);
            fire_ahead(app, ship, WeaponKind::Cannon, 2);
        });
        assert_eq!(by_bolt, end, "{each} of each");
    }
}

/// A derelict drifts on as the ship did and holds everything it carried, once: nothing lies
/// about besides the canisters off its mounts, and nothing is left on the ship.
#[test]
fn a_ship_left_a_derelict_keeps_everything_and_drifts_on() {
    use avian2d::prelude::{AngularVelocity, LinearVelocity};
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    // The light fitting has no mounts for canisters.
    let loadout = Loadout {
        fitting: LoadoutFitting::whole(&StockFitting::Medium.fitting()),
        ..test_loadout()
    };
    let ship = spawn_ship_with(&mut app, Vec2::ZERO, loadout);
    let jets = damaged_part(Module::Jets(Jets::Basic), 50);
    damage_parts(&mut app, ship, 0.5, is_jets);
    damage_parts(&mut app, ship, 1.0, is_engine);
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    hold.set_substances(brack(12));
    let relic = Thing::Valuable(Valuable::Relic);
    assert!(hold.add(relic, &HoldConfig::default()));
    mount_canister(&mut app, ship, 0, 10);
    let velocity = Vec2::new(6.0, 2.0);
    app.world_mut()
        .entity_mut(ship)
        .insert((LinearVelocity(velocity), AngularVelocity(0.5)));
    let conditions = app.world().get::<PartConditions>(ship).unwrap().clone();
    let flown = app.world().get::<Fitting>(ship).unwrap().clone();
    bring_down(&mut app, ship);

    let (kind, drift, spin, kept, brought_down) = app
        .world_mut()
        .query::<(
            &Derelict,
            &LinearVelocity,
            &AngularVelocity,
            &PartConditions,
            &BroughtDown,
        )>()
        .single(app.world())
        .map(|(derelict, drift, spin, conditions, brought_down)| {
            (
                derelict.kind.clone(),
                drift.0,
                spin.0,
                conditions.clone(),
                *brought_down,
            )
        })
        .unwrap();
    assert_eq!(kind, DerelictKind::Ship(flown));
    assert!(drift.distance(velocity) < 0.1, "{drift}");
    assert!((spin - 0.5).abs() < 0.05, "{spin}");
    assert_eq!(kept, conditions);
    assert_eq!(brought_down.at_tick, tick(&app));

    let module = |module| Loot::Module(module);
    assert_eq!(
        sealed_loot(&mut app),
        [
            Loot::Substances {
                kind: SubstanceKind::Brack,
                units: 12
            },
            Loot::Item(ItemKind::ShieldCharge),
            Loot::Weapon(WeaponKind::GrenadeLauncher),
            module(Module::Bow(Bow::Basic)),
            module(Module::Core(Core::Basic)),
            module(Module::CargoPod),
            module(Module::Stern),
            Loot::DamagedPart(jets),
            Loot::DamagedPart(jets),
            Loot::Valuable(Valuable::Relic),
        ]
    );
    assert_eq!(pickups(&mut app), []);
    let loose: Vec<Substances> = canisters(&mut app)
        .into_iter()
        .map(|(_, canister)| canister.substances)
        .collect();
    assert_eq!(loose, [brack(10)], "off its mount");
    assert!(app.world().get::<Hold>(ship).unwrap().gear().is_empty());
    assert!(is_free(&app, ship));

    // A pilot comes back without them, and the derelict stays.
    hand_to_pilot(&mut app, ship);
    let starts_at = tick(&app) + 64;
    app.world_mut()
        .get_mut::<AiPilot>(ship)
        .unwrap()
        .next_run_tick = Some(starts_at);
    run_until_next_run(&mut app, ship);
    assert_eq!(count::<Derelict>(&mut app), 1);
}

/// A hold full of small things has more of them than the ship has places for hatches: each has
/// one all the same.
#[test]
fn a_derelict_ship_has_a_hatch_for_everything_aboard() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::Flare, 40);
    bring_down(&mut app, ship);
    assert_eq!(sealed_loot(&mut app).len(), 40);
    let mut derelicts = app.world_mut().query::<&Derelict>();
    assert_eq!(derelicts.single(app.world()).unwrap().spots.len(), 40);
}

/// Its scrap and electronics lie beside what it carried; the materials it carried have a hatch
/// for each kind. One that carried nothing has nothing to salvage.
#[test]
fn a_derelict_ship_has_materials_of_its_own_beside_its_cargo() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::Flare, 60);
    let core = Thing::Material(MaterialKind::DroneCore);
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    assert_eq!(hold.add_up_to(core, 4, &HoldConfig::default()), 4);
    bring_down(&mut app, ship);
    let hatches = sealed_stowage(&mut app);
    assert_eq!(hatches.len(), 61);
    let carried = hatches[60];
    assert_eq!(carried.loot, Loot::Nothing);
    assert_eq!(carried.materials.units_of(MaterialKind::DroneCore), 4);
    let own: u32 = hatches[..60]
        .iter()
        .map(|hatch| {
            assert_eq!(hatch.loot, Loot::Item(ItemKind::Flare));
            hatch.materials.units_of(MaterialKind::Scrap)
        })
        .sum();
    assert!((12..=45).contains(&own), "about 27 scrap: {own}");

    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    bring_down(&mut app, ship);
    assert_eq!(sealed_stowage(&mut app), []);
}

/// Of what an exploding ship carried some flies off and the rest is gone; nothing is made up,
/// and the free ship's parts don't drop.
#[test]
fn an_explosion_leaves_a_share_of_what_was_aboard() {
    let mut app = empty_app();
    let (mut flares, mut units, mut modules) = (0, 0, 0);
    for _ in 0..10 {
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        app.update();
        give_items(&mut app, ship, ItemKind::Flare, 20);
        let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
        hold.set_substances(brack(50));
        destroy_ship(&mut app, ship);
        assert_eq!(ship_end(&app, ship), Some(ShipEnd::Explosion));
        assert!(app.world().get::<Hold>(ship).unwrap().gear().is_empty());
        for pickup in pickups(&mut app) {
            match pickup {
                Pickup::Item(ItemKind::Flare) => flares += 1,
                Pickup::Module(_) => modules += 1,
                other => panic!("{other:?} was not aboard"),
            }
        }
        units += canisters(&mut app)
            .iter()
            .map(|(_, canister)| canister.substances.units())
            .sum::<u32>();
        let loose: Vec<Entity> = app
            .world_mut()
            .query_filtered::<Entity, Or<(With<Pickup>, With<Canister>, With<Ship>)>>()
            .iter(app.world())
            .collect();
        for entity in loose {
            app.world_mut().despawn(entity);
        }
    }
    assert_eq!(count::<Derelict>(&mut app), 0);
    assert_eq!(modules, 0);
    assert_eq!(units, 10 * 20, "40 % of the substances each time");
    assert!((55..=105).contains(&flares), "about 80 of 200: {flares}");
}

/// A Guard ship ends by the same rule: brought down with bolts it leaves its own hull, with what
/// it would have dropped inside.
#[test]
fn a_guard_ship_brought_down_leaves_a_derelict() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let guard = spawn_test_squad(&mut app, GuardAlert::Lockdown, &[Vec2::ZERO], Vec2::Y)[0];
    app.update();
    bring_down(&mut app, guard);
    let mut derelicts = app.world_mut().query::<&Derelict>();
    let kind = &derelicts.single(app.world()).unwrap().kind;
    assert!(matches!(kind, DerelictKind::GuardShip(_)), "{kind:?}");
    let units = app.world().resource::<GuardConfig>().drop_substances;
    let substances = Loot::Substances {
        kind: SubstanceKind::Brack,
        units,
    };
    assert_eq!(sealed_loot(&mut app)[0], substances);
    let cleared_after = app.world().resource::<GuardConfig>().wreck_ticks;
    run_ticks(&mut app, cleared_after + 2);
    assert!(app.world().get_entity(guard).is_err(), "cleared");
    assert_eq!(count::<Derelict>(&mut app), 1, "its derelict stays");
}

/// The pilot of a derelict is out, and the kill is the shooter's, as with an
/// explosion.
#[test]
fn bringing_a_ship_down_counts_as_a_kill() {
    let mut app = empty_app();
    let hunter = spawn_test_ship(&mut app, Vec2::ZERO);
    let prey = spawn_test_ship(&mut app, Vec2::new(0.0, 20.0));
    app.update();
    app.world_mut()
        .entity_mut(hunter)
        .insert(Name::new("Hunter"));
    weaken(&mut app, prey);
    fire_ahead(&mut app, hunter, WeaponKind::Cannon, 2);
    run_until(&mut app, 64, |app| ship_end(app, prey).is_some());
    assert_eq!(ship_end(&app, prey), Some(ShipEnd::Derelict));
    let inactive = app.world().get::<ShipInactive>(prey).unwrap();
    assert!(inactive.has_ended_run());
    assert_eq!(app.world().get::<Tally>(hunter).unwrap().kills, 1);
    let by = app.world().get::<Tally>(prey).unwrap().destroyed_by.clone();
    assert_eq!(by, Some(Killer::Ship("Hunter".into())));
}

#[test]
fn ai_salvages_the_derelict_of_a_destroyed_ship() {
    let mut app = empty_app();
    spawn_bystander(&mut app);
    let prey = spawn_test_ship(&mut app, Vec2::new(-12.0, 15.0));
    app.update();
    give_items(&mut app, prey, ItemKind::RepairKit, 2);
    bring_down(&mut app, prey);
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    run_until(&mut app, 64 * 20, |app| {
        item_count(app, ai, ItemKind::RepairKit) == 2
    });
    assert_eq!(item_count(&app, ai, ItemKind::RepairKit), 2);
}

/// Past the limit the oldest empty derelicts break up; those that hold something stay.
#[test]
fn surplus_empty_derelicts_break_up_the_oldest_first() {
    let mut app = empty_app();
    app.world_mut()
        .resource_mut::<ShipEndConfig>()
        .most_derelicts = 2;
    let mut bring_down_at = |x: f32, flares: u32| {
        let ship = spawn_test_ship(&mut app, Vec2::new(x, 0.0));
        app.update();
        give_items(&mut app, ship, ItemKind::Flare, flares);
        bring_down(&mut app, ship);
        app.world_mut().despawn(ship);
        app.update();
        let mut left: Vec<i32> = app
            .world_mut()
            .query_filtered::<&Transform, With<Derelict>>()
            .iter(app.world())
            .map(|transform| transform.translation.x.round() as i32)
            .collect();
        left.sort();
        (left, count::<Breakup>(&mut app))
    };
    assert_eq!(bring_down_at(0.0, 1).0, [0]);
    assert_eq!(bring_down_at(10.0, 0).0, [0, 10]);
    assert_eq!(bring_down_at(20.0, 0), (vec![0, 20], 1));
    assert_eq!(bring_down_at(30.0, 1).0, [0, 30]);
    assert_eq!(
        bring_down_at(40.0, 1).0,
        [0, 30, 40],
        "none of them is empty"
    );
}
