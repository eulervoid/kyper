//! Synthesizers.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// A synthesizer of "Owner" that floats in free space at the origin, its tip up. The ship "Owner"
/// is far off to its left.
fn synthesizer_setup() -> (App, Entity, Entity) {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -9.0));
    app.world_mut().entity_mut(ship).insert(Name::new("Owner"));
    app.update();
    let synthesizer = set_test_synthesizer(&mut app, ship).expect("one should be set");
    teleport(&mut app, ship, Vec2::new(-60.0, -30.0));
    set_velocity(&mut app, ship, Vec2::ZERO);
    (app, ship, synthesizer)
}

fn set_test_synthesizer(app: &mut App, ship: Entity) -> Option<Entity> {
    give_items(app, ship, ItemKind::Synthesizer, 1);
    for use_item in [None, Some(ItemKind::Synthesizer), None] {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            aim: Vec2::Y,
            use_item,
            ..default()
        });
        app.update();
    }
    let mut synthesizers = app
        .world_mut()
        .query_filtered::<Entity, With<Synthesizer>>();
    synthesizers.iter(app.world()).next()
}

fn synthesizer(app: &App, entity: Entity) -> &Synthesizer {
    app.world().get::<Synthesizer>(entity).unwrap()
}

fn synthesis_recipe(app: &App) -> SynthesisRecipe {
    app.world().resource::<SynthesizerConfig>().recipes[0]
}

fn speed_up_synthesis(app: &mut App, ticks: u32) {
    let mut config = app.world_mut().resource_mut::<SynthesizerConfig>();
    config.recipes[0].ticks = ticks;
}

/// Every substance there is, with the fused ones counted as what they were made of.
fn substances_as_ingredients(app: &mut App) -> Substances {
    let recipe = synthesis_recipe(app);
    let mut all = Substances::NONE;
    let world = app.world_mut();
    for canister in world.query::<&Canister>().iter(world) {
        all.add(canister.substances);
    }
    for hold in world.query::<&Hold>().iter(world) {
        all.add(hold.substances());
    }
    for synthesizer in world.query::<&Synthesizer>().iter(world) {
        all.add(synthesizer.contents());
    }
    for pickup in world.query::<&Pickup>().iter(world) {
        if let Pickup::Substances { kind, units } = *pickup {
            all.add(Substances::of(kind, units));
        }
    }
    let fused = all.units_of(SubstanceKind::Fused);
    all.take_of(SubstanceKind::Fused, fused);
    for (kind, units) in recipe.ingredients.kinds() {
        all.add(Substances::of(kind, units * fused));
    }
    all
}

/// The canisters moored at `machine` with fused substance in them.
fn moored_output(app: &mut App, machine: Entity) -> Vec<Substances> {
    canisters(app)
        .into_iter()
        .filter(|(_, canister)| {
            matches!(canister.custody, Custody::Moored { machine: at, .. } if at == machine)
                && canister.substances.units_of(SubstanceKind::Fused) > 0
        })
        .map(|(_, canister)| canister.substances)
        .collect()
}

/// It is set up on the rock the turret points at, or before the ship in free space, unless
/// something is in the way.
#[test]
fn a_synthesizer_stands_on_a_rock_or_floats() {
    let (app, _, floating) = synthesizer_setup();
    let machine = app.world().get::<Machine>(floating).unwrap();
    assert_eq!(machine.state, MachineState::Floating);
    assert!(pos(&app, floating).length() < 0.5);

    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -7.0));
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.5), 4.0);
    app.update();
    let standing = set_test_synthesizer(&mut app, ship).expect("on the rock");
    let machine = app.world().get::<Machine>(standing).unwrap();
    assert!(matches!(machine.state, MachineState::OnRock { .. }));

    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -9.0));
    spawn_test_ship(&mut app, Vec2::new(2.5, 0.0));
    app.update();
    assert_eq!(
        set_test_synthesizer(&mut app, ship),
        None,
        "a ship is there"
    );
    assert_eq!(item_count(&app, ship, ItemKind::Synthesizer), 1);
}

/// Without its rock a synthesizer works on, and its canisters stay with it.
#[test]
fn a_synthesizer_floats_on_when_its_rock_is_gone() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -7.0));
    app.world_mut().entity_mut(ship).insert(Name::new("Owner"));
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.5), 4.0);
    app.update();
    let station = set_test_synthesizer(&mut app, ship).expect("on the rock");
    teleport(&mut app, ship, Vec2::new(-60.0, 0.0));
    stock(&mut app, station, mix(12, 4), 0);
    app.update();
    app.world_mut().despawn(rock);
    for _ in 0..4 {
        app.update();
    }
    let machine = app.world().get::<Machine>(station).unwrap();
    assert_eq!(machine.state, MachineState::Floating);
    assert!(synthesizer(&app, station).is_making());
    let canister = spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(15.0, -6.0), 12);
    run_until(&mut app, 64 * 40, |app| {
        synthesizer(app, station).empty_canisters == 1
    });
    assert!(
        app.world().get_entity(canister).is_err(),
        "brought and emptied"
    );
}

