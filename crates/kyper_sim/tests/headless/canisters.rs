//! Substances and canisters on their way into and out of holds.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// A chunk of substances is taken like an item: neither drawn in nor collected on contact, but
/// with a press while the beam holds it, near the ship or far off.
#[test]
fn substances_are_taken_with_the_beam_only() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let start = Vec2::new(5.0, 3.0);
    let far = spawn_test_pickup(&mut app, start, test_substances(4));
    let near = spawn_test_pickup(&mut app, Vec2::new(0.0, 1.0), test_substances(3));
    run_ticks(&mut app, 64 * 2);
    assert_eq!(held_substances(&app, ship), 0, "touching it takes nothing");
    assert!(pos(&app, far).distance(start) < 0.1, "it isn't drawn in");

    for (pickup, held) in [(near, 3), (far, 7)] {
        beam_pickup(&mut app, ship, pickup);
        tap_take(&mut app, ship, pickup);
        run_until(&mut app, 64, |app| app.world().get_entity(pickup).is_err());
        assert_eq!(held_substances(&app, ship), held);
    }
}

/// As many units of a chunk go in as the hold has room for, close by or pulled in from afar; the
/// rest stays loose, and a full hold takes none.
#[test]
fn a_chunk_that_does_not_fit_goes_in_in_part() {
    for distance in [3.0, 20.0] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let chunk = spawn_test_pickup(&mut app, Vec2::new(0.0, distance), test_substances(10));
        app.update();
        let capacity = substance_capacity(&app, ship);
        load_substances(&mut app, ship, capacity - 4);
        beam_pickup(&mut app, ship, chunk);
        tap_take(&mut app, ship, chunk);
        run_ticks(&mut app, 64);
        assert_eq!(held_substances(&app, ship), capacity, "from {distance} m");
        assert_eq!(units_in(&app, chunk), 6, "from {distance} m");

        beam_pickup(&mut app, ship, chunk);
        tap_take(&mut app, ship, chunk);
        run_ticks(&mut app, 64);
        assert_eq!(units_in(&app, chunk), 6, "no room, from {distance} m");

        load_substances(&mut app, ship, 0);
        beam_pickup(&mut app, ship, chunk);
        tap_take(&mut app, ship, chunk);
        run_ticks(&mut app, 64);
        assert_eq!(held_substances(&app, ship), 6, "from {distance} m");
        assert!(app.world().get_entity(chunk).is_err());
    }
}

/// A client predicts what goes into its hold, but leaves the chunk to the server.
#[test]
fn a_client_does_not_take_units_off_a_chunk() {
    let mut app = client_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let chunk = spawn_test_pickup(&mut app, Vec2::new(0.0, 3.0), test_substances(10));
    app.update();
    let capacity = substance_capacity(&app, ship);
    load_substances(&mut app, ship, capacity - 4);
    beam_pickup(&mut app, ship, chunk);
    tap_take(&mut app, ship, chunk);
    assert_eq!(held_substances(&app, ship), capacity);
    assert_eq!(units_in(&app, chunk), 10);
    assert_eq!(
        app.world().get::<PickupState>(chunk),
        Some(&PickupState::Loose)
    );
}

/// A destroyed ship's substances come out in canisters, as many as they fill (the most
/// valuable first), not as a cloud of single substances.
#[test]
fn ship_death_drops_cargo_in_canisters() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let mut substances = brack(100);
    substances.add(Substances::of(SubstanceKind::Halcene, 30));
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(substances);
    destroy_ship(&mut app, ship);
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances().units(),
        0
    );
    assert_eq!(loose_units(&mut app), 0, "no single substances");
    let capacity = app.world().resource::<CanisterConfig>().capacity;
    let mut loads: Vec<Substances> = canisters(&mut app)
        .into_iter()
        .map(|(_, canister)| canister.substances)
        .collect();
    loads.sort_by_key(|load| std::cmp::Reverse(load.units()));
    let mut first = Substances::of(SubstanceKind::Halcene, 30);
    first.add(brack(capacity - 30));
    assert_eq!(loads, [first, brack(130 - capacity)]);
}

