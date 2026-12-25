//! Damage to single parts of a ship.

use bevy::prelude::*;
use kyper_sim::fitting::{Bow, Core, Engine, Jets, Segment, Spine, Stern};
use kyper_sim::health::DamageKind;
use kyper_sim::prelude::*;

use crate::common::*;

const STEER_NORTH: [Steering; 3] = [
    Steering::Absolute { thrust: Vec2::Y },
    Steering::Relative {
        thrust: Vec2::Y,
        turn: 0.0,
    },
    Steering::Point {
        thrust: Vec2::Y,
        heading: PointHeading::FollowThrust,
    },
];

/// With whatever still works, in every steering: at full speed on the main engine alone,
/// very slowly on the jets alone, not at all without either.
#[test]
fn a_ship_flies_on_what_is_left_of_its_thrusters() {
    let broken: [fn(Module) -> bool; 4] = [
        |_| false,
        is_jets,
        is_engine,
        |module| is_engine(module) || is_jets(module),
    ];
    for steering in STEER_NORTH {
        let mut app = empty_app();
        // Side by side, out of each other's way.
        let ships =
            [-60.0, -20.0, 20.0, 60.0].map(|x| spawn_test_ship(&mut app, Vec2::new(x, 0.0)));
        app.update();
        for (ship, broken) in ships.into_iter().zip(broken) {
            damage_parts(&mut app, ship, 1.0, broken);
            steer(&mut app, ship, steering);
        }
        run_ticks(&mut app, 128);
        let [whole, engine_only, jets_only, neither] = ships.map(|ship| pos(&app, ship).y);
        assert!(whole > 30.0, "{steering:?}: {whole}");
        assert_near(engine_only, whole, &format!("{steering:?}: engine only"));
        assert!(
            jets_only > 0.05 * whole && jets_only < 0.25 * whole,
            "{steering:?}: jets only {jets_only} of {whole}"
        );
        assert!(neither.abs() < 0.01, "{steering:?}: neither {neither}");
    }
}

/// The gyros in the core go on turning a ship without any thruster, and it still shoots.
/// It can't brake.
#[test]
fn a_drifting_ship_still_turns_and_shoots() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    damage_parts(&mut app, ship, 1.0, |module| {
        is_engine(module) || is_jets(module)
    });
    set_velocity(&mut app, ship, Vec2::X * 5.0);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute { thrust: Vec2::X },
        aim: Vec2::Y,
        fire: true,
        ..default()
    });
    let mut shots = 0;
    for _ in 0..64 {
        app.update();
        shots = shots.max(
            app.world_mut()
                .query::<&Projectile>()
                .iter(app.world())
                .count(),
        );
    }
    assert!(heading(&app, ship).angle_to(Vec2::X).abs() < 0.1);
    assert!(shots > 0);
    let x = pos(&app, ship).x;
    app.world_mut().entity_mut(ship).insert(ShipInput {
        brake: true,
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }
    assert!(pos(&app, ship).x - x > 4.0, "it drifts on");
}

/// The collision assist brakes with what is left: a ship on its jets alone still stops before
/// a rock, one without any thruster drifts into it.
#[test]
fn the_assist_brakes_with_what_is_left_of_the_thrusters() {
    let closest_with = |broken: fn(Module) -> bool| {
        let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 12.0);
        damage_parts(&mut app, ship, 1.0, broken);
        set_velocity(&mut app, ship, Vec2::Y * 5.0);
        closest_gap(&mut app, ship, slab, 64 * 8)
    };
    let jets_only = closest_with(is_engine);
    assert!((0.4..0.6).contains(&jets_only), "jets only: {jets_only}");
    let neither = closest_with(|module| is_engine(module) || is_jets(module));
    assert!(neither < 0.1, "neither: {neither}");
}

