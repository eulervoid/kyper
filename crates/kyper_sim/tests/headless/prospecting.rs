//! Hidden veins and prospectors.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// Hides substances of `kind` in `rock`.
fn hide_vein(app: &mut App, rock: Entity, kind: DepositKind) {
    let deposit = SubstanceDeposit::feeding(kind, 1.3, app.world().resource::<DrillConfig>());
    app.world_mut().entity_mut(rock).insert(HiddenVein(deposit));
}

fn shows_substances(app: &App, rock: Entity) -> bool {
    app.world().get::<SubstanceDeposit>(rock).is_some()
}

fn finds(app: &App, ship: Entity) -> Vec<(Entity, DepositKind)> {
    let survey = app.world().get::<Survey>(ship).unwrap();
    let find = |find: &Find| match find.finding {
        Finding::Substances(deposit) => (find.rock, deposit.kind),
        Finding::Gas(_) => panic!("gas in {}", find.rock),
    };
    survey.finds.iter().map(find).collect()
}

/// Chips that are dust give a hidden vein away neither by its glow nor by substances; breaking
/// the rock lays it bare in the pieces.
#[test]
fn a_hidden_vein_shows_once_the_rock_is_cut_open() {
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 10.0), 6.0);
    app.update();
    hide_vein(&mut app, rock, DepositKind::Morvane);
    let area = app.world().get::<AsteroidShape>(rock).unwrap().area();
    for _ in 0..5 {
        hit_surface(&mut app, rock, 10.0);
        run_ticks(&mut app, 2);
    }
    assert!(app.world().get::<AsteroidShape>(rock).unwrap().area() < area);
    assert!(!shows_substances(&app, rock));
    assert_eq!(loose_units(&mut app), 0);
    assert_eq!(total_richness(&mut app), 0.0);

    hit_surface(&mut app, rock, 10_000.0);
    run_ticks(&mut app, 3);
    let mut pieces = app
        .world_mut()
        .query::<(&SubstanceDeposit, Has<HiddenVein>)>();
    let pieces: Vec<_> = pieces.iter(app.world()).collect();
    assert!(pieces.len() > 1);
    assert!(
        pieces
            .iter()
            .all(|(deposit, hidden)| deposit.kind == DepositKind::Morvane && !hidden)
    );
}

/// A ship at the origin that carries a prospector, a bare rock ahead of it, one with a hidden
/// vein behind that and one whose substances show; far off, a rival.
struct ProspectorScene {
    app: App,
    ship: Entity,
    rival: Entity,
    hidden: Entity,
    showing: Entity,
}

fn prospector_scene() -> ProspectorScene {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rival = spawn_test_ship(&mut app, Vec2::new(-60.0, -60.0));
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 4.0);
    let hidden = spawn_test_asteroid(&mut app, Vec2::new(0.0, 40.0), 4.0);
    let showing = spawn_test_asteroid(&mut app, Vec2::new(18.0, 40.0), 4.0);
    app.update();
    hide_vein(&mut app, hidden, DepositKind::Halcene);
    set_deposit(&mut app, showing, DepositKind::Brack);
    give_items(&mut app, ship, ItemKind::Prospector, 1);
    ProspectorScene {
        app,
        ship,
        rival,
        hidden,
        showing,
    }
}

/// A prospector scans one rock after the other and marks those with substances for its owner
/// alone; the hidden vein stays hidden to everyone else. Then it flies back and is picked up.
#[test]
fn a_prospector_finds_substances_for_its_owner_and_comes_back() {
    let ProspectorScene {
        mut app,
        ship,
        rival,
        hidden,
        showing,
        ..
    } = prospector_scene();
    launch_item(&mut app, ship, ItemKind::Prospector, Vec2::Y);
    assert_eq!(item_count(&app, ship, ItemKind::Prospector), 0);
    let [(_, probe, _)] = probes(&mut app)[..] else {
        panic!("one drone");
    };
    assert!(probe.kind.prospected_rock().is_some(), "{probe:?}");

    run_until(&mut app, 64 * 20, |app| finds(app, ship).len() == 2);
    assert_eq!(
        finds(&app, ship),
        [
            (hidden, DepositKind::Halcene),
            (showing, DepositKind::Brack)
        ]
    );
    assert!(finds(&app, rival).is_empty());
    assert!(!shows_substances(&app, hidden));

    // Nothing left to scan.
    run_until(&mut app, 64 * 20, |app| probes(app).is_empty());
    let mut pickups = app.world_mut().query_filtered::<Entity, With<Pickup>>();
    let pickup = pickups.single(app.world()).expect("it switched off");
    let gap = pos(&app, pickup).distance(pos(&app, ship));
    let stow_radius = app.world().resource::<InventoryConfig>().stow_radius;
    assert!(gap <= stow_radius, "{gap} m off");
    beam_pickup(&mut app, ship, pickup);
    tap_take(&mut app, ship, pickup);
    run_ticks(&mut app, 4);
    assert_eq!(item_count(&app, ship, ItemKind::Prospector), 1);

    // With every rock scanned, it stays in the hold.
    launch_item(&mut app, ship, ItemKind::Prospector, Vec2::Y);
    assert!(probes(&mut app).is_empty());
    assert_eq!(item_count(&app, ship, ItemKind::Prospector), 1);
}