/// With a canister on the beam, holding fill moves substances of a kind from the hold into
/// it, which lightens the ship, and holding empty moves them back; the beam alone moves
/// nothing.
#[test]
fn filling_and_emptying_a_held_canister_moves_substances_both_ways() {
    use avian2d::prelude::Mass;
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let canister = spawn_loose_canister(&mut app, Vec2::new(0.0, 5.0), 0);
    app.update();
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(30));
    let hold = |inventory| ShipInput {
        beam: true,
        aim: Vec2::Y,
        inventory,
        ..default()
    };
    let fill = Some(InventoryAction::FillCanister {
        canister: CarriedCanister::Towed(canister),
        kind: SubstanceKind::Brack,
    });
    let empty = Some(InventoryAction::EmptyCanister {
        canister: CarriedCanister::Towed(canister),
        kind: SubstanceKind::Brack,
    });
    app.world_mut().entity_mut(ship).insert(hold(None));
    run_until(&mut app, 64, |app| {
        app.world().get::<TractorBeam>(ship).unwrap().target() == Some(canister)
    });
    assert_eq!(
        app.world().get::<TractorBeam>(ship).unwrap().target(),
        Some(canister)
    );
    for _ in 0..64 {
        app.update();
    }
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances().units(),
        30,
        "the beam alone moves nothing"
    );
    let loaded_mass = app.world().get::<Mass>(ship).unwrap().0;

    app.world_mut().entity_mut(ship).insert(hold(fill));
    let fill_ticks = app.world().resource::<CanisterConfig>().fill_ticks;
    for _ in 0..fill_ticks * 10 {
        app.update();
    }
    let units = app
        .world()
        .get::<Canister>(canister)
        .unwrap()
        .substances
        .units();
    let cargo = app.world().get::<Hold>(ship).unwrap().substances().units();
    assert!((9..=11).contains(&units), "about ten units in: {units}");
    assert_eq!(cargo + units, 30, "what leaves the hold goes in");
    assert!(
        app.world().get::<Mass>(ship).unwrap().0 < loaded_mass,
        "the ship is lighter"
    );

    // Until the canister is full.
    let capacity = app.world().resource::<CanisterConfig>().capacity;
    app.world_mut()
        .get_mut::<Canister>(canister)
        .unwrap()
        .substances = brack(capacity - 2);
    for _ in 0..fill_ticks * 10 {
        app.update();
    }
    assert_eq!(
        app.world()
            .get::<Canister>(canister)
            .unwrap()
            .substances
            .units(),
        capacity
    );
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances().units(),
        cargo - 2
    );

    // Emptying moves them back, until the hold is full.
    let hold_capacity = substance_capacity(&app, ship);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(hold_capacity - 5));
    app.world_mut().entity_mut(ship).insert(hold(empty));
    for _ in 0..fill_ticks * 10 {
        app.update();
    }
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances().units(),
        hold_capacity
    );
    assert_eq!(
        app.world()
            .get::<Canister>(canister)
            .unwrap()
            .substances
            .units(),
        capacity - 5
    );
}

/// The transfer buttons do nothing without a canister on the beam.
#[test]
fn the_transfer_buttons_need_a_canister_on_the_beam() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let canister = spawn_loose_canister(&mut app, Vec2::new(6.0, 0.0), 10);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.0), 1.5);
    app.update();
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(20));
    // The beam on a rock, then on nothing.
    let kind = SubstanceKind::Brack;
    let towed = CarriedCanister::Towed(canister);
    for (beam, inventory) in [
        (
            true,
            InventoryAction::FillCanister {
                canister: towed,
                kind,
            },
        ),
        (
            false,
            InventoryAction::EmptyCanister {
                canister: towed,
                kind,
            },
        ),
        (
            false,
            InventoryAction::FillCanister {
                canister: towed,
                kind,
            },
        ),
    ] {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            beam,
            aim: Vec2::Y,
            inventory: Some(inventory),
            ..default()
        });
        for _ in 0..64 {
            app.update();
        }
    }
    assert!(app.world().get_entity(rock).is_ok());
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances().units(),
        20
    );
    assert_eq!(
        app.world()
            .get::<Canister>(canister)
            .unwrap()
            .substances
            .units(),
        10
    );
}
