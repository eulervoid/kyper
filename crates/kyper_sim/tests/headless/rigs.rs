//! Mining rigs: setting them, what they push out, packing them up, stealing them.

use bevy::prelude::*;
use kyper_sim::health::DamageKind;
use kyper_sim::prelude::*;

use crate::common::*;

/// A rig set on a rock with substances drills on its own and pushes out a canister each time it holds a
/// canister's worth, while the ship that set it flies off.
#[test]
fn a_rig_drills_and_pushes_out_full_canisters() {
    let (mut app, ship, rock) = drilling_setup(DepositKind::Halcene);
    speed_up_drills(&mut app, 50.0);
    set_deposit(&mut app, rock, DepositKind::Halcene);
    let canister_units = app
        .world()
        .resource::<RigConfig>()
        .canister_units(DepositKind::Halcene);
    give_items(&mut app, ship, ItemKind::MiningRig, 1);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        use_item: Some(ItemKind::MiningRig),
        ..default()
    });
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::NEG_Y,
        },
        ..default()
    });
    app.update();
    let rig = app
        .world_mut()
        .query_filtered::<Entity, With<Rig>>()
        .single(app.world())
        .expect("a rig should be set");
    assert_eq!(
        app.world()
            .get::<Hold>(ship)
            .unwrap()
            .count(ItemKind::MiningRig),
        0
    );
    assert!(matches!(
        app.world().get::<Machine>(rig).unwrap().state,
        MachineState::OnRock { weld, .. } if weld.base == rock
    ));
    let rig_at = pos(&app, rig);
    run_until(&mut app, 64 * 2, |app| !canisters(app).is_empty());
    let found = canisters(&mut app);
    assert_eq!(found.len(), 1, "one canister out");
    assert_eq!(
        found[0].1.substances,
        Substances::of(SubstanceKind::Halcene, canister_units)
    );
    assert!(pos(&app, rig).distance(rig_at) < 0.1, "still welded on");
    assert!(!clamp(&app, ship).is_welded(), "the ship stays free");
}

/// A rig needs a rock with substances where the turret points; refused, it stays in the hold.
#[test]
fn a_rig_needs_substances() {
    let (mut app, ship, rock) = drilling_setup(DepositKind::Brack);
    app.world_mut()
        .entity_mut(rock)
        .remove::<SubstanceDeposit>();
    give_items(&mut app, ship, ItemKind::MiningRig, 1);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        use_item: Some(ItemKind::MiningRig),
        ..default()
    });
    app.update();
    app.update();
    assert_eq!(app.world_mut().query::<&Rig>().iter(app.world()).count(), 0);
    assert_eq!(
        app.world()
            .get::<Hold>(ship)
            .unwrap()
            .count(ItemKind::MiningRig),
        1
    );
}

/// A compressing rig presses the Brack it drills into pressed Brack, 8 into 1, and pushes
/// that out by the canister. It drills a little faster than a mining rig.
#[test]
fn a_compressing_rig_pushes_out_condensed_substance() {
    let (mut app, ship, rock) = drilling_setup(DepositKind::Brack);
    speed_up_drills(&mut app, 50.0);
    set_deposit(&mut app, rock, DepositKind::Brack);
    let config = app.world().resource::<RigConfig>().clone();
    let rig = try_set_rig(&mut app, ship, RigKind::Compressing).expect("a rig should be set");
    let set_tick = tick(&app);
    // Once it has drilled a unit of pressed Brack, but not enough for the next one.
    run_until(&mut app, 64, |app| {
        app.world().get::<Rig>(rig).unwrap().store.units() > 0
    });
    let mut most_brack = 0;
    let found = (0..64 * 10).find_map(|_| {
        app.update();
        let store = app.world().get::<Rig>(rig).unwrap().store;
        most_brack = most_brack.max(store.units_of(SubstanceKind::Brack));
        canisters(&mut app).first().cloned()
    });
    let (_, canister) = found.expect("a canister out");
    assert!(most_brack < config.brack_per_pressed);
    assert_eq!(
        canister.substances,
        Substances::of(SubstanceKind::Pressed, config.pressed_canister_units)
    );
    let drilled = (config.pressed_canister_units * config.brack_per_pressed) as f32;
    let drill = app.world().resource::<DrillConfig>();
    let secs = (tick(&app) - set_tick) as f32 / 64.0;
    let rate = config.rate(RigKind::Compressing, DepositKind::Brack, drill);
    assert!((secs - drilled / rate).abs() < 0.2, "{secs} s");
    assert!(rate >= config.rate(RigKind::Mining, DepositKind::Brack, drill));
}