/// The turn assist reckons with what is left, too: on its jets alone, a long ship moves off a
/// rock before it turns, slowly as it goes.
#[test]
fn a_crippled_long_ship_leaves_a_rock_without_touching_it() {
    for (mode, steering) in SELF_TURNING {
        let (mut app, ship, slab) = long_ship_beside_slab(0.3);
        damage_parts(&mut app, ship, 1.0, is_engine);
        steer(&mut app, ship, steering(Vec2::NEG_Y));
        let flight = fly_past(&mut app, ship, slab, 64 * 12);
        assert!(flight.closest > 0.1, "{mode}: {flight:?}");
        assert!(
            heading(&app, ship).angle_to(Vec2::NEG_Y).abs() < 0.2,
            "{mode}: turned"
        );
    }
}

/// With the engine on one flank gone, the other doesn't spin the ship round.
#[test]
fn a_lopsided_ship_keeps_its_course() {
    let vectored = Some(Engine::Vectored);
    let spine = Spine {
        bow: Bow::Basic,
        bow_jets: Jets::Basic,
        fore: vec![Segment::frame(vectored)],
        core: Core::Large,
        aft: vec![Segment::CargoPod],
        stern: Stern {
            engine: None,
            jets: Jets::Basic,
        },
    };
    let mut app = empty_app();
    let ship = spawn_test_ship_of(&mut app, Fitting::new(spine).unwrap(), Vec2::ZERO);
    app.update();
    let right = app
        .world()
        .get::<ShipStats>(ship)
        .unwrap()
        .breakable_parts
        .iter()
        .find(|part| is_engine(part.module) && part.centre.x > 0.0)
        .unwrap()
        .centre;
    app.world_mut().get_mut::<Shield>(ship).unwrap().charge = 0.0;
    app.world_mut().write_message(kyper_sim::health::Damage {
        target: ship,
        amount: 25.0,
        point: right,
        direction: Vec2::ZERO,
        area: HitArea::Point,
        source: None,
        kind: DamageKind::Force,
    });
    for steering in STEER_NORTH {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            steering,
            ..default()
        });
        let from = pos(&app, ship);
        for _ in 0..96 {
            app.update();
        }
        let way = pos(&app, ship) - from;
        assert!(
            way.y > 3.0 && way.x.abs() < 0.5 * way.y,
            "{steering:?} {way}"
        );
        assert!(
            heading(&app, ship).angle_to(Vec2::Y).abs() < 0.3,
            "{steering:?}: {}",
            heading(&app, ship)
        );
    }
}

/// A part gives less the more it is damaged, and nothing once broken. The ship's body stays
/// as it is.
#[test]
fn a_damaged_part_works_worse_until_it_breaks() {
    use avian2d::prelude::Collider;
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let built = app
        .world()
        .entity(ship)
        .get_ref::<Collider>()
        .unwrap()
        .last_changed();
    let force = |app: &App| app.world().get::<ShipOutput>(ship).unwrap().forward.force;
    let mut before = force(&app);
    for _ in 0..3 {
        damage_parts(&mut app, ship, 0.3, is_engine);
        let now = force(&app);
        assert!(now < before && now > 0.3 * 15_000.0, "{now} after {before}");
        before = now;
    }
    damage_parts(&mut app, ship, 0.3, is_engine);
    assert!(part_conditions(&app, ship, is_engine)[0].is_gone());
    assert!(force(&app) < 0.2 * 15_000.0, "only the jets are left");
    let collider = app.world().entity(ship).get_ref::<Collider>().unwrap();
    assert_eq!(collider.last_changed(), built, "not rebuilt");
    let broken = app
        .world_mut()
        .query::<&Breakup>()
        .iter(app.world())
        .count();
    assert_eq!(broken, 1, "one part broke, once");
}