/// It makes fused substance of what its collectors bring and puts it out in the canisters they
/// emptied. Nothing is lost on the way and nothing comes from nowhere.
#[test]
fn a_synthesizer_neither_loses_nor_invents_substances() {
    let (mut app, _, station) = synthesizer_setup();
    speed_up_synthesis(&mut app, 32);
    let units = app.world().resource::<CanisterConfig>().capacity;
    for (index, kind) in [
        SubstanceKind::Brack,
        SubstanceKind::Halcene,
        SubstanceKind::Brack,
        SubstanceKind::Brack,
        SubstanceKind::Morvane,
    ]
    .into_iter()
    .enumerate()
    {
        let away = Rot2::radians(index as f32 * 1.2) * Vec2::new(0.0, 14.0);
        let canister = spawn_pushed_out_canister(&mut app, "Owner", away, units);
        let mut canister = app.world_mut().get_mut::<Canister>(canister).unwrap();
        canister.substances = Substances::of(kind, units);
    }
    app.update();
    let before = substances_as_ingredients(&mut app);
    let made = (units * 3 / 6).min(units / 2);
    let output = |app: &mut App| -> u32 {
        moored_output(app, station)
            .iter()
            .map(|substances| substances.units())
            .sum()
    };
    for _ in 0..64 * 90 {
        app.update();
        assert_eq!(substances_as_ingredients(&mut app), before);
        if output(&mut app) == made {
            break;
        }
    }
    assert_eq!(output(&mut app), made);
    let left_outside: Vec<Substances> = canisters(&mut app)
        .iter()
        .map(|(_, canister)| canister.substances)
        .filter(|substances| substances.units_of(SubstanceKind::Fused) == 0)
        .collect();
    assert_eq!(
        left_outside,
        [Substances::of(SubstanceKind::Morvane, units)]
    );
}

/// A unit takes as long as its recipe says, and starts right after the last one.
#[test]
fn a_synthesizer_makes_a_unit_at_a_time() {
    let (mut app, _, station) = synthesizer_setup();
    let recipe = synthesis_recipe(&app);
    stock(&mut app, station, mix(13, 5), 1);
    app.update();
    assert!(synthesizer(&app, station).is_making());
    assert_eq!(synthesizer(&app, station).store, mix(7, 3));
    let started = tick(&app);
    run_until(&mut app, recipe.ticks * 3, |app| {
        !synthesizer(app, station).is_making()
    });
    let ticks = (tick(&app) - started) as u32;
    assert!(ticks.abs_diff(recipe.ticks * 2) <= 2, "{ticks}");
    assert_eq!(
        synthesizer(&app, station).core,
        SynthesisCore::Idle(IdleCore::LacksIngredients)
    );
    assert_eq!(synthesizer(&app, station).store, mix(1, 1));
    assert_eq!(
        moored_output(&mut app, station),
        [Substances::of(SubstanceKind::Fused, 2)]
    );
}

/// Finished substance waits for a canister, and an empty one brought by hand will do. With every
/// berth full it waits for one of those.
#[test]
fn a_synthesizer_waits_for_an_empty_canister_and_a_berth() {
    let (mut app, _, station) = synthesizer_setup();
    speed_up_synthesis(&mut app, 4);
    let idle = |app: &App, why| synthesizer(app, station).core == SynthesisCore::Idle(why);
    stock(&mut app, station, mix(6, 2), 0);
    run_until(&mut app, 16, |app| idle(app, IdleCore::LacksCanister));
    assert!(idle(&app, IdleCore::LacksCanister));
    spawn_loose_canister(&mut app, Vec2::new(-5.0, 0.0), 0);
    run_until(&mut app, 64 * 12, |app| {
        idle(app, IdleCore::LacksIngredients)
    });
    assert_eq!(moored_output(&mut app, station).len(), 1);

    let mut config = app.world_mut().resource_mut::<SynthesizerConfig>();
    config.output_canister_units = 1;
    stock(&mut app, station, mix(30, 10), 9);
    run_until(&mut app, 64, |app| idle(app, IdleCore::BerthsFull));
    assert!(idle(&app, IdleCore::BerthsFull));
    let full = moored_output(&mut app, station);
    assert_eq!(full, vec![Substances::of(SubstanceKind::Fused, 1); 4]);
}

/// Any canister with an ingredient that is let go beside the left flank is taken in, but not a
/// rival's, and what it has no use for stays outside.
#[test]
fn a_synthesizer_takes_in_canisters_brought_by_hand() {
    let (mut app, _, station) = synthesizer_setup();
    let brought = spawn_loose_canister(&mut app, Vec2::new(-5.5, -1.0), 9);
    run_until(&mut app, 64 * 12, |app| {
        app.world().get_entity(brought).is_err()
    });
    assert!(app.world().get_entity(brought).is_err(), "emptied");
    assert_eq!(synthesizer(&app, station).store, brack(9));

    let rivals = spawn_pushed_out_canister(&mut app, "Rival", Vec2::new(-5.5, -1.0), 9);
    let useless = spawn_loose_canister(&mut app, Vec2::new(-5.5, 2.0), 0);
    app.world_mut()
        .get_mut::<Canister>(useless)
        .unwrap()
        .substances = Substances::of(SubstanceKind::Morvane, 9);
    for _ in 0..64 * 3 {
        app.update();
    }
    for canister in [rivals, useless] {
        assert_eq!(custody(&app, canister).berth(), None);
    }
}