/// It is set on Brack only; refused, it stays in the hold.
#[test]
fn a_compressing_rig_needs_common_substances() {
    for kind in [DepositKind::Halcene, DepositKind::Morvane] {
        let (mut app, ship, _) = drilling_setup(kind);
        let rig = try_set_rig(&mut app, ship, RigKind::Compressing);
        assert_eq!(rig, None, "{kind:?}");
        assert_eq!(item_count(&app, ship, ItemKind::CompressingRig), 1);
    }
}

/// Packed up, it is a compressing rig again, and what it has pressed and what it hasn't yet
/// come out together.
#[test]
fn a_compressing_rig_is_packed_up_as_one() {
    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    app.world_mut().entity_mut(ship).insert(Name::new("Owner"));
    let rig = try_set_rig(&mut app, ship, RigKind::Compressing).expect("a rig should be set");
    teleport(&mut app, ship, Vec2::new(0.0, -5.0));
    set_velocity(&mut app, ship, Vec2::ZERO);
    let mut store = brack(1);
    store.add(Substances::of(SubstanceKind::Pressed, 4));
    app.world_mut().get_mut::<Rig>(rig).unwrap().store = store;
    let ticks = app.world().resource::<MachineConfig>().pack_ticks;
    pack_up(&mut app, ship, rig, ticks + 5).expect("packed up");
    assert_eq!(item_count(&app, ship, ItemKind::CompressingRig), 1);
    assert_eq!(item_count(&app, ship, ItemKind::MiningRig), 0);
    let left = canisters(&mut app);
    assert_eq!(left.len(), 1);
    let left = left[0].1.substances;
    assert_eq!(left.units_of(SubstanceKind::Pressed), 4);
    assert!(left.units_of(SubstanceKind::Brack) >= 1, "{left:?}");
}

/// The jolt of a hit doesn't tear a rig off its rock.
#[test]
fn a_shot_does_not_knock_a_rig_loose() {
    let (mut app, ship, rock) = drilling_setup(DepositKind::Brack);
    let rig = set_test_rig(&mut app, ship);
    let max_health = app.world().resource::<RigConfig>().mining.body.max_health;
    for _ in 0..16 {
        app.update();
    }
    let welded = |app: &App| {
        matches!(app.world().get::<Machine>(rig).unwrap().state,
            MachineState::OnRock { weld, .. } if weld.base == rock)
    };
    assert!(welded(&app));
    // One tick of fire is one shot.
    let aim = pos(&app, rig) - pos(&app, ship);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        aim,
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput { aim, ..default() });
    run_until(&mut app, 64, |app| health(app, rig) < max_health);
    assert!(
        health(&app, rig) < max_health,
        "the shot should hit the rig"
    );
    for _ in 0..16 {
        app.update();
    }
    assert!(welded(&app), "one shot should not knock the rig loose");
}

/// Collects the alarms to owners into [`AlarmLog`].
fn log_alarms(app: &mut App) {
    app.init_resource::<AlarmLog>().add_systems(
        FixedLast,
        |mut alarms: MessageReader<MachineAlarm>, mut log: ResMut<AlarmLog>| {
            log.0.extend(alarms.read().cloned());
        },
    );
}

#[derive(Resource, Default)]
struct AlarmLog(Vec<MachineAlarm>);

/// The alarms since the last call, which all have to be for "Owner".
fn alarms_to_owner(app: &mut App) -> Vec<MachineTrouble> {
    std::mem::take(&mut app.world_mut().resource_mut::<AlarmLog>().0)
        .into_iter()
        .map(|alarm| {
            assert_eq!(alarm.owner, Name::new("Owner"));
            alarm.trouble
        })
        .collect()
}

/// A rig that the ship "Owner" set on the rock above it.
fn owned_rig_setup() -> (App, Entity, Entity) {
    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    log_alarms(&mut app);
    app.world_mut().entity_mut(ship).insert(Name::new("Owner"));
    let rig = set_test_rig(&mut app, ship);
    // Clear of it.
    teleport(&mut app, ship, Vec2::new(0.0, -5.0));
    set_velocity(&mut app, ship, Vec2::ZERO);
    (app, ship, rig)
}