/// Without its engine, a ship flies itself in to clamp on with its jets.
#[test]
fn a_ship_without_its_engine_still_clamps_onto_a_vein() {
    for offset in [-1.0, -0.3, 0.0, 0.3, 1.0] {
        let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
        app.world_mut()
            .entity_mut(ship)
            .insert(avian2d::prelude::Position(Vec2::new(offset, 0.0)));
        damage_parts(&mut app, ship, 1.0, is_engine);
        beam_and_press_drill(&mut app, ship, Steering::default());
        run_until(&mut app, 64 * 12, |app| clamp(app, ship).is_welded());
        assert!(
            clamp(&app, ship).is_welded(),
            "{offset} m off: {:?} at {}",
            clamp(&app, ship),
            pos(&app, ship)
        );
    }
}

/// Without its jets a ship can't settle on a spot: a press of drill starts no approach, and
/// one under way ends as they break. A ship clamped on already stays on.
#[test]
fn a_ship_without_its_jets_clamps_onto_no_rock() {
    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    damage_parts(&mut app, ship, 1.0, is_jets);
    beam_and_press_drill(&mut app, ship, Steering::default());
    assert!(
        app.world()
            .get::<TractorBeam>(ship)
            .unwrap()
            .target()
            .is_some()
    );
    assert_eq!(clamp(&app, ship), Clamp::Open, "pressed without jets");

    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    beam_and_press_drill(&mut app, ship, Steering::default());
    assert!(matches!(clamp(&app, ship), Clamp::Approaching { .. }));
    damage_parts(&mut app, ship, 1.0, is_jets);
    assert_eq!(clamp(&app, ship), Clamp::Open, "jets broken on the way");

    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    beam_and_press_drill(&mut app, ship, Steering::default());
    approach_until_clamped(&mut app, ship);
    damage_parts(&mut app, ship, 1.0, is_jets);
    run_ticks(&mut app, 64);
    assert!(clamp(&app, ship).is_welded(), "jets broken once on");
}

/// A pilot whose jets are broken goes for no rock it can't clamp onto.
#[test]
fn ai_without_jets_mines_no_rock() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 3.0);
    app.update();
    set_deposit(&mut app, rock, DepositKind::Brack);
    run_ticks(&mut app, 32);
    assert_eq!(ai_goal(&app, ai), AiGoal::Mine { asteroid: rock });
    damage_parts(&mut app, ai, 1.0, is_jets);
    run_ticks(&mut app, 32);
    let goal = ai_goal(&app, ai);
    assert!(!matches!(goal, AiGoal::Mine { .. }), "goal: {goal:?}");
}

/// Clamped on, a ship pushes its rock with what is left of its engines, and one without any
/// thruster can't stop it.
#[test]
fn a_crippled_clamped_ship_pushes_its_rock_with_what_is_left() {
    let gained_with = |broken: fn(Module) -> bool| {
        let (mut app, ship, rock) = pushing_setup(3.0);
        damage_parts(&mut app, ship, 1.0, broken);
        let before = common_velocity(&app, ship, rock);
        steer(&mut app, ship, Steering::Absolute { thrust: Vec2::Y });
        run_ticks(&mut app, 64 * 4);
        assert!(clamp(&app, ship).is_welded());
        (common_velocity(&app, ship, rock) - before).y
    };
    let whole = gained_with(|_| false);
    let jets_only = gained_with(is_engine);
    let neither = gained_with(|module| is_engine(module) || is_jets(module));
    assert!(
        jets_only > 0.02 * whole && jets_only < 0.3 * whole,
        "jets only {jets_only} of {whole}"
    );
    assert!(neither.abs() < 0.05, "neither: {neither}");

    let (mut app, ship, rock) = pushing_setup(3.0);
    damage_parts(&mut app, ship, 1.0, |module| {
        is_engine(module) || is_jets(module)
    });
    for body in [ship, rock] {
        set_velocity(&mut app, body, Vec2::X * 3.0);
    }
    app.world_mut().entity_mut(ship).insert(ShipInput {
        brake: true,
        ..default()
    });
    run_ticks(&mut app, 64 * 3);
    let speed = common_velocity(&app, ship, rock).length();
    assert!(speed > 2.5, "it drifts on: {speed}");
}

