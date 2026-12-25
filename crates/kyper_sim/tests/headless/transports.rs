//! Evac transports: the call, the lane, docking, and being shot at.

use bevy::prelude::*;
use kyper_sim::arena::{ArenaConfig, ArenaPart, GridCell};
use kyper_sim::health::DamageKind;
use kyper_sim::prelude::*;

use crate::common::*;

/// Holds `ship`'s beacon, in an extraction zone round it, until its transport is called, and
/// returns the transport, its lane and its warp tick.
fn call_transport(app: &mut App, ship: Entity) -> (Entity, Lane, u64) {
    let at = pos(app, ship);
    spawn_test_zone(app, at);
    let hold = app.world().resource::<TransportConfig>().beacon_hold_ticks;
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beacon: true,
        ..default()
    });
    run_until(app, hold * 2, |app| {
        transports(app)
            .iter()
            .any(|(_, transport)| transport.caller == ship)
    });
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    let (entity, transport) = transports(app)
        .into_iter()
        .find(|(_, transport)| transport.caller == ship)
        .unwrap();
    let TransportState::WarpingIn { lane, warp_tick } = transport.state else {
        panic!("a new transport warps in: {:?}", transport.state);
    };
    (entity, lane, warp_tick)
}

fn collides(app: &App, entity: Entity) -> bool {
    app.world()
        .get::<avian2d::prelude::ColliderDisabled>(entity)
        .is_none()
}

#[test]
fn holding_the_beacon_calls_one_transport_per_ship() {
    let mut app = small_arena_app();
    let a = spawn_test_ship(&mut app, Vec2::new(5.0, 10.0));
    let b = spawn_test_ship(&mut app, Vec2::new(15.0, 10.0));
    spawn_test_zone(&mut app, Vec2::new(10.0, 10.0));
    let hold = app.world().resource::<TransportConfig>().beacon_hold_ticks;
    app.world_mut().entity_mut(a).insert(ShipInput {
        beacon: true,
        ..default()
    });
    for _ in 0..hold / 2 {
        app.update();
    }
    // A short press does nothing.
    app.world_mut().entity_mut(a).insert(ShipInput::default());
    app.update();
    assert!(transports(&mut app).is_empty());

    app.world_mut().entity_mut(a).insert(ShipInput {
        beacon: true,
        ..default()
    });
    app.world_mut().entity_mut(b).insert(ShipInput {
        beacon: true,
        ..default()
    });
    run_until(&mut app, hold * 2, |app| transports(app).len() == 2);
    let mut callers: Vec<Entity> = transports(&mut app)
        .iter()
        .map(|(_, transport)| transport.caller)
        .collect();
    callers.sort();
    let mut expected = vec![a, b];
    expected.sort();
    assert_eq!(callers, expected, "both ships get their own transport");
    let arena = app.world().resource::<ArenaConfig>().clone();
    for (_, transport) in transports(&mut app) {
        let TransportState::WarpingIn { lane, .. } = transport.state else {
            panic!("a new transport warps in: {:?}", transport.state);
        };
        assert!(
            arena.distance_to_edge(ArenaPart::Whole, lane.start).abs() < 0.1,
            "the lane starts at the arena edge: {lane:?}"
        );
    }
    // Keep holding: neither ship gets a second one while its first is on the way.
    for _ in 0..hold * 2 {
        app.update();
    }
    assert_eq!(transports(&mut app).len(), 2, "one transport per ship");
}

#[test]
fn the_beacon_only_charges_inside_an_extraction_zone() {
    let mut app = empty_app();
    // The zone spans 0 to 50 m on both axes.
    let outside = Vec2::new(GridCell::SIZE + 5.0, 25.0);
    let inside = Vec2::new(GridCell::SIZE - 5.0, 25.0);
    spawn_test_zone(&mut app, inside);
    let ship = spawn_test_ship(&mut app, outside);
    let hold = app.world().resource::<TransportConfig>().beacon_hold_ticks;
    let charge = |app: &App| app.world().get::<BeaconCharge>(ship).unwrap().held_ticks;
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beacon: true,
        ..default()
    });
    for _ in 0..hold * 2 {
        app.update();
    }
    assert!(transports(&mut app).is_empty(), "no call outside a zone");
    assert_eq!(charge(&app), 0);

    // Inside, it charges; leaving the zone while holding starts over.
    teleport(&mut app, ship, inside);
    for _ in 0..hold / 2 {
        app.update();
    }
    assert!(charge(&app) > 0);
    teleport(&mut app, ship, outside);
    app.update();
    assert_eq!(charge(&app), 0, "leaving the zone drops the charge");

    teleport(&mut app, ship, inside);
    run_until(&mut app, hold * 2, |app| !transports(app).is_empty());
    assert_eq!(transports(&mut app).len(), 1, "inside a zone it calls");
}

/// A press that lets go with the beam button held.
fn press_let_go_of_transport(app: &mut App, ship: Entity) {
    let held = |let_go| ShipInput {
        beam: true,
        let_go,
        ..default()
    };
    app.world_mut().entity_mut(ship).insert(held(true));
    app.update();
    app.world_mut().entity_mut(ship).insert(held(false));
    app.update();
}

/// Runs until the arms start to close on the ship.
fn run_until_gripping(app: &mut App, transport: Entity) {
    let gripping = |app: &mut App| {
        matches!(
            transport_state(app, transport),
            TransportState::Docking {
                stage: DockingStage::Gripping { .. },
                ..
            }
        )
    };
    run_until(app, 64 * 9, gripping);
    assert!(gripping(app), "{:?}", transport_state(app, transport));
}