/// Its owner has a rig back in the hold after 6 s with the button held, exposed; letting go
/// starts over. What it had in store stays behind in a canister, and its damage is gone.
#[test]
fn a_ship_packs_up_its_rig() {
    let (mut app, ship, rig) = owned_rig_setup();
    let ticks = app.world().resource::<MachineConfig>().pack_ticks;
    let store = brack(7);
    app.world_mut().get_mut::<Rig>(rig).unwrap().store = store;
    app.world_mut().get_mut::<Health>(rig).unwrap().current = 50.0;

    assert_eq!(pack_up(&mut app, ship, rig, ticks - 10), None);
    assert!(matches!(packing(&app, ship), Packing::Working { machine, .. } if machine == rig));
    let exposure = app.world().get::<Exposure>(ship).unwrap().until_tick;
    assert!(exposure > tick(&app), "exposed");
    // Lets go of the button, then of the beam.
    hold_beam(&mut app, ship, Vec2::Y, true);
    app.update();
    assert_eq!(packing(&app, ship), Packing::Idle);
    assert_eq!(pack_up(&mut app, ship, rig, ticks - 10), None);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        attach: true,
        ..default()
    });
    app.update();
    app.update();
    assert_eq!(packing(&app, ship), Packing::Idle);
    assert_eq!(item_count(&app, ship, ItemKind::MiningRig), 0);

    let taken = pack_up(&mut app, ship, rig, ticks + 5).expect("packed up");
    assert!(taken.abs_diff(ticks) <= 2, "{taken}");
    assert_eq!(item_count(&app, ship, ItemKind::MiningRig), 1);
    assert_eq!(packing(&app, ship), Packing::Idle);
    let left: Vec<u32> = canisters(&mut app)
        .iter()
        .map(|(_, canister)| canister.substances.units())
        .collect();
    // It drilled on meanwhile.
    assert!(left.len() == 1 && left[0] >= 7, "{left:?}");
    assert_eq!(alarms_to_owner(&mut app), [], "its own doing");

    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    teleport(&mut app, ship, Vec2::ZERO);
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        use_item: Some(ItemKind::MiningRig),
        ..default()
    });
    app.update();
    app.update();
    let rig = only::<Rig>(&mut app);
    let whole = app.world().resource::<RigConfig>().mining.body.max_health;
    assert_eq!(health(&app, rig), whole, "as good as new");
}

/// Another ship takes `steal_ticks`, and the owner hears of it once when it begins and again
/// when the rig is gone, also after their own ship is.
#[test]
fn stealing_a_rig_takes_its_own_time_and_alarms_its_owner() {
    let (mut app, owner, rig) = owned_rig_setup();
    app.world_mut().despawn(owner);
    let thief = spawn_test_ship(&mut app, Vec2::new(0.0, -5.0));
    app.update();
    let config = app.world().resource::<MachineConfig>().clone();
    assert_eq!(pack_up(&mut app, thief, rig, 32), None);
    hold_beam(&mut app, thief, Vec2::Y, true);
    app.update();
    let taken = pack_up(&mut app, thief, rig, config.steal_ticks + 5).expect("packed up");
    assert!(taken.abs_diff(config.steal_ticks) <= 2, "{taken}");
    assert_eq!(item_count(&app, thief, ItemKind::MiningRig), 1);
    assert_eq!(
        alarms_to_owner(&mut app),
        [MachineTrouble::BeingStolen, MachineTrouble::Stolen]
    );
}