/// What no longer fits a hold whose pod breaks spills out, the least valuable substances
/// first; none of it is lost.
#[test]
fn a_broken_cargo_pod_spills_its_share_of_the_hold() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let mut substances = brack(140);
    substances.add(Substances::of(SubstanceKind::Morvane, 10));
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(substances);
    app.update();
    assert_eq!(loose_units(&mut app), 0);
    damage_parts(&mut app, ship, 1.0, |module| module == Module::CargoPod);
    assert_eq!(
        substance_capacity(&app, ship),
        100,
        "the core's hold is left"
    );
    let left = app.world().get::<Hold>(ship).unwrap().substances();
    assert_eq!(left.units(), 100);
    assert_eq!(left.units_of(SubstanceKind::Morvane), 10);
    assert_eq!(loose_units(&mut app), 50);
}

/// One kit takes a limited amount of damage off, shared among what is damaged; what broke
/// stays broken.
#[test]
fn a_repair_kit_mends_damaged_parts_but_no_broken_one() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::RepairKit, 2);
    damage_parts(&mut app, ship, 1.0, is_engine);
    press_use(&mut app, ship, ItemKind::RepairKit);
    assert_eq!(item_use(&app, ship), ItemUse::Idle, "nothing it can mend");

    damage_parts(&mut app, ship, 0.5, is_jets);
    press_use(&mut app, ship, ItemKind::RepairKit);
    for _ in 0..use_ticks(&app) {
        app.update();
    }
    assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 1);
    assert!(
        part_conditions(&app, ship, is_jets)
            .iter()
            .all(|jets| jets.damage() < 1e-3)
    );
    assert!(part_conditions(&app, ship, is_engine)[0].is_gone());
}

/// Damaged parts come out damaged, broken ones not at all, and the haul tells which is which. The
/// free ship's aren't the player's.
#[test]
fn an_extracted_own_ship_brings_out_what_is_left_of_its_parts() {
    for own in [true, false] {
        let mut app = small_arena_app();
        let at = Vec2::new(0.0, -12.0);
        let ship = if own {
            spawn_outfitted_ship(&mut app, at)
        } else {
            spawn_test_ship(&mut app, at)
        };
        app.update();
        damage_parts(&mut app, ship, 0.5, is_jets);
        damage_parts(&mut app, ship, 1.0, is_engine);
        let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
        app.world_mut().entity_mut(ship).insert(ShipInput {
            steering: Steering::Absolute {
                thrust: Vec2::Y * 0.5,
            },
            ..default()
        });
        run_until(&mut app, 64 * 60, |app| {
            app.world().get_entity(transport).is_err()
        });
        let haul = app.world().get::<Haul>(ship).unwrap();
        let parts: Vec<(Module, Option<u8>)> = haul
            .extracted_parts
            .iter()
            .map(|part| (part.module, part.condition.map(ConditionPercent::percent)))
            .collect();
        let jets = Module::Jets(Jets::Basic);
        if own {
            let engine = Module::Engine(Engine::Large);
            assert_eq!(parts, [(engine, None), (jets, Some(50)), (jets, Some(50))]);
            assert_eq!(haul.extracted.damaged_parts, [damaged_part(jets, 50); 2]);
            let mut whole = haul.extracted.modules.clone();
            whole.sort();
            let hull = [
                Module::Bow(Bow::Basic),
                Module::Core(Core::Basic),
                Module::Stern,
            ];
            assert_eq!(whole, hull);
        } else {
            assert_eq!(parts, []);
            assert!(haul.extracted.damaged_parts.is_empty());
        }
    }
}