#[test]
fn a_caller_docks_in_stages_and_banks_once_the_transport_leaves() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(4.0, -14.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    load_substances(&mut app, ship, 7);
    start_docking(&mut app, ship, transport);
    run_until_gripping(&mut app, transport);
    assert!(!is_aboard(&app, ship));

    run_until(&mut app, 64 * 2, |app| is_aboard(app, ship));
    assert!(is_aboard(&app, ship));
    assert_eq!(load(&app, transport), 7);
    assert!(matches!(
        transport_state(&app, transport),
        TransportState::Berthing { .. }
    ));
    let gripped_at = pos(&app, ship);
    run_until(&mut app, 64 * 3, |app| {
        matches!(
            transport_state(app, transport),
            TransportState::Departing { .. }
        )
    });
    let pulled = gripped_at.distance(pos(&app, ship));
    assert!(pulled > 1.0, "the arms pull it into the berth: {pulled}");
    let extracted = |app: &App| {
        let haul = app.world().get::<Haul>(ship).unwrap();
        haul.extracted.substances.units()
    };
    assert_eq!(extracted(&app), 0, "not banked before it leaves");

    for _ in 0..64 {
        app.update();
    }
    let behind = pos(&app, transport) - pos(&app, ship);
    let nose_out = behind.normalize().dot(heading(&app, transport));
    assert!(nose_out > 0.99, "it rides along behind: {behind}");
    run_until(&mut app, 64 * 20, |app| {
        app.world().get_entity(transport).is_err()
    });
    assert!(matches!(
        app.world().get::<ShipInactive>(ship),
        Some(ShipInactive::Extracted { banked, .. }) if banked.units() == 7
    ));
    assert_eq!(extracted(&app), 7);
}

/// From beside the hull or facing away, with long and short ships, engines or not, the winch
/// brings a ship in without ramming the transport.
#[test]
fn the_winch_reels_in_any_ship_from_any_side() {
    for (fitting, at, turned, engines) in [
        (StockFitting::Heavy, Vec2::new(-12.0, 0.0), 1.0, true),
        (StockFitting::Heavy, Vec2::new(0.0, -20.0), 3.0, true),
        (StockFitting::Heavy, Vec2::new(9.0, -9.0), -2.0, false),
    ] {
        let mut app = small_arena_app();
        let ship = spawn_test_ship_of(&mut app, fitting.fitting(), at);
        let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
        app.update();
        app.world_mut()
            .get_mut::<avian2d::prelude::Rotation>(ship)
            .unwrap()
            .clone_from(&avian2d::prelude::Rotation::radians(turned));
        if !engines {
            *app.world_mut().get_mut::<ShipOutput>(ship).unwrap() = ShipOutput::default();
        }
        let health = app.world().get::<Health>(ship).unwrap().current;
        start_docking(&mut app, ship, transport);
        run_until(&mut app, 64 * 10, |app| is_aboard(app, ship));
        assert!(
            is_aboard(&app, ship),
            "from {at}: {:?}",
            transport_state(&app, transport)
        );
        assert_eq!(app.world().get::<Health>(ship).unwrap().current, health);
    }
}

#[test]
fn docking_takes_the_callers_beam_on_the_stern() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -14.0));
    let rival = spawn_test_ship(&mut app, Vec2::new(6.0, -14.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    app.update();
    let config = app.world().resource::<TransportConfig>().clone();
    let refusal = |app: &App, ship: Entity| {
        dock_spot(
            &config,
            ship,
            app.world().get::<TractorBeam>(ship).unwrap(),
            |target| app.world().get::<Transport>(target),
        )
        .err()
    };
    assert_eq!(refusal(&app, ship), Some(DockRefusal::NoTransportOnBeam));
    press_attach(&mut app, ship);
    let flank = Vec2::new(config.half_size.x, 0.0);
    beam_transport(&mut app, ship, transport, flank);
    assert_eq!(refusal(&app, ship), Some(DockRefusal::NotTheStern));
    press_attach(&mut app, ship);
    beam_transport(&mut app, rival, transport, config.winch());
    assert_eq!(refusal(&app, rival), Some(DockRefusal::NotTheCaller));
    press_attach(&mut app, rival);
    assert!(matches!(
        transport_state(&app, transport),
        TransportState::Waiting { .. }
    ));
    app.world_mut()
        .get_mut::<Transport>(transport)
        .unwrap()
        .state = TransportState::Hauling {
        course: Course::Holding,
    };
    beam_transport(&mut app, ship, transport, config.winch());
    assert_eq!(refusal(&app, ship), Some(DockRefusal::NotWaiting));
}

/// A transport is kinematic: a rope to it is as firm as one to a heavy rock, so its caller
/// can pull at full thrust without snapping it.
#[test]
fn a_beam_on_a_transport_holds_at_full_thrust() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let transport = spawn_test_transport(&mut app, ship, Vec2::new(0.0, 25.0));
    app.update();
    let transport_start = pos(&app, transport);
    let stern = app.world().resource::<TransportConfig>().winch();
    beam_transport(&mut app, ship, transport, stern);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        steering: Steering::Absolute { thrust: -Vec2::Y },
        ..default()
    });

    let mut most_stretch = f32::NEG_INFINITY;
    for _ in 0..64 * 5 {
        app.update();
        let beam = *app.world().get::<TractorBeam>(ship).unwrap();
        let TractorBeam::Attached {
            target,
            local_anchor,
            pull: BeamPull::Rope { length },
            ..
        } = beam
        else {
            panic!("the rope should hold: {beam:?} after a stretch of {most_stretch} m");
        };
        assert_eq!(target, transport);
        let anchor = app
            .world()
            .get::<Transform>(transport)
            .unwrap()
            .transform_point(local_anchor.extend(0.0))
            .truncate();
        most_stretch = most_stretch.max(anchor.distance(pos(&app, ship)) - length);
    }
    assert!(
        (0.1..2.0).contains(&most_stretch),
        "the rope should be taut but firm: {most_stretch} m"
    );
    assert!(
        pos(&app, transport).distance(transport_start) < 0.01,
        "the transport doesn't yield"
    );
}

/// Coming close is not enough any more.
#[test]
fn a_ship_beside_its_transport_does_not_dock_by_itself() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -10.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    for _ in 0..128 {
        app.update();
    }
    assert!(app.world().get::<ShipInactive>(ship).is_none());
    assert!(matches!(
        transport_state(&app, transport),
        TransportState::Waiting { .. }
    ));
}

#[test]
fn a_caller_can_let_go_until_the_arms_have_gripped() {
    for gripping in [false, true] {
        let mut app = small_arena_app();
        let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -15.0));
        let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
        start_docking(&mut app, ship, transport);
        if gripping {
            run_until_gripping(&mut app, transport);
        }
        // Attaching once more changes nothing.
        press_attach(&mut app, ship);
        assert!(matches!(
            transport_state(&app, transport),
            TransportState::Docking { .. }
        ));
        press_let_go_of_transport(&mut app, ship);
        assert!(matches!(
            transport_state(&app, transport),
            TransportState::Waiting { .. }
        ));
        for _ in 0..200 {
            app.update();
        }
        assert!(app.world().get::<ShipInactive>(ship).is_none());
        // And it can dock after all.
        app.world_mut()
            .entity_mut(ship)
            .insert((ShipInput::default(), TractorBeam::Idle));
        start_docking(&mut app, ship, transport);
        run_until(&mut app, 64 * 9, |app| is_aboard(app, ship));
        assert!(is_aboard(&app, ship));
    }
}

