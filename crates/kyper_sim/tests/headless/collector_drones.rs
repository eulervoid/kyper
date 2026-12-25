//! Collector drones.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// A ship at the origin that has launched its collector drone.
fn collector_scene() -> (App, Entity, Entity) {
    collector_scene_for(ShipCollectorConfig::default().work_ticks)
}

/// The same with a drone due back after `work_ticks`.
fn collector_scene_for(work_ticks: u32) -> (App, Entity, Entity) {
    let mut app = empty_app();
    app.world_mut()
        .resource_mut::<ShipCollectorConfig>()
        .work_ticks = work_ticks;
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::CollectorDrone, 1);
    launch_item(&mut app, ship, ItemKind::CollectorDrone, Vec2::Y);
    assert_eq!(item_count(&app, ship, ItemKind::CollectorDrone), 0);
    let drone = collector_of(&mut app, ship).expect("one drone out");
    (app, ship, drone)
}

fn collector_of(app: &mut App, ship: Entity) -> Option<Entity> {
    app.world_mut()
        .query::<(Entity, &Tug)>()
        .iter(app.world())
        .find(|(_, tug)| tug.is_collector_of(ship))
        .map(|(entity, _)| entity)
}

/// Fills the hold with Brack but for `units` of them.
fn leave_room_for_substances(app: &mut App, ship: Entity, units: u32) {
    let config = app.world().resource::<HoldConfig>().clone();
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    let room = hold.room_for_substances(&config);
    hold.add_substances(brack(room - units), &config);
}

/// It brings the most valuable thing first, then the rest, without a press, and leaves alone
/// what is out of its range and canisters.
#[test]
fn a_collector_drone_brings_loose_things_the_best_first() {
    let (mut app, ship, drone) = collector_scene();
    let scrap = Pickup::Material(MaterialKind::Scrap);
    let scrap = spawn_test_pickup(&mut app, Vec2::new(8.0, 0.0), scrap);
    let relic = Pickup::Valuable(Valuable::Relic);
    let relic = spawn_test_pickup(&mut app, Vec2::new(-20.0, 5.0), relic);
    let far = Pickup::Valuable(Valuable::Relic);
    let far = spawn_test_pickup(&mut app, Vec2::new(0.0, 60.0), far);
    let canister = spawn_loose_canister(&mut app, Vec2::new(0.0, -12.0), 6);

    let gone = |app: &App, pickup| app.world().get_entity(pickup).is_err();
    run_until(&mut app, 64 * 20, |app| gone(app, relic));
    assert!(gone(&app, relic), "{:?}", task(&app, drone));
    assert!(!gone(&app, scrap), "the relic comes first");
    run_until(&mut app, 64 * 20, |app| gone(app, scrap));
    let hold = app.world().get::<Hold>(ship).unwrap();
    assert_eq!(hold.valuables(), [Valuable::Relic]);
    assert_eq!(hold.materials().units_of(MaterialKind::Scrap), 1);
    run_ticks(&mut app, 64);
    assert_eq!(task(&app, drone), TugTask::Waiting);
    assert!(!gone(&app, far) && !gone(&app, canister));
}

/// Out of a heap, where the best things lie behind others, it brings one after the other.
#[test]
fn a_collector_drone_clears_a_heap() {
    let (mut app, _, drone) = collector_scene();
    for index in 0..16 {
        let spot = Vec2::new((index % 4) as f32, (index / 4) as f32) * 0.7;
        let middle = index == 5;
        let pickup = match middle {
            true => Pickup::Valuable(Valuable::Relic),
            false => Pickup::Material(MaterialKind::Electronics),
        };
        spawn_test_pickup(&mut app, Vec2::new(7.0, 7.0) + spot, pickup);
    }
    run_until(&mut app, 64 * 85, |app| pickups(app).is_empty());
    let left = pickups(&mut app);
    assert!(left.is_empty(), "{:?}, {left:?} left", task(&app, drone));
}

/// The ship itself may hide a thing close behind it from the drone.
#[test]
fn a_collector_drone_gets_at_what_lies_against_its_ship() {
    let (mut app, ship, drone) = collector_scene();
    let relic = Pickup::Valuable(Valuable::Relic);
    spawn_test_pickup(&mut app, Vec2::new(0.6, -3.0), relic);
    run_until(&mut app, 64 * 10, |app| pickups(app).is_empty());
    assert!(pickups(&mut app).is_empty(), "{:?}", task(&app, drone));
    let hold = app.world().get::<Hold>(ship).unwrap();
    assert_eq!(hold.valuables(), [Valuable::Relic]);
}