/// On a ship's beam it takes ingredients from the hold as far as there is room and gives back
/// what is in its store. It starts nothing new meanwhile, or it could never be emptied.
#[test]
fn a_synthesizer_is_filled_and_emptied_by_hand() {
    let (mut app, ship, station) = synthesizer_setup();
    let capacity = app
        .world()
        .resource::<SynthesizerConfig>()
        .capacity(SubstanceKind::Halcene);
    stock(&mut app, station, mix(0, capacity - 3), 0);
    load_substances(&mut app, ship, 10);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .add_substances(
            Substances::of(SubstanceKind::Halcene, 5),
            &HoldConfig::default(),
        );
    teleport(&mut app, ship, Vec2::new(0.0, -9.0));
    app.update();
    let before = substances_as_ingredients(&mut app);
    hold_beam(&mut app, ship, Vec2::Y, true);
    run_until(&mut app, 64, |app| beam_target(app, ship) == Some(station));
    let canister = CarriedCanister::Towed(station);
    let transfer = |app: &mut App, action: InventoryAction, store: Substances| {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            aim: Vec2::Y,
            beam: true,
            inventory: Some(action),
            ..default()
        });
        run_until(app, 64 * 20, |app| synthesizer(app, station).store == store);
        // No more than that goes over.
        run_ticks(app, 64);
        assert_eq!(synthesizer(app, station).store, store);
    };
    for (kind, store) in [
        (SubstanceKind::Brack, mix(10, capacity - 3)),
        (SubstanceKind::Halcene, mix(10, capacity)),
    ] {
        let fill = InventoryAction::FillCanister { canister, kind };
        transfer(&mut app, fill, store);
    }
    assert_eq!(
        synthesizer(&app, station).core,
        SynthesisCore::Idle(IdleCore::OnBeam)
    );
    let kind = SubstanceKind::Brack;
    let empty = InventoryAction::EmptyCanister { canister, kind };
    transfer(&mut app, empty, mix(0, capacity));
    assert_eq!(substances_as_ingredients(&mut app), before);
}

/// It is packed up only once there is nothing in it.
#[test]
fn a_synthesizer_is_packed_up_empty() {
    let (mut app, ship, station) = synthesizer_setup();
    stock(&mut app, station, mix(3, 0), 0);
    teleport(&mut app, ship, Vec2::new(0.0, -9.0));
    set_velocity(&mut app, ship, Vec2::ZERO);
    let ticks = app.world().resource::<MachineConfig>().pack_ticks;
    assert_eq!(pack_up(&mut app, ship, station, ticks + 5), None);
    stock(&mut app, station, Substances::NONE, 0);
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    app.update();
    assert!(pack_up(&mut app, ship, station, ticks + 5).is_some());
    app.update();
    assert_eq!(item_count(&app, ship, ItemKind::Synthesizer), 1);
    assert_eq!(collectors(&mut app), []);
}

/// Shot apart it spills its store and what the core works on, and lets its canisters go.
#[test]
fn a_synthesizer_destroyed_spills_all_it_holds() {
    let (mut app, _, station) = synthesizer_setup();
    stock(&mut app, station, mix(9, 4), 1);
    app.update();
    assert!(synthesizer(&app, station).is_making());
    let before = substances_as_ingredients(&mut app);
    hit(&mut app, station, 1e4);
    for _ in 0..4 {
        app.update();
    }
    assert!(app.world().get_entity(station).is_err());
    assert_eq!(substances_as_ingredients(&mut app), before);
    assert_eq!(collectors(&mut app), []);
}

/// It is heard and lit only while its core works.
#[test]
fn a_synthesizer_is_loud_and_lit_while_it_works() {
    let (mut app, ship, station) = synthesizer_setup();
    let shows = |app: &App| {
        let machine = app.world().get::<Machine>(station).unwrap();
        kyper_sim::machine::makes_itself_known(machine, Some(synthesizer(app, station)))
    };
    let is_heard = |app: &App| {
        let now = SimTick(tick(app));
        app.world()
            .resource::<Noises>()
            .heard_last_tick(ship, Vec2::new(-30.0, 0.0), &Sight::default(), now)
            .is_some_and(|noise| noise.source == station)
    };
    app.update();
    assert!(!shows(&app) && !is_heard(&app));
    stock(&mut app, station, mix(6, 2), 1);
    for _ in 0..3 {
        app.update();
    }
    assert!(shows(&app) && is_heard(&app));
}