/// The transport doesn't leave a caller it is taking in; broken off, it is off at once.
#[test]
fn a_transport_out_of_time_still_takes_in_who_is_docking() {
    for lets_go in [false, true] {
        let mut app = small_arena_app();
        let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -15.0));
        let departs_tick = app.world().resource::<SimTick>().0 + 10;
        let transport = spawn_test_transport_in(
            &mut app,
            ship,
            Vec2::ZERO,
            TransportState::Waiting { departs_tick },
        );
        start_docking(&mut app, ship, transport);
        for _ in 0..20 {
            app.update();
        }
        assert!(matches!(
            transport_state(&app, transport),
            TransportState::Docking { .. }
        ));
        if lets_go {
            press_let_go_of_transport(&mut app, ship);
            assert!(matches!(
                transport_state(&app, transport),
                TransportState::LeavingEmpty { .. }
            ));
        } else {
            run_until(&mut app, 64 * 9, |app| is_aboard(app, ship));
            assert!(is_aboard(&app, ship));
        }
    }
}

/// With a rock in the ship's place, the winch gives up and the transport waits on.
#[test]
fn a_blocked_berth_breaks_docking_off() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(9.0, -11.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(-1.5, -12.5), 3.0);
    app.world_mut()
        .entity_mut(rock)
        .insert(avian2d::prelude::RigidBody::Static);
    start_docking(&mut app, ship, transport);
    run_until(&mut app, 64 * 12, |app| {
        !matches!(
            transport_state(app, transport),
            TransportState::Docking { .. }
        )
    });
    assert!(matches!(
        transport_state(&app, transport),
        TransportState::Waiting { .. }
    ));
    assert!(app.world().get::<ShipInactive>(ship).is_none());
    assert_eq!(
        app.world().get::<TractorBeam>(ship).unwrap().docks_with(),
        None
    );
}

#[test]
fn a_ship_destroyed_while_docking_leaves_the_transport_empty() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -15.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    start_docking(&mut app, ship, transport);
    run_until_gripping(&mut app, transport);
    destroy_ship(&mut app, ship);
    assert!(matches!(
        transport_state(&app, transport),
        TransportState::LeavingEmpty { .. }
    ));
}

/// Until the arms have gripped, the ship gets away; from then on it goes down with it.
#[test]
fn a_transport_shot_down_while_docking_takes_only_a_gripped_ship_with_it() {
    for aboard in [false, true] {
        let mut app = small_arena_app();
        let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -15.0));
        let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
        start_docking(&mut app, ship, transport);
        run_until_gripping(&mut app, transport);
        if aboard {
            run_until(&mut app, 64 * 2, |app| is_aboard(app, ship));
        }
        // The first breaks the shield, the second the hull.
        for _ in 0..2 {
            hit(&mut app, transport, 1000.0);
            app.update();
        }
        assert!(app.world().get_entity(transport).is_err());
        let inactive = app.world().get::<ShipInactive>(ship);
        if aboard {
            assert!(matches!(
                inactive,
                Some(ShipInactive::Destroyed {
                    end: ShipEnd::Explosion,
                    ..
                })
            ));
            assert_eq!(count::<Derelict>(&mut app), 0);
        } else {
            assert!(inactive.is_none());
            app.update();
            let beam = app.world().get::<TractorBeam>(ship).unwrap();
            assert_eq!(beam.docks_with(), None);
        }
    }
}

/// Shot down, a transport leaves one break-up, whether it is empty or has a ship aboard.
#[test]
fn a_transport_shot_down_breaks_up_once() {
    for aboard in [false, true] {
        let mut app = small_arena_app();
        let caller = spawn_test_ship(&mut app, Vec2::new(0.0, -30.0));
        let beacon = Vec2::new(5.0, 3.0);
        let state = if aboard {
            app.world_mut()
                .entity_mut(caller)
                .insert(ShipInactive::Aboard);
            TransportState::Departing {
                course: Course::Holding,
            }
        } else {
            TransportState::Waiting {
                departs_tick: u64::MAX,
            }
        };
        let transport = spawn_test_transport_in(&mut app, caller, beacon, state);
        app.update();
        break_shield(&mut app, transport);
        hit(&mut app, transport, 1000.0);
        hit(&mut app, transport, 1000.0);
        app.update();
        assert!(app.world().get_entity(transport).is_err());
        let broken = breakups(&mut app);
        assert_eq!(broken.len(), 1, "aboard: {aboard}");
        assert_eq!(broken[0].0.of, Breakable::Transport);
        assert!(broken[0].1.distance(beacon) < 0.5, "{broken:?}");
        let is_destroyed = matches!(
            app.world().get::<ShipInactive>(caller),
            Some(ShipInactive::Destroyed { .. })
        );
        assert_eq!(is_destroyed, aboard);
    }
}

/// A shot at the ship in the arms hits the transport.
#[test]
fn the_ship_in_the_arms_is_part_of_the_transport() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -15.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    start_docking(&mut app, ship, transport);
    run_until(&mut app, 64 * 9, |app| is_aboard(app, ship));
    for _ in 0..3 {
        app.update();
    }
    use avian2d::prelude::{Collider, Rotation};
    let covered = app
        .world()
        .get::<Collider>(transport)
        .unwrap()
        .contains_point(
            pos(&app, transport),
            Rotation::radians(heading(&app, transport).to_angle() - std::f32::consts::FRAC_PI_2),
            pos(&app, ship),
        );
    assert!(covered);
}