/// What its ship threw out stays out, and what doesn't fit is left until there is room.
#[test]
fn a_collector_drone_leaves_what_was_thrown_out_or_does_not_fit() {
    let (mut app, ship, drone) = collector_scene();
    give_items(&mut app, ship, ItemKind::Rocket, 1);
    let drop = InventoryAction::Drop {
        thing: Thing::Item(ItemKind::Rocket),
        count: 1,
    };
    app.world_mut().entity_mut(ship).insert(ShipInput {
        inventory: Some(drop),
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    run_ticks(&mut app, 64 * 3);
    assert_eq!(pickups(&mut app), [Pickup::Item(ItemKind::Rocket)]);
    assert_eq!(task(&app, drone), TugTask::Waiting);

    leave_room_for_substances(&mut app, ship, 0);
    let relic = Pickup::Valuable(Valuable::Relic);
    let relic = spawn_test_pickup(&mut app, Vec2::new(12.0, 0.0), relic);
    run_ticks(&mut app, 64 * 2);
    assert_eq!(task(&app, drone), TugTask::Waiting, "no room");
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(Substances::NONE);
    run_until(&mut app, 64 * 15, |app| {
        app.world().get_entity(relic).is_err()
    });
    let hold = app.world().get::<Hold>(ship).unwrap();
    assert_eq!(hold.valuables(), [Valuable::Relic]);
}

/// Of a chunk of a substance it stows what fits, and the rest stays loose.
#[test]
fn a_collector_drone_stows_as_many_units_as_fit() {
    let (mut app, ship, _) = collector_scene();
    leave_room_for_substances(&mut app, ship, 2);
    let units_before = app.world().get::<Hold>(ship).unwrap().substances().units();
    let kind = SubstanceKind::Halcene;
    let chunk = Pickup::Substances { kind, units: 5 };
    spawn_test_pickup(&mut app, Vec2::new(12.0, 0.0), chunk);
    let left = [Pickup::Substances { kind, units: 3 }];
    run_until(&mut app, 64 * 15, |app| pickups(app) == left);
    assert_eq!(pickups(&mut app), left);
    let hold = app.world().get::<Hold>(ship).unwrap();
    assert_eq!(hold.substances().units(), units_before + 2);
}

/// It keeps up with a ship at speed, round a rock, and still delivers.
#[test]
fn a_collector_drone_keeps_up_with_its_ship() {
    use avian2d::prelude::LinearVelocity;
    let (mut app, ship, drone) = collector_scene();
    // In the drone's way, not in the ship's.
    spawn_test_asteroid(&mut app, Vec2::new(-7.0, 45.0), 4.0);
    let relic = Pickup::Valuable(Valuable::Relic);
    let relic = spawn_test_pickup(&mut app, Vec2::new(10.0, 25.0), relic);
    for _ in 0..64 * 12 {
        app.world_mut()
            .entity_mut(ship)
            .insert(LinearVelocity(Vec2::new(0.0, 12.0)));
        app.update();
    }
    assert!(app.world().get_entity(relic).is_err(), "delivered");
    let gap = pos(&app, drone).distance(pos(&app, ship));
    assert!(gap < 8.0, "{gap} m behind");
    let health = app.world().get::<Health>(drone).unwrap();
    assert_eq!(health.current, health.max, "hit nothing");
}

/// Due back, or used again, it switches off beside the ship and can be taken in; only one is
/// out at a time.
#[test]
fn a_collector_drone_comes_back_when_called_or_when_its_time_is_up() {
    let drone_pickup = [Pickup::Item(ItemKind::CollectorDrone)];
    let work_ticks = 64 * 5;
    for recalled in [true, false] {
        let (mut app, ship, _) = collector_scene_for(work_ticks);
        give_items(&mut app, ship, ItemKind::CollectorDrone, 1);
        run_ticks(&mut app, 64 * 2);
        if recalled {
            launch_item(&mut app, ship, ItemKind::CollectorDrone, Vec2::Y);
        } else {
            assert!(collector_of(&mut app, ship).is_some());
            run_ticks(&mut app, work_ticks);
        }
        assert_eq!(item_count(&app, ship, ItemKind::CollectorDrone), 1);
        run_until(&mut app, 64 * 5, |app| collector_of(app, ship).is_none());
        assert_eq!(pickups(&mut app), drone_pickup, "recalled: {recalled}");
        let pickup = only::<Pickup>(&mut app);
        beam_pickup(&mut app, ship, pickup);
        tap_take(&mut app, ship, pickup);
        run_ticks(&mut app, 32);
        assert_eq!(item_count(&app, ship, ItemKind::CollectorDrone), 2);
    }
}

/// Shot down it is gone; left behind by its ship it is a pickup once its battery dies.
#[test]
fn a_collector_drone_is_shot_down_or_left_behind() {
    let (mut app, ship, drone) = collector_scene();
    hit(&mut app, drone, 100.0);
    run_ticks(&mut app, 3);
    assert!(collector_of(&mut app, ship).is_none());
    assert!(pickups(&mut app).is_empty());

    let (mut app, ship, drone) = collector_scene();
    // Keeps the match going.
    spawn_test_ship(&mut app, Vec2::new(-60.0, -60.0));
    {
        let mut config = app.world_mut().resource_mut::<ShipCollectorConfig>();
        config.return_ticks = 64;
    }
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInactive::Destroyed {
            end: ShipEnd::Explosion,
            at: Vec2::ZERO,
            at_tick: 0,
        });
    app.world_mut().get_mut::<Tug>(drone).unwrap().kind = TugKind::ShipCollector { return_tick: 0 };
    run_ticks(&mut app, 64 * 3);
    assert_eq!(pickups(&mut app), [Pickup::Item(ItemKind::CollectorDrone)]);
}