/// Two ships done in the same tick don't get a rig each.
#[test]
fn a_rig_is_packed_up_only_once() {
    let (mut app, ship, rig) = owned_rig_setup();
    let other = spawn_test_ship(&mut app, Vec2::new(4.0, -5.0));
    app.update();
    let aim = pos(&app, rig) - pos(&app, other);
    hold_beam(&mut app, other, aim, true);
    hold_beam(&mut app, ship, Vec2::Y, true);
    run_until(&mut app, 64, |app| {
        [ship, other]
            .iter()
            .all(|&ship| beam_target(app, ship) == Some(rig))
    });
    let done_tick = tick(&app) + 3;
    for (ship, aim) in [(ship, Vec2::Y), (other, aim)] {
        app.world_mut().entity_mut(ship).insert((
            ShipInput {
                aim,
                beam: true,
                attach: true,
                ..default()
            },
            Packing::Working {
                machine: rig,
                done_tick,
            },
        ));
    }
    for _ in 0..5 {
        app.update();
    }
    assert!(app.world().get_entity(rig).is_err());
    let rigs = [ship, other].map(|ship| item_count(&app, ship, ItemKind::MiningRig));
    assert_eq!(rigs.iter().sum::<u32>(), 1, "{rigs:?}");
}

/// A rig that doesn't fit into the hold stays where it is.
#[test]
fn a_rig_needs_room_to_be_packed_up() {
    let (mut app, ship, rig) = owned_rig_setup();
    let capacity = substance_capacity(&app, ship);
    load_substances(&mut app, ship, capacity);
    assert_eq!(pack_up(&mut app, ship, rig, 32), None);
    assert_eq!(packing(&app, ship), Packing::Idle);
    let world = app.world();
    let refusal = machine_to_pack(
        world.get::<TractorBeam>(ship).unwrap(),
        world.get::<Hold>(ship).unwrap(),
        world.resource::<HoldConfig>(),
        |entity| {
            Some((
                world.get::<Machine>(entity)?,
                world.get::<Synthesizer>(entity),
            ))
        },
    )
    .err();
    assert_eq!(
        refusal,
        Some(PackRefusal::NoRoom(MachineKind::Rig(RigKind::Mining)))
    );
}

/// The owner of a rig hears once of fire that goes on, not of their own, and of its end.
#[test]
fn an_owner_hears_of_their_rig_under_fire() {
    let (mut app, owner, rig) = owned_rig_setup();
    let rival = spawn_test_ship(&mut app, Vec2::new(60.0, 0.0));
    let shoot = |app: &mut App, source: Entity, amount: f32| {
        app.world_mut().write_message(kyper_sim::health::Damage {
            target: rig,
            amount,
            point: Vec2::ZERO,
            direction: Vec2::Y,
            area: kyper_sim::health::HitArea::Point,
            source: Some(source),
            kind: DamageKind::Force,
        });
        app.update();
        app.update();
    };
    shoot(&mut app, owner, 5.0);
    assert_eq!(alarms_to_owner(&mut app), []);
    for _ in 0..3 {
        shoot(&mut app, rival, 5.0);
    }
    assert_eq!(alarms_to_owner(&mut app), [MachineTrouble::UnderFire]);
    shoot(&mut app, rival, 1000.0);
    assert_eq!(alarms_to_owner(&mut app), [MachineTrouble::Destroyed]);
}

/// Chipping the rock away under a rig knocks it loose; a chip elsewhere does not.
#[test]
fn a_chip_under_a_rig_knocks_it_loose() {
    use kyper_sim::geometry::nearest_surface;
    let (mut app, ship, rock) = drilling_setup(DepositKind::Brack);
    let rig = set_test_rig(&mut app, ship);
    let MachineState::OnRock { weld, .. } = app.world().get::<Machine>(rig).unwrap().state else {
        panic!("the rig should be welded");
    };
    // Cuts 0.3 m deep under the surface nearest to `point` (rock space).
    let chip_at = |app: &mut App, point: Vec2| {
        let shape = app.world().get::<AsteroidShape>(rock).unwrap().clone();
        let (surface, outward) = nearest_surface(&shape.vertices, point).unwrap();
        let rest = shape
            .chip(
                &AsteroidModels::default(),
                surface - outward * 0.3,
                -outward,
            )
            .expect("a chip")
            .rest;
        app.world_mut().entity_mut(rock).insert(rest);
        app.update();
    };
    chip_at(&mut app, -weld.anchor);
    assert!(
        matches!(
            app.world().get::<Machine>(rig).unwrap().state,
            MachineState::OnRock { .. }
        ),
        "a chip on the far side keeps the weld"
    );
    chip_at(&mut app, weld.anchor);
    assert_eq!(
        app.world().get::<Machine>(rig).unwrap().state,
        MachineState::Loose
    );
    app.update();
    assert_eq!(weld_joints(&mut app), 0, "a loose rig has no joint");
}