/// At the beacon it already points to where it leaves, and with something in the way it stops
/// short of it instead of shoving it.
#[test]
fn a_waiting_transport_turns_towards_its_way_out_without_shoving() {
    for blocked in [false, true] {
        let mut app = small_arena_app();
        let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -35.0));
        // The edge at -Y is the nearest; it faces +Y.
        let transport = spawn_test_transport(&mut app, ship, Vec2::new(5.0, -20.0));
        let rocks = if blocked {
            [Vec2::new(0.0, -13.0), Vec2::new(10.0, -13.0)]
                .map(|at| spawn_test_asteroid(&mut app, at, 1.5))
                .to_vec()
        } else {
            Vec::new()
        };
        app.update();
        let outward = {
            let arena = app.world().resource::<ArenaConfig>();
            *arena.nearest_edge(Vec2::new(5.0, -20.0)).outward
        };
        let before: Vec<Vec2> = rocks.iter().map(|&rock| pos(&app, rock)).collect();
        let mut fastest = 0.0_f32;
        // Free to turn, it is nearly round by the time the blocked one is let off.
        let secs = if blocked { 7 } else { 11 };
        for _ in 0..64 * secs {
            let was = heading(&app, transport);
            app.update();
            fastest = fastest.max(was.angle_to(heading(&app, transport)).abs() * 64.0);
        }
        let config = app.world().resource::<TransportConfig>();
        assert!(fastest <= config.waiting_turn_rate * 1.05, "{fastest}");
        let off = heading(&app, transport).angle_to(outward).abs();
        if blocked {
            assert!(off > 1.0, "it has no room to turn: {off}");
        } else {
            assert!(off < 0.02, "it points out: {off}");
        }
        for (&rock, before) in rocks.iter().zip(before) {
            assert!(pos(&app, rock).distance(before) < 0.05, "it shoves nothing");
        }
    }
}

/// A waiting transport draws in a loose canister a few metres off its hull and takes its
/// units aboard; one further out stays where it is.
#[test]
fn a_waiting_transport_collects_canisters_in_range() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(-15.0, 0.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    stow(&mut app, transport, 5);
    // The hull is 2.5 m to either side of the centre.
    let near = spawn_loose_canister(&mut app, Vec2::new(6.5, 0.0), 12);
    let far = spawn_loose_canister(&mut app, Vec2::new(0.0, 16.0), 3);
    app.update();
    run_until(&mut app, 64 * 4, |app| {
        app.world().get_entity(near).is_err()
    });
    assert!(
        app.world().get_entity(near).is_err(),
        "the near canister goes aboard"
    );
    assert_eq!(
        app.world()
            .get::<Transport>(transport)
            .unwrap()
            .load()
            .units(),
        5 + 12
    );
    assert!(app.world().get_entity(far).is_ok());
    assert!(
        pos(&app, far).distance(Vec2::new(0.0, 16.0)) < 0.1,
        "the far one isn't pulled"
    );
}

/// Canisters count towards the load: one can fill a transport, which waits on. It takes
/// only what fits, the most valuable first; the canister stays outside with the rest.
#[test]
fn a_canister_fills_a_transport_which_leaves_the_rest() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(-15.0, 0.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    let capacity = app.world().resource::<TransportConfig>().capacity();
    stow(&mut app, transport, capacity - 10);
    let canister = spawn_loose_canister(&mut app, Vec2::new(4.0, 0.0), 30);
    app.world_mut()
        .get_mut::<Canister>(canister)
        .unwrap()
        .substances
        .add(Substances::of(SubstanceKind::Morvane, 4));
    app.update();
    run_until(&mut app, 64 * 4, |app| load(app, transport) >= capacity);
    for _ in 0..64 {
        app.update();
    }
    assert!(matches!(
        transport_state(&app, transport),
        TransportState::Waiting { .. }
    ));
    let aboard = app.world().get::<Transport>(transport).unwrap().load();
    assert_eq!(aboard.units(), capacity, "only what fits goes aboard");
    assert_eq!(aboard.units_of(SubstanceKind::Morvane), 4);
    let left = app.world().get::<Canister>(canister).unwrap().substances;
    assert_eq!(left, brack(24), "the rest stays in the canister");
}

/// A full transport no longer draws canisters in, but it waits on, and what the ship that
/// docks has in its hold and on its mounts goes along on top.
#[test]
fn a_full_transport_takes_its_caller_but_no_more_canisters() {
    let mut app = small_arena_app();
    let transport_at = Vec2::ZERO;
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -14.0));
    let transport = spawn_test_transport(&mut app, ship, transport_at);
    let capacity = app.world().resource::<TransportConfig>().capacity();
    stow(&mut app, transport, capacity);
    let canister = spawn_loose_canister(&mut app, Vec2::new(5.0, 3.0), 12);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(50));
    app.update();
    mount_canister(&mut app, ship, 0, 40);
    for _ in 0..64 * 3 {
        app.update();
    }
    assert!(
        pos(&app, canister).distance(Vec2::new(5.0, 3.0)) < 0.1,
        "it isn't drawn in"
    );
    assert!(matches!(
        transport_state(&app, transport),
        TransportState::Waiting { .. }
    ));

    start_docking(&mut app, ship, transport);
    run_until(&mut app, 64 * 15, |app| {
        matches!(
            transport_state(app, transport),
            TransportState::Berthing { .. }
        )
    });
    assert_eq!(load(&app, transport), capacity + 50 + 40);
    assert!(app.world().get_entity(canister).is_ok());
}

/// A player can send canisters off without docking, and call the next
/// transport for more, as often as they like.
#[test]
fn a_player_sends_canisters_off_again_and_again() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    for trip in 1..=2 {
        let (transport, _, warp_tick) = call_transport(&mut app, ship);
        // Out of the lane, which would hurt the ship.
        teleport(&mut app, ship, Vec2::new(-12.0, 0.0));
        run_until(&mut app, 64 * 10, |app| tick(app) > warp_tick);
        assert!(matches!(
            transport_state(&app, transport),
            TransportState::Waiting { .. }
        ));
        let beside = pos(&app, transport) + Vec2::new(5.0, 0.0);
        let canister = spawn_loose_canister(&mut app, beside, 20);
        run_until(&mut app, 64 * 60, |app| {
            app.world().get_entity(transport).is_err()
        });
        assert!(app.world().get_entity(canister).is_err());
        let banked = app.world().get::<Haul>(ship).unwrap().extracted.substances;
        assert_eq!(banked, brack(20 * trip), "banked on trip {trip}");
        assert!(
            app.world().get::<ShipInactive>(ship).is_none(),
            "the player goes on"
        );
        teleport(&mut app, ship, Vec2::ZERO);
        app.update();
    }
    assert_eq!(match_state(&app), MatchState::Running);
}