/// It searches for a while only, and wherever its battery dies it is a pickup. Shot, it is gone.
#[test]
fn a_prospector_runs_flat_or_is_shot() {
    let scene = prospector_scene();
    let (mut app, ship) = (scene.app, scene.ship);
    app.world_mut()
        .resource_mut::<ProbeConfig>()
        .prospector_battery_ticks = 64 * 2;
    launch_item(&mut app, ship, ItemKind::Prospector, Vec2::Y);
    run_ticks(&mut app, 64 * 2 + 2);
    assert!(probes(&mut app).is_empty());
    let mut pickups = app.world_mut().query::<&Pickup>();
    let left: Vec<_> = pickups.iter(app.world()).collect();
    assert_eq!(left, [&Pickup::Item(ItemKind::Prospector)]);

    let scene = prospector_scene();
    let (mut app, ship) = (scene.app, scene.ship);
    launch_item(&mut app, ship, ItemKind::Prospector, Vec2::Y);
    run_ticks(&mut app, 32);
    let [(drone, ..)] = probes(&mut app)[..] else {
        panic!("one drone");
    };
    hit(&mut app, drone, 100.0);
    run_ticks(&mut app, 2);
    assert!(probes(&mut app).is_empty());
    let mut pickups = app.world_mut().query::<&Pickup>();
    assert_eq!(pickups.iter(app.world()).count(), 0);
}

/// To a ship that doesn't know of a hidden vein, its rock is bare: clamped on, it doesn't
/// drill. One whose prospector found it does, and lays it bare for all.
#[test]
fn a_ship_drills_a_hidden_vein_only_if_it_knows_of_it() {
    for knows in [false, true] {
        let (mut app, ship, rock) = drilling_setup(DepositKind::Halcene);
        let deposit = *app.world().get::<SubstanceDeposit>(rock).unwrap();
        app.world_mut()
            .entity_mut(rock)
            .remove::<SubstanceDeposit>()
            .insert(HiddenVein(deposit));
        if knows {
            let mut survey = app.world_mut().get_mut::<Survey>(ship).unwrap();
            survey.finds.push(Find {
                rock,
                finding: Finding::Substances(deposit),
            });
        }
        beam_and_press_drill(&mut app, ship, Steering::default());
        approach_until_clamped(&mut app, ship);
        run_ticks(&mut app, 64 * 6);
        assert_eq!(shows_substances(&app, rock), knows);
        let drilled = app.world().get::<Hold>(ship).unwrap().substances();
        assert_eq!(
            drilled.units_of(SubstanceKind::Halcene) > 0,
            knows,
            "{drilled:?}"
        );
        assert_eq!(is_clamped_without_drilling(&app, ship), !knows);
    }
}

/// Also with several frames per tick, a find goes with its rock.
#[test]
fn a_find_goes_with_its_rock_at_any_frame_rate() {
    const FRAMES_PER_TICK: u32 = 4;
    let (mut app, ship, rock) = drilling_setup(DepositKind::Halcene);
    let deposit = *app.world().get::<SubstanceDeposit>(rock).unwrap();
    let mut survey = app.world_mut().get_mut::<Survey>(ship).unwrap();
    survey.finds.push(Find {
        rock,
        finding: Finding::Substances(deposit),
    });
    run_ticks(&mut app, 2);
    assert_eq!(finds(&app, ship), [(rock, DepositKind::Halcene)]);
    run_frames_per_tick(&mut app, FRAMES_PER_TICK);
    hit(&mut app, rock, 1.0e6);
    run_ticks(&mut app, 3 * FRAMES_PER_TICK);
    assert!(app.world().get_entity(rock).is_err(), "broken");
    assert_eq!(finds(&app, ship), []);
}

/// A pilot with a prospector sends it out where nothing shows, and drills what it found.
#[test]
fn ai_prospects_and_drills_the_vein_it_found() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 22.0), 4.0);
    app.update();
    hide_vein(&mut app, rock, DepositKind::Morvane);
    run_ticks(&mut app, 64 * 3);
    assert_ne!(ai_goal(&app, ai), AiGoal::Mine { asteroid: rock });
    give_items(&mut app, ai, ItemKind::Prospector, 1);
    assert!(uses_item(&mut app, ai, ItemKind::Prospector, 64 * 5));
    run_until(&mut app, 64 * 60, |app| {
        !app.world().get::<Hold>(ai).unwrap().substances().is_empty()
    });
    let drilled = app.world().get::<Hold>(ai).unwrap().substances();
    assert!(
        drilled.units_of(SubstanceKind::Morvane) > 0,
        "{:?}",
        ai_goal(&app, ai)
    );
}