/// An unrepaired part starts the match as it is; the loadout says so and nothing else does. A free
/// ship is whole.
#[test]
fn a_ship_starts_with_the_damage_its_loadout_has() {
    let mut app = empty_app();
    let percents = [60, 100, 25].map(ConditionPercent::new);
    // The fitting ships are spawned with, too: it is built anew all the same.
    let loadout = Loadout {
        fitting: LoadoutFitting::all_own(
            &StockFitting::Medium.fitting(),
            &FittedConditions::new(percents),
        ),
        ..default()
    };
    app.world_mut()
        .resource_mut::<MatchSettings>()
        .loadouts
        .insert("P1".into(), loadout.clone());
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.world_mut().entity_mut(ship).insert(Name::new("P1"));
    let free = spawn_test_ship(&mut app, Vec2::new(10.0, 0.0));
    app.update();
    app.update();

    let left = |ship| -> Vec<u8> {
        let conditions = part_conditions(&app, ship, |_| true);
        let percents = conditions.iter().map(ConditionPercent::of);
        percents.map(|percent| percent.unwrap().percent()).collect()
    };
    // The pod, the engine, the bow's jets, and the stern's beyond the list.
    assert_eq!(left(ship), [60, 100, 25, 100]);
    assert_eq!(left(free), [100; 4]);
    let capacity = |ship| app.world().get::<Hold>(ship).unwrap().capacity_grams();
    let modules = app.world().resource::<ModuleConfig>();
    assert!(capacity(ship) < capacity(free), "a damaged pod holds less");
    assert_eq!(capacity(ship), loadout.fitting.hold_capacity_grams(modules));
    let taken_in = taken_in(&app, ship);
    let pod = damaged_part(Module::CargoPod, 60);
    let jets = damaged_part(Module::Jets(Jets::Basic), 25);
    assert_eq!(taken_in.count_of(Thing::DamagedPart(pod)), 1);
    assert_eq!(taken_in.count_of(Thing::DamagedPart(jets)), 1);
}

/// Loot off a ship is in the condition the fight left it in, whether it was destroyed or abandoned.
#[test]
fn what_a_ship_leaves_behind_is_as_damaged_as_it_was() {
    use kyper_sim::salvage::{AbandonShip, DerelictLoot};
    let jets = damaged_part(Module::Jets(Jets::Basic), 50);
    for destroyed in [true, false] {
        let mut app = empty_app();
        spare_what_is_aboard(&mut app);
        let ship = spawn_outfitted_ship(&mut app, Vec2::ZERO);
        damage_parts(&mut app, ship, 0.5, is_jets);
        damage_parts(&mut app, ship, 1.0, is_engine);
        let world = app.world_mut();
        let loose: Vec<Thing> = if destroyed {
            world.get_mut::<Health>(ship).unwrap().current = 0.5;
            world.write_message(kyper_sim::health::Damage {
                target: ship,
                amount: 1.0,
                // On the nose, which has no part that can break.
                point: Vec2::Y * 3.0,
                direction: Vec2::NEG_Y,
                area: HitArea::Blast {
                    centre: Vec2::Y * 3.0,
                    radius: 0.1,
                },
                source: None,
                kind: DamageKind::Force,
            });
            for _ in 0..3 {
                app.update();
            }
            let mut pickups = app.world_mut().query::<&Pickup>();
            pickups.iter(app.world()).map(Pickup::thing).collect()
        } else {
            world.trigger(AbandonShip { entity: ship });
            app.update();
            let mut derelicts = app.world_mut().query::<&DerelictLoot>();
            let loot = derelicts.single(app.world()).unwrap();
            loot.0
                .iter()
                .filter_map(|stowage| stowage.loot.thing())
                .collect()
        };
        let count = |thing| loose.iter().filter(|&&dropped| dropped == thing).count();
        assert_eq!(count(Thing::DamagedPart(jets)), 2, "{loose:?}");
        assert_eq!(count(Thing::Module(jets.module)), 0);
        assert!(
            loose
                .iter()
                .filter_map(|thing| thing.as_module())
                .all(|(module, _)| !is_engine(module)),
            "the broken engine is gone"
        );
        assert_eq!(count(Thing::Module(Module::Stern)), 1);
    }
}