/// Any transport takes any canister: one towed to a rival's waiting transport is banked
/// for that rival, once it leaves without its caller docking.
#[test]
fn a_waiting_transport_banks_a_towed_canister_for_its_caller() {
    let mut app = small_arena_app();
    let caller = spawn_test_ship(&mut app, Vec2::new(-15.0, 0.0));
    let rival = spawn_test_ship(&mut app, Vec2::new(12.0, 0.0));
    let transport = spawn_test_transport(&mut app, caller, Vec2::ZERO);
    let canister = spawn_loose_canister(&mut app, Vec2::new(9.0, 0.0), 8);
    app.update();
    // The rival tows the canister towards the transport.
    app.world_mut().entity_mut(rival).insert((
        TractorBeam::Attached {
            target: canister,
            local_anchor: Vec2::ZERO,
            pull: BeamPull::Rope { length: 3.0 },
            tension: 0.0,
        },
        ShipInput {
            beam: true,
            steering: Steering::Absolute {
                thrust: Vec2::NEG_X * 0.3,
            },
            ..default()
        },
    ));
    run_until(&mut app, 64 * 6, |app| {
        app.world().get_entity(canister).is_err()
    });
    assert!(
        app.world().get_entity(canister).is_err(),
        "the canister goes aboard"
    );
    assert!(matches!(
        app.world().get::<Transport>(transport).unwrap().state,
        TransportState::Waiting { .. }
    ));
    assert_eq!(
        app.world()
            .get::<Transport>(transport)
            .unwrap()
            .load()
            .units(),
        8
    );

    // The caller never docks: it leaves with the canister's units, banked for the caller.
    app.world_mut()
        .get_mut::<Transport>(transport)
        .unwrap()
        .state = TransportState::Waiting {
        departs_tick: tick(&app),
    };
    run_until(&mut app, 64 * 20, |app| {
        app.world().get_entity(transport).is_err()
    });
    assert!(
        app.world().get_entity(transport).is_err(),
        "transport should leave the arena"
    );
    assert_eq!(
        app.world()
            .get::<Haul>(caller)
            .unwrap()
            .extracted
            .substances
            .units(),
        8
    );
    assert_eq!(
        app.world()
            .get::<Haul>(rival)
            .unwrap()
            .extracted
            .substances
            .units(),
        0
    );
    assert!(
        app.world().get::<ShipInactive>(caller).is_none(),
        "the caller stays in the arena"
    );
}

/// Bolts at a transport land on its shield, not its hull.
#[test]
fn a_transport_shield_takes_the_shots_before_its_hull() {
    let mut app = small_arena_app();
    let caller = spawn_test_ship(&mut app, Vec2::new(-20.0, 0.0));
    let shooter = spawn_test_ship(&mut app, Vec2::new(0.0, -15.0));
    fit_weapon(&mut app, shooter, WeaponKind::Cannon);
    let transport = spawn_test_transport(&mut app, caller, Vec2::ZERO);
    app.update();
    app.world_mut().entity_mut(shooter).insert(ShipInput {
        fire: true,
        ..default()
    });
    let mut surfaces = Vec::new();
    for _ in 0..64 {
        app.update();
        surfaces.extend(hit_surfaces(&mut app, transport));
    }
    let config = app.world().resource::<TransportConfig>().clone();
    assert!(shield(&app, transport) < config.max_shield, "the shots hit");
    assert_eq!(
        health(&app, transport),
        config.max_health,
        "the hull is behind the shield"
    );
    assert!(
        !surfaces.is_empty()
            && surfaces
                .iter()
                .all(|&surface| surface == HitSurface::Shield),
        "{surfaces:?}"
    );
}

/// The shield takes every hit until it breaks; only then the hull behind it goes down,
/// and the load spills, the caller aboard with it.
#[test]
fn shooting_down_a_departing_transport_spills_its_load() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    app.update();
    app.world_mut()
        .get_mut::<Transport>(transport)
        .unwrap()
        .state = TransportState::Departing {
        course: Course::Holding,
    };
    stow(&mut app, transport, 9);
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInactive::Aboard);
    app.update();

    let config = app.world().resource::<TransportConfig>().clone();
    let bolt = app.world().resource::<CannonConfig>().damage;
    assert!(
        config.max_shield > ShipConfig::default().max_shield,
        "stronger than a ship's"
    );
    let shield_bolts = (config.max_shield / bolt).ceil() as u32;
    let hull_bolts = (config.max_health / bolt).ceil() as u32;

    for _ in 0..shield_bolts {
        hit(&mut app, transport, bolt);
        app.update();
    }
    assert_eq!(shield(&app, transport), 0.0, "broken");
    assert_eq!(
        health(&app, transport),
        config.max_health,
        "the hull is behind the shield"
    );
    for _ in 0..hull_bolts - 1 {
        hit(&mut app, transport, bolt);
        app.update();
    }
    assert!(app.world().get_entity(transport).is_ok(), "one bolt short");
    hit(&mut app, transport, bolt);
    app.update();
    assert!(
        app.world().get_entity(transport).is_err(),
        "transport should be destroyed"
    );
    assert!(matches!(
        app.world().get::<ShipInactive>(ship),
        Some(ShipInactive::Destroyed { .. })
    ));
    assert_eq!(loose_units(&mut app), 9);
    assert_eq!(
        app.world()
            .get::<Haul>(ship)
            .unwrap()
            .extracted
            .substances
            .units(),
        0
    );
}

#[test]
fn transport_leaves_empty_if_the_caller_dies() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -12.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInactive::Destroyed {
            end: ShipEnd::Explosion,
            at: Vec2::ZERO,
            at_tick: 0,
        });
    app.update();
    assert!(matches!(
        app.world().get::<Transport>(transport).unwrap().state,
        TransportState::LeavingEmpty { .. }
    ));
}

/// A transport leaving empty from `position`, facing `facing`.
fn spawn_leaving_transport(app: &mut App, position: Vec2, facing: Vec2) -> Entity {
    use kyper_sim::transport::transport_bundle;
    let config = app.world().resource::<TransportConfig>().clone();
    let state = TransportState::leaving_empty();
    app.world_mut()
        .spawn(transport_bundle(
            &config,
            Entity::PLACEHOLDER,
            position,
            facing,
            state,
        ))
        .id()
}

/// Near a corner, a transport comes and leaves straight across the nearest side, not along
/// the diagonal.
#[test]
fn a_transport_near_a_corner_comes_and_leaves_across_the_nearest_side() {
    let mut app = small_arena_app();
    let beacon = Vec2::new(35.0, 30.0);
    let ship = spawn_test_ship(&mut app, beacon);
    let (_, lane, _) = call_transport(&mut app, ship);
    assert!(lane.direction().distance(Vec2::NEG_X) < 1e-3, "{lane:?}");
    assert!((lane.start.x - 50.0).abs() < 0.5, "{lane:?}");

    let mut app = small_arena_app();
    let transport = spawn_leaving_transport(&mut app, beacon, Vec2::X);
    run_until(&mut app, 64 * 20, |app| !warp_outs(app).is_empty());
    assert!(app.world().get_entity(transport).is_err());
    let warp = warp_outs(&mut app)[0];
    assert!(warp.distance(Vec2::new(50.0, 30.0)) < 1.0, "{warp}");
}

#[test]
fn unobstructed_transport_leaves_by_the_shortest_route() {
    let mut app = small_arena_app();
    let start = Vec2::new(6.0, 8.0);
    // Facing off to one side: it turns out towards the nearest side, straight across it.
    let transport = spawn_leaving_transport(&mut app, start, Vec2::X);
    let direct = Vec2::Y;
    let mut widest = 0.0f32;
    run_until(&mut app, 64 * 20, |app| {
        if let Ok(entity) = app.world().get_entity(transport) {
            let offset = entity.get::<Transform>().unwrap().translation.truncate() - start;
            widest = widest.max(direct.perp_dot(offset).abs());
        }
        !warp_outs(app).is_empty()
    });
    assert!(
        app.world().get_entity(transport).is_err(),
        "the transport warps out"
    );
    let warp = warp_outs(&mut app)[0];
    let warp_from_edge = app
        .world()
        .resource::<ArenaConfig>()
        .distance_to_edge(ArenaPart::Whole, warp);
    assert!(
        warp_from_edge.abs() < 1.0,
        "it warps out at the arena edge: {warp}"
    );
    assert!(
        widest < 3.5,
        "it keeps close to the direct way out, swinging {widest} m wide"
    );
    assert!(
        (warp - start).angle_to(direct).abs() < 0.1,
        "it leaves where the edge is nearest: {warp}"
    );
}

#[test]
fn departing_transport_steers_around_a_rock_without_shoving_it() {
    use avian2d::prelude::{LinearVelocity, Position};
    let mut app = small_arena_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 16.0), 3.0);
    let ship = spawn_test_ship(&mut app, Vec2::new(-20.0, -20.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::new(0.0, 2.0));
    app.update();
    app.world_mut()
        .get_mut::<Transport>(transport)
        .unwrap()
        .state = TransportState::Departing {
        course: Course::Holding,
    };
    stow(&mut app, transport, 5);
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInactive::Aboard);
    let rock_start = app.world().get::<Position>(rock).unwrap().0;
    let mut widest = 0.0f32;
    run_until(&mut app, 64 * 30, |app| {
        if let Ok(entity) = app.world().get_entity(transport) {
            widest = widest.max(entity.get::<Transform>().unwrap().translation.x.abs());
        }
        !warp_outs(app).is_empty()
    });
    assert!(
        app.world().get_entity(transport).is_err(),
        "the transport gets out"
    );
    assert!(
        widest > 4.0,
        "it swings round the rock, {widest} m off the direct line"
    );
    let rock_moved = app
        .world()
        .get::<Position>(rock)
        .unwrap()
        .0
        .distance(rock_start);
    let rock_speed = app.world().get::<LinearVelocity>(rock).unwrap().length();
    assert!(
        rock_moved < 0.1 && rock_speed < 0.05,
        "the rock is left alone: moved {rock_moved} m, at {rock_speed} m/s"
    );
    assert!(matches!(
        app.world().get::<ShipInactive>(ship),
        Some(ShipInactive::Extracted { banked, .. }) if banked.units() == 5
    ));
}

#[test]
fn blocked_transport_waits_for_a_gap() {
    use avian2d::prelude::{Collider, Position, RigidBody};
    let mut app = small_arena_app();
    // A wall across every heading within reach.
    let half = Vec2::new(20.0, 1.5);
    let outline = vec![
        -half,
        Vec2::new(half.x, -half.y),
        half,
        Vec2::new(-half.x, half.y),
    ];
    let wall = app
        .world_mut()
        .spawn((
            RigidBody::Static,
            Collider::rectangle(half.x * 2.0, half.y * 2.0),
            CrossSection::convex(&outline),
            ShadowCaster::prism(&outline, 3.2),
            Position(Vec2::new(0.0, 14.0)),
            Transform::from_translation(Vec3::new(0.0, 14.0, 0.0)),
        ))
        .id();
    let start = Vec2::new(0.0, 2.0);
    let transport = spawn_leaving_transport(&mut app, start, Vec2::Y);
    for _ in 0..64 * 4 {
        app.update();
    }
    let state = app.world().get::<Transport>(transport).unwrap().state;
    assert_eq!(
        state,
        TransportState::LeavingEmpty {
            course: Course::Holding
        },
        "no way out"
    );
    assert!(
        pos(&app, transport).distance(start) < 1.0,
        "it waits near where it started"
    );

    app.world_mut().despawn(wall);
    run_until(&mut app, 64 * 20, |app| !warp_outs(app).is_empty());
    assert!(
        app.world().get_entity(transport).is_err(),
        "once clear, it gets out"
    );
}

#[test]
fn a_clear_lane_warps_in_at_the_beacon_on_time() {
    let mut app = small_arena_app();
    let beacon = Vec2::new(10.0, 0.0);
    let ship = spawn_test_ship(&mut app, beacon);
    let (transport, lane, warp_tick) = call_transport(&mut app, ship);
    let telegraph = app.world().resource::<TransportConfig>().telegraph_ticks as u64;
    assert_eq!(warp_tick, tick(&app) + telegraph);
    assert!(
        lane.direction().dot(Vec2::NEG_X) > 0.99,
        "straight in from the nearest edge: {lane:?}"
    );
    // Out of the lane, and out of docking range so it stays.
    teleport(&mut app, ship, beacon + Vec2::Y * 8.0);
    app.update();
    assert!(
        !collides(&app, transport),
        "in hyperspace, the transport doesn't collide"
    );

    run_until(&mut app, telegraph as u32 * 2, |app| {
        !matches!(
            app.world().get::<Transport>(transport).unwrap().state,
            TransportState::WarpingIn { .. }
        )
    });
    assert_eq!(tick(&app), warp_tick);
    let state = app.world().get::<Transport>(transport).unwrap().state;
    assert!(
        matches!(state, TransportState::Waiting { .. }),
        "it waits for its caller: {state:?}"
    );
    app.update();
    assert!(collides(&app, transport));
    assert!(
        pos(&app, transport).distance(beacon) < 0.01,
        "it waits at the beacon"
    );
    assert_eq!(
        shield(&app, ship),
        app.world().resource::<ShipConfig>().max_shield,
        "beside the lane is safe"
    );
}

#[test]
fn the_call_takes_the_lane_with_the_least_debris() {
    let mut app = small_arena_app();
    let beacon = Vec2::new(10.0, 0.0);
    let ship = spawn_test_ship(&mut app, beacon);
    spawn_test_asteroid(&mut app, Vec2::new(20.0, 0.0), 3.0);
    app.update();
    let (_, lane, _) = call_transport(&mut app, ship);
    assert!(
        lane.direction().dot(Vec2::NEG_X) < 0.99,
        "it avoids the rock on the straight lane: {lane:?}"
    );
}

#[test]
fn a_rock_dragged_into_the_lane_aborts_the_call_and_starts_the_cooldown() {
    let mut app = small_arena_app();
    let beacon = Vec2::new(10.0, 0.0);
    let ship = spawn_test_ship(&mut app, beacon);
    let (transport, lane, warp_tick) = call_transport(&mut app, ship);
    let rock = spawn_test_asteroid(&mut app, lane.centre(), 3.0);
    teleport(&mut app, ship, beacon + Vec2::Y * 8.0);

    run_until(&mut app, 64 * 10, |app| tick(app) >= warp_tick);
    let state = app.world().get::<Transport>(transport).unwrap().state;
    let cooldown = app
        .world()
        .resource::<TransportConfig>()
        .abort_cooldown_ticks as u64;
    assert_eq!(
        state,
        TransportState::Aborted {
            retry_tick: warp_tick + cooldown
        }
    );
    app.update();
    assert!(
        !collides(&app, transport),
        "an aborted transport never appears"
    );
    assert!(
        pos(&app, rock).distance(lane.centre()) < 0.5,
        "the rock stays put"
    );

    // Holding the beacon does nothing during the cooldown, and calls again after it.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beacon: true,
        ..default()
    });
    run_until(&mut app, cooldown as u32 * 2, |app| {
        app.world().get_entity(transport).is_err()
    });
    assert_eq!(
        tick(&app),
        warp_tick + cooldown,
        "the aborted call clears with the cooldown"
    );
    assert!(transports(&mut app).is_empty());
    let hold = app.world().resource::<TransportConfig>().beacon_hold_ticks;
    run_until(&mut app, hold * 2, |app| !transports(app).is_empty());
    assert!(matches!(
        transports(&mut app)[0].1.state,
        TransportState::WarpingIn { .. }
    ));
}

#[test]
fn a_ship_parked_in_the_lane_does_not_block_it_and_gets_hurt() {
    let mut app = small_arena_app();
    let beacon = Vec2::new(10.0, 0.0);
    let caller = spawn_test_ship(&mut app, beacon);
    let (transport, lane, warp_tick) = call_transport(&mut app, caller);
    teleport(&mut app, caller, beacon + Vec2::Y * 8.0);
    let rival = spawn_test_ship(&mut app, lane.centre());
    app.world_mut().entity_mut(rival).insert(ShipInput {
        brake: true,
        ..default()
    });

    run_until(&mut app, 64 * 10, |app| tick(app) >= warp_tick);
    assert!(matches!(
        app.world().get::<Transport>(transport).unwrap().state,
        TransportState::Waiting { .. }
    ));
    for _ in 0..4 {
        app.update();
    }
    let config = app.world().resource::<ShipConfig>().clone();
    assert!(
        shield(&app, rival) < config.max_shield,
        "the warp hurts ships in the lane"
    );
    let velocity = app
        .world()
        .get::<avian2d::prelude::LinearVelocity>(rival)
        .unwrap()
        .0;
    assert!(
        velocity.length() > 5.0,
        "and knocks them aside: {velocity:?}"
    );
}

#[test]
fn a_call_is_dropped_if_the_caller_dies_before_the_warp() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(10.0, 0.0));
    let (transport, ..) = call_transport(&mut app, ship);
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInactive::Destroyed {
            end: ShipEnd::Explosion,
            at: Vec2::ZERO,
            at_tick: 0,
        });
    app.update();
    assert!(app.world().get_entity(transport).is_err());
}

/// A transport under fire waits on, on its shield first, then its hull; shot down, it spills
/// its load.
#[test]
fn a_waiting_transport_stays_under_fire_and_spills_its_load_shot_down() {
    let mut app = small_arena_app();
    let beacon = Vec2::new(10.0, 0.0);
    let ship = spawn_test_ship(&mut app, beacon + Vec2::Y * 14.0);
    let transport = spawn_test_transport(&mut app, ship, beacon);
    stow(&mut app, transport, 12);
    app.update();
    let config = app.world().resource::<TransportConfig>().clone();

    hit(&mut app, transport, config.max_shield - 1.0);
    for _ in 0..3 {
        app.update();
    }
    assert!(matches!(
        transport_state(&app, transport),
        TransportState::Waiting { .. }
    ));
    assert_eq!(health(&app, transport), config.max_health);
    assert_eq!(load(&app, transport), 12);

    // Through the shield, then the hull.
    hit(&mut app, transport, 1e6);
    app.update();

    hit(&mut app, transport, 1e6);
    for _ in 0..3 {
        app.update();
    }
    assert!(app.world().get_entity(transport).is_err());
    assert_eq!(loose_units(&mut app), 12);
    assert!(
        app.world().get::<ShipInactive>(ship).is_none(),
        "the caller wasn't aboard"
    );
}

/// Damage enough to shoot open `transport`'s container `index`, landing on its flank.
fn hit_container(app: &mut App, transport: Entity, index: usize) {
    use avian2d::prelude::{Position, Rotation};
    let area = app.world().resource::<TransportConfig>().containers[index];
    let outboard_x = if area.center().x < 0.0 {
        area.min.x
    } else {
        area.max.x
    };
    let position = app.world().get::<Position>(transport).unwrap().0;
    let rotation = *app.world().get::<Rotation>(transport).unwrap();
    app.world_mut().write_message(kyper_sim::health::Damage {
        target: transport,
        amount: 1e4,
        point: position + rotation * Vec2::new(outboard_x, area.center().y),
        direction: rotation * Vec2::new(-outboard_x.signum(), 0.0),
        area: HitArea::Point,
        source: None,
        kind: DamageKind::Force,
    });
}

/// Empties `entity`'s shield, so hits reach what lies beneath it.
fn break_shield(app: &mut App, entity: Entity) {
    app.world_mut().get_mut::<Shield>(entity).unwrap().charge = 0.0;
}

fn containers(app: &App, transport: Entity) -> [Container; 6] {
    app.world().get::<Transport>(transport).unwrap().containers
}

/// A canister's substances fill the containers in order, each up to its capacity.
#[test]
fn containers_fill_in_order() {
    let mut app = small_arena_app();
    let beacon = Vec2::new(10.0, 0.0);
    let ship = spawn_test_ship(&mut app, beacon + Vec2::Y * 14.0);
    let transport = spawn_test_transport(&mut app, ship, beacon);
    let per_container = app.world().resource::<TransportConfig>().container_capacity;
    spawn_loose_canister(&mut app, beacon + Vec2::X * 4.0, per_container + 3);
    run_until(&mut app, 64 * 5, |app| {
        load(app, transport) == per_container + 3
    });
    let intact = |units| Container::Intact {
        substances: brack(units),
    };
    assert_eq!(
        containers(&app, transport),
        [
            intact(per_container),
            intact(3),
            intact(0),
            intact(0),
            intact(0),
            intact(0)
        ]
    );
}

/// With the shield down, a container shot open spills its share out of its flank; the transport survives, its hull
/// untouched, and banks the rest at the edge.
#[test]
fn a_shot_container_spills_its_share_and_the_rest_is_banked() {
    let mut app = small_arena_app();
    let beacon = Vec2::new(5.0, 0.0);
    let ship = spawn_test_ship(&mut app, Vec2::new(-20.0, -10.0));
    let state = TransportState::Hauling {
        course: kyper_sim::transport::Course::Holding,
    };
    let transport = spawn_test_transport_in(&mut app, ship, beacon, state);
    // Two and a half containers' worth.
    let per_container = app.world().resource::<TransportConfig>().container_capacity;
    let half = per_container / 2;
    stow(&mut app, transport, per_container * 2 + half);
    break_shield(&mut app, transport);
    app.update();

    hit_container(&mut app, transport, 0);
    app.update();
    assert!(
        app.world().get_entity(transport).is_ok(),
        "the transport flies on"
    );
    let health = app.world().get::<Health>(transport).unwrap();
    assert_eq!(health.current, health.max, "the hull takes none of it");
    assert_eq!(containers(&app, transport)[0], Container::Breached);
    assert_eq!(
        loose_units(&mut app),
        per_container,
        "the front left container's share"
    );
    assert_eq!(load(&app, transport), per_container + half);
    let mut pickups = app.world_mut().query_filtered::<&Transform, With<Pickup>>();
    let pickups: Vec<Vec2> = pickups
        .iter(app.world())
        .map(|transform| transform.translation.truncate())
        .collect();
    assert!(
        pickups
            .iter()
            .all(|pickup| pickup.x < beacon.x - 2.0 && pickup.y > 3.0),
        "out of the left flank: {pickups:?}"
    );

    // Another shot there reaches the hull through the hole.
    hit(&mut app, transport, 1.0);
    app.update();
    run_until(&mut app, 64 * 30, |app| {
        app.world().get_entity(transport).is_err()
    });
    assert!(app.world().get_entity(transport).is_err(), "it warps out");
    assert_eq!(
        app.world()
            .get::<Haul>(ship)
            .unwrap()
            .extracted
            .substances
            .units(),
        per_container + half,
        "what is left aboard is banked"
    );
}

/// Shot down, a transport spills what is left in its intact containers.
#[test]
fn shooting_down_a_transport_spills_only_what_is_left() {
    let mut app = small_arena_app();
    let beacon = Vec2::new(10.0, 0.0);
    let ship = spawn_test_ship(&mut app, Vec2::new(-20.0, -10.0));
    let transport = spawn_test_transport_in(
        &mut app,
        ship,
        beacon,
        TransportState::Waiting {
            departs_tick: u64::MAX,
        },
    );
    // Two and a half containers' worth.
    let per_container = app.world().resource::<TransportConfig>().container_capacity;
    let half = per_container / 2;
    stow(&mut app, transport, per_container * 2 + half);
    break_shield(&mut app, transport);
    app.update();
    hit_container(&mut app, transport, 1);
    hit_container(&mut app, transport, 2);
    app.update();
    assert_eq!(
        loose_units(&mut app),
        per_container + half,
        "two containers' shares"
    );
    assert_eq!(load(&app, transport), per_container);

    hit(&mut app, transport, 1e6);
    app.update();
    assert!(app.world().get_entity(transport).is_err());
    assert_eq!(
        loose_units(&mut app),
        per_container * 2 + half,
        "the rest spills, once"
    );
}

/// With the shield down, a cannon shot along the flank strikes the container there, not the
/// hull.
#[test]
fn cannon_fire_on_the_flank_breaks_a_container_open() {
    let mut app = small_arena_app();
    let beacon = Vec2::new(10.0, 0.0);
    let caller = spawn_test_ship(&mut app, Vec2::new(-20.0, -20.0));
    let transport = spawn_test_transport_in(
        &mut app,
        caller,
        beacon,
        TransportState::Waiting {
            departs_tick: u64::MAX,
        },
    );
    break_shield(&mut app, transport);
    let row = app.world().resource::<TransportConfig>().containers[2]
        .center()
        .y;
    let shooter = spawn_test_ship(&mut app, Vec2::new(beacon.x - 8.0, row));
    app.update();
    app.world_mut().entity_mut(shooter).insert(ShipInput {
        aim: Vec2::X,
        fire: true,
        brake: true,
        ..default()
    });
    run_until(&mut app, 64 * 6, |app| {
        containers(app, transport)[2] == Container::Breached
    });
    assert_eq!(containers(&app, transport)[2], Container::Breached);
    let health = app.world().get::<Health>(transport).unwrap();
    assert_eq!(health.current, health.max, "the hull takes none of it");
}
