//! AI pilots and their machines: rigs, depots and whole mining operations.

use bevy::prelude::*;
use kyper_sim::health::DamageKind;
use kyper_sim::prelude::*;

use crate::common::*;

/// A pilot between two rocks with Brack, a rig aboard, and a rig that drills fast. The
/// nearer one, below it, pays best to drill itself, which leaves the other to the rig.
fn rig_scene() -> (App, Entity, RigSceneRocks) {
    let mut app = empty_app();
    app.world_mut().resource_mut::<RigConfig>().mining.speed = 4.0;
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let for_rig = spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 3.0);
    let for_drill = spawn_test_asteroid(&mut app, Vec2::new(0.0, -14.0), 3.0);
    app.update();
    set_deposit_feeding(&mut app, for_rig, DepositKind::Brack, 4.0);
    set_deposit_feeding(&mut app, for_drill, DepositKind::Brack, 4.0);
    give_items(&mut app, ai, ItemKind::MiningRig, 1);
    (app, ai, RigSceneRocks { for_rig, for_drill })
}

struct RigSceneRocks {
    for_rig: Entity,
    for_drill: Entity,
}

fn own_rig_rock(app: &App, ai: Entity) -> Option<Entity> {
    app.world()
        .get::<AiPilot>(ai)
        .unwrap()
        .machines
        .iter()
        .find(|own| own.kind == MachineKind::Rig(RigKind::Mining))
        .map(|rig| rig.rock)
}

#[test]
fn ai_sets_its_rig_on_a_rich_rock_and_fetches_the_canisters() {
    let (mut app, ai, RigSceneRocks { for_rig, .. }) = rig_scene();
    assert!(uses_item(&mut app, ai, ItemKind::MiningRig, 64 * 10));
    let mut rigs = app.world_mut().query::<&Machine>();
    assert!(matches!(
        rigs.single(app.world()).unwrap().state,
        MachineState::OnRock { weld, .. } if weld.base == for_rig
    ));
    run_until(&mut app, 64 * 90, |app| {
        mounts(app, ai).mounted().next().is_some()
    });
    assert!(
        mounts(&app, ai).mounted().next().is_some(),
        "a canister on a mount, goal {:?}",
        ai_goal(&app, ai)
    );
    assert!(
        matches!(
            rigs.single(app.world()).unwrap().state,
            MachineState::OnRock { .. }
        ),
        "its beam left the rig on the rock"
    );
}

/// Of the rocks it doesn't drill itself, one with rarer substances is worth the longer way for the rig.
#[test]
fn ai_sets_its_rig_on_the_rock_that_pays_best() {
    let (mut app, ai, RigSceneRocks { for_drill, .. }) = rig_scene();
    let exotic = spawn_test_asteroid(&mut app, Vec2::new(30.0, 25.0), 3.0);
    app.update();
    set_deposit_feeding(&mut app, for_drill, DepositKind::Morvane, 4.0);
    set_deposit_feeding(&mut app, exotic, DepositKind::Morvane, 4.0);
    assert!(uses_item(&mut app, ai, ItemKind::MiningRig, 64 * 15));
    // It notes its rig the next time it thinks.
    run_ticks(&mut app, 32);
    assert_eq!(own_rig_rock(&app, ai), Some(exotic));
}

/// A rival's rig keeps a pilot from setting its own on that rock only once it sees it.
#[test]
fn ai_minds_only_the_rigs_it_sees() {
    for hidden in [false, true] {
        let (mut app, ai, RigSceneRocks { for_rig, .. }) = rig_scene();
        // Peaceful, so it doesn't go and look into the noise of the rig.
        temper(&mut app, ai, Temperament::Miner);
        let near_side = if hidden { Vec2::Y } else { Vec2::NEG_Y };
        let rig = spawn_rivals_rig(&mut app, for_rig, near_side);
        // The scene as the pilot first thinks about it with everything in place.
        run_ticks(&mut app, 20);
        assert_eq!(sees(&app, ai, rig), !hidden);
        let goal = ai_goal(&app, ai);
        assert_eq!(
            matches!(goal, AiGoal::SetMachine { rock, .. } if rock == for_rig),
            hidden,
            "hidden: {hidden}, {goal:?}"
        );
    }
}

/// A pilot doesn't give the only rock in reach to its rig: that would leave it idle.
#[test]
fn ai_keeps_the_only_rock_for_its_own_drill() {
    let (mut app, ai, RigSceneRocks { for_rig, for_drill }) = rig_scene();
    app.world_mut().despawn(for_drill);
    assert!(!uses_item(&mut app, ai, ItemKind::MiningRig, 64 * 6));
    assert_eq!(ai_goal(&app, ai), AiGoal::Mine { asteroid: for_rig });
}

/// With a sentry on the near side of a rock, a pilot that knows of it flies round the rock to
/// mine it from the far side, out of the sentry's reach.
#[test]
fn ai_mines_a_rock_from_the_side_no_sentry_covers() {
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::ZERO, 8.0);
    let sentry = spawn_test_sentry(&mut app, rock, Vec2::Y);
    // In front of the gun, in sight of it but out of its reach.
    let ai = spawn_test_ai(&mut app, Vec2::new(-5.0, 45.0));
    app.update();
    set_deposit(&mut app, rock, DepositKind::Brack);
    run_until(&mut app, 64 * 30, |app| {
        assert_eq!(sentry_target(app, sentry), None, "at {}", pos(app, ai));
        clamp(app, ai).is_welded()
    });
    assert_eq!(
        clamp(&app, ai).rock(),
        Some(rock),
        "{:?}",
        ai_goal(&app, ai)
    );
    assert!(clamp(&app, ai).is_welded(), "at {}", pos(&app, ai));
}

/// A pilot that drills when a sentry comes to cover it pulls out and goes on where the rock
/// shields it.
#[test]
fn ai_stops_drilling_where_a_sentry_covers_it() {
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 14.0), 5.0);
    let mount = spawn_test_asteroid(&mut app, Vec2::new(0.0, -16.0), 3.0);
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    app.update();
    set_deposit(&mut app, rock, DepositKind::Brack);
    run_until(&mut app, 64 * 10, |app| clamp(app, ai).is_welded());
    assert!(clamp(&app, ai).is_welded(), "{:?}", ai_goal(&app, ai));

    let sentry = spawn_test_sentry(&mut app, mount, Vec2::Y);
    run_until(&mut app, 64 * 5, |app| !clamp(app, ai).is_welded());
    assert!(!clamp(&app, ai).is_welded(), "stays under fire");
    run_until(&mut app, 64 * 20, |app| clamp(app, ai).is_welded());
    assert_eq!(
        clamp(&app, ai).rock(),
        Some(rock),
        "{:?}",
        ai_goal(&app, ai)
    );
    assert_eq!(sentry_target(&app, sentry), None, "at {}", pos(&app, ai));
}

/// With its time nearly up, a pilot takes its rig back into its hold before it leaves; one that
/// has no time for that, or knows of an enemy about, leaves it.
#[test]
fn ai_packs_its_rig_up_before_it_leaves() {
    for (match_secs, watched, packs) in [(60, false, true), (20, false, false), (60, true, false)] {
        let (mut app, ai, _) = rig_scene();
        shrink_arena(&mut app, 4);
        spawn_test_zone(&mut app, Vec2::new(70.0, 0.0));
        assert!(uses_item(&mut app, ai, ItemKind::MiningRig, 64 * 10));
        // Nothing to fetch before.
        app.world_mut().resource_mut::<RigConfig>().mining.speed = 0.01;
        end_match_in(&mut app, match_secs);
        if watched {
            // In sight, but too far off to fight.
            spawn_test_ship(&mut app, Vec2::new(-45.0, 0.0));
        }
        let mut packed = false;
        run_until(&mut app, 64 * match_secs as u32, |app| {
            packed |= item_count(app, ai, ItemKind::MiningRig) == 1;
            matches!(ai_goal(app, ai), AiGoal::CallTransport { .. })
        });
        let goal = ai_goal(&app, ai);
        assert!(
            matches!(goal, AiGoal::CallTransport { .. }),
            "{match_secs} s, watched {watched}: {goal:?}"
        );
        assert_eq!(packed, packs, "{match_secs} s, watched {watched}");
    }
}

#[test]
fn ai_keeps_its_rig_while_watched() {
    let (mut app, ai, _) = rig_scene();
    // In sight, but too far off to fight.
    spawn_test_ship(&mut app, Vec2::new(45.0, 0.0));
    assert!(!uses_item(&mut app, ai, ItemKind::MiningRig, 64 * 6));
}

/// The machines of the ship named `owner`.
fn machines_of(app: &mut App, owner: &str) -> Vec<(Entity, MachineKind)> {
    let mut machines = app.world_mut().query::<(Entity, &Machine)>();
    machines
        .iter(app.world())
        .filter(|(_, machine)| {
            machine
                .owner
                .ship()
                .is_some_and(|name| name.as_str() == owner)
        })
        .map(|(entity, machine)| (entity, machine.kind))
        .collect()
}

/// A miner named "Miner" with two rigs and `support` aboard, by a big rock rich enough for both
/// rigs and its own drill, and a zone 70 m off at the edge of a small arena. Its rigs drill so
/// much faster than usual that a flank of its depot is full, up to the top berth, as it packs up.
fn miner_scene(support: ItemKind) -> (App, Entity, Entity) {
    let mut app = empty_app();
    shrink_arena(&mut app, 4);
    app.world_mut().resource_mut::<RigConfig>().mining.speed = 2.0;
    spawn_test_zone(&mut app, Vec2::new(70.0, 0.0));
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    app.world_mut().entity_mut(ai).insert(Name::new("Miner"));
    temper(&mut app, ai, Temperament::Miner);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 30.0), 10.0);
    app.update();
    set_deposit_feeding(&mut app, rock, DepositKind::Brack, 5.0);
    give_items(&mut app, ai, ItemKind::MiningRig, 2);
    give_items(&mut app, ai, support, 1);
    (app, ai, rock)
}

fn has_set_up(app: &App, ai: Entity, support: ItemKind) -> bool {
    [ItemKind::MiningRig, support]
        .into_iter()
        .all(|item| item_count(app, ai, item) == 0)
}

/// A miner sets up all its machines close together, stays with them, fills its mounts with
/// their canisters, then packs everything up and gets out.
#[test]
fn ai_miner_runs_an_operation_and_takes_it_home() {
    for support in [ItemKind::CanisterDepot, ItemKind::SentryKit] {
        let (mut app, ai, rock) = miner_scene(support);
        run_until(&mut app, 64 * 60, |app| has_set_up(app, ai, support));
        assert!(
            has_set_up(&app, ai, support),
            "{support:?}: {:?}",
            ai_goal(&app, ai)
        );
        app.update();
        let machines = machines_of(&mut app, "Miner");
        assert_eq!(machines.len(), 3, "{machines:?}");
        for &(machine, kind) in &machines {
            assert!(is_at_work(&app, machine), "{kind:?}");
            let distance = pos(&app, machine).distance(pos(&app, rock));
            assert!(distance < 25.0, "{kind:?} {distance} m off");
        }

        if support == ItemKind::SentryKit {
            // `ai_miner_packs_up_in_time` goes on from here.
            continue;
        }

        let mut packed = false;
        run_until(&mut app, 64 * 240, |app| {
            packed |= has_packed_up(app, ai, support);
            has_got_out(app, ai)
        });
        assert!(packed, "{support:?}: {:?}", ai_goal(&app, ai));
        let Some(ShipInactive::Extracted { banked, .. }) = app.world().get::<ShipInactive>(ai)
        else {
            panic!("{support:?}: still at {:?}", ai_goal(&app, ai));
        };
        // More than its hold alone would have sent it home with.
        assert!(banked.units() > 150, "{support:?}: {}", banked.units());
    }
}

fn has_packed_up(app: &App, ai: Entity, support: ItemKind) -> bool {
    item_count(app, ai, ItemKind::MiningRig) == 2 && item_count(app, ai, support) == 1
}

/// With little time left, a miner packs up although it isn't loaded.
#[test]
fn ai_miner_packs_up_in_time() {
    let support = ItemKind::SentryKit;
    let (mut app, ai, _) = miner_scene(support);
    run_until(&mut app, 64 * 60, |app| has_set_up(app, ai, support));
    // Nothing more to fetch.
    app.world_mut().resource_mut::<RigConfig>().mining.speed = 0.01;
    end_match_in(&mut app, 80);
    run_until(&mut app, 64 * 120, |app| has_packed_up(app, ai, support));
    assert!(has_packed_up(&app, ai, support), "{:?}", ai_goal(&app, ai));
    run_until(&mut app, 64 * 120, |app| has_got_out(app, ai));
    assert!(has_got_out(&app, ai), "{:?}", ai_goal(&app, ai));
}

fn has_got_out(app: &App, ai: Entity) -> bool {
    matches!(
        app.world().get::<ShipInactive>(ai),
        Some(ShipInactive::Extracted { .. })
    )
}

/// A blow of `source` against `target`.
fn harm(app: &mut App, source: Entity, target: Entity) {
    app.world_mut().write_message(kyper_sim::health::Damage {
        target,
        amount: 1.0,
        point: Vec2::ZERO,
        direction: Vec2::X,
        area: HitArea::Point,
        source: Some(source),
        kind: DamageKind::Force,
    });
}

fn is_fighting(goal: AiGoal) -> bool {
    matches!(goal, AiGoal::Engage { .. } | AiGoal::Flee { .. })
}

/// A miner neither fights nor flees a ship that has done nothing to it, and drills beside it; once
/// it sees the ship harm it or its machine, it does.
#[test]
fn ai_miner_leaves_a_peaceful_ship_alone_until_it_does_harm() {
    let (mut app, ai, _) = miner_scene(ItemKind::SentryKit);
    // Nothing for its sentry to do.
    app.world_mut()
        .get_mut::<Hold>(ai)
        .unwrap()
        .remove_item(ItemKind::SentryKit);
    let neighbour = spawn_named_ship(&mut app, "Neighbour", Vec2::new(14.0, 4.0));
    let mut set_up = false;
    run_until(&mut app, 64 * 40, |app| {
        let goal = ai_goal(app, ai);
        assert!(!is_fighting(goal), "{goal:?}");
        set_up |= !app.world().get::<AiPilot>(ai).unwrap().machines.is_empty();
        set_up && clamp(app, ai).is_welded()
    });
    assert!(set_up && clamp(&app, ai).is_welded());
    assert!(
        app.world()
            .get::<Sight>(ai)
            .unwrap()
            .visible
            .contains(&neighbour)
    );

    let (rig, _) = machines_of(&mut app, "Miner")[0];
    harm(&mut app, neighbour, rig);
    run_until(&mut app, 32, |app| is_fighting(ai_goal(app, ai)));
    assert!(is_fighting(ai_goal(&app, ai)), "{:?}", ai_goal(&app, ai));
}

/// It doesn't know who harmed it if it doesn't see them.
#[test]
fn ai_miner_does_not_know_who_harmed_it_unseen() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    app.world_mut().entity_mut(ai).insert(Name::new("Miner"));
    temper(&mut app, ai, Temperament::Miner);
    // A rock between them.
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 8.0);
    let culprit = spawn_named_ship(&mut app, "Culprit", Vec2::new(0.0, 40.0));
    app.update();
    harm(&mut app, culprit, ai);
    run_ticks(&mut app, 64 * 2);
    teleport(&mut app, culprit, Vec2::new(14.0, 0.0));
    let fights = |app: &mut App| is_fighting(ai_goal(app, ai));
    assert!(!happens_within(&mut app, 64, fights));
    assert!(
        app.world()
            .get::<Sight>(ai)
            .unwrap()
            .visible
            .contains(&culprit)
    );
}

/// Away from its rig, a miner hears its alarm, comes back and takes on the thief it finds.
#[test]
fn ai_miner_comes_back_when_a_machine_raises_the_alarm() {
    let (mut app, ai, _) = miner_scene(ItemKind::CanisterDepot);
    run_until(&mut app, 64 * 60, |app| {
        has_set_up(app, ai, ItemKind::CanisterDepot)
    });
    app.update();
    let (rig, _) = machines_of(&mut app, "Miner")[0];
    let away = pos(&app, rig) + Vec2::new(-70.0, -30.0);
    teleport(&mut app, ai, away);
    let thief_at = pos(&app, rig) + Vec2::new(0.0, -14.0);
    let thief = spawn_named_ship(&mut app, "Thief", thief_at);
    let mut answered = false;
    run_until(&mut app, 64 * 12, |app| {
        harm(app, thief, rig);
        answered |= matches!(ai_goal(app, ai), AiGoal::Guard { .. });
        is_fighting(ai_goal(app, ai))
    });
    assert!(answered, "goes to look");
    assert!(is_fighting(ai_goal(&app, ai)), "{:?}", ai_goal(&app, ai));
}

/// A rig and a full canister of a player who is away: a hunter carries both off, a miner
/// neither. With the player's sentry over them, the hunter leaves them alone.
#[test]
fn ai_robs_an_unguarded_operation() {
    for (temperament, guarded) in [
        (Temperament::Hunter, false),
        (Temperament::Hunter, true),
        (Temperament::Miner, false),
    ] {
        let mut app = empty_app();
        let rock = spawn_test_asteroid(&mut app, Vec2::ZERO, 6.0);
        let player = spawn_named_ship(&mut app, "Player", Vec2::new(0.0, -14.0));
        app.update();
        set_deposit(&mut app, rock, DepositKind::Brack);
        let rig = set_test_rig(&mut app, player);
        if guarded {
            // On the side the robber comes round to the rig.
            teleport(&mut app, player, Vec2::new(-7.0, -13.0));
            app.update();
            give_items(&mut app, player, ItemKind::SentryKit, 1);
            assert!(use_sentry_kit(&mut app, player, Vec2::new(4.0, 9.0)).is_some());
        }
        teleport(&mut app, player, Vec2::new(0.0, 200.0));
        let ai = spawn_test_ai(&mut app, Vec2::new(0.0, -45.0));
        app.world_mut().entity_mut(ai).insert(Name::new("Robber"));
        temper(&mut app, ai, temperament);
        // The theft takes 20 s.
        let mut robbed = false;
        let stolen = happens_within(&mut app, 64 * 25, |app| {
            robbed |=
                matches!(ai_goal(app, ai), AiGoal::StealMachine { machine } if machine == rig);
            app.world().get_entity(rig).is_err()
        });
        let expected = temperament == Temperament::Hunter && !guarded;
        assert_eq!(
            (robbed, stolen),
            (expected, expected),
            "{temperament:?}, guarded {guarded}: {:?}",
            ai_goal(&app, ai)
        );
    }
}

/// A hunter steals a depot whichever of its top berths are taken, from either side, without
/// its beam catching one of the canisters. They are empty, so it doesn't want them.
#[test]
fn ai_steals_a_depot_with_canisters_in_its_top_berths() {
    // With 7, the left flank is full and the top berth of the right one is free.
    for (moored, x) in [(8, -25.0), (7, 25.0)] {
        let (mut app, owner, depot) = depot_setup();
        // The small rock would spin at the pull of the beam.
        let rock = app.world().get::<Machine>(depot).unwrap().rock().unwrap();
        app.world_mut()
            .entity_mut(rock)
            .insert(avian2d::prelude::RigidBody::Static);
        let canisters = moor_canisters(&mut app, depot, moored, 0);
        teleport(&mut app, owner, Vec2::new(0.0, 200.0));
        let ai = spawn_test_ai(&mut app, Vec2::new(x, -12.0));
        app.world_mut().entity_mut(ai).insert(Name::new("Robber"));
        temper(&mut app, ai, Temperament::Hunter);
        let mut caught_a_canister = false;
        run_until(&mut app, 64 * 40, |app| {
            let is_packed_up = app.world().get_entity(depot).is_err();
            caught_a_canister |=
                !is_packed_up && !canisters.iter().all(|&canister| is_moored(app, canister));
            is_packed_up
        });
        assert!(!caught_a_canister, "{moored} moored, from x = {x}");
        assert_eq!(
            item_count(&app, ai, ItemKind::CanisterDepot),
            1,
            "{moored} moored, from x = {x}: {:?}",
            ai_goal(&app, ai)
        );
    }
}

/// Of a rival's canister and one that is nobody's, a hunter takes both, a miner the latter only.
#[test]
fn ai_miner_takes_only_canisters_that_are_nobodys() {
    for (temperament, takes) in [(Temperament::Hunter, 2), (Temperament::Miner, 1)] {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        app.world_mut().entity_mut(ai).insert(Name::new("Pilot"));
        temper(&mut app, ai, temperament);
        app.update();
        spawn_loose_canister(&mut app, Vec2::new(-12.0, 8.0), 40);
        spawn_pushed_out_canister(&mut app, "Player", Vec2::new(12.0, 8.0), 40);
        run_ticks(&mut app, 64 * 20);
        assert_eq!(mounts(&app, ai).mounted().count(), takes, "{temperament:?}");
    }
}

/// Damaged but not in danger, a pilot repairs only once no enemy can see it; with its hull
/// nearly gone, it doesn't wait.
#[test]
fn ai_repairs_out_of_sight_if_it_can_wait() {
    on_several_seeds(|seed| {
        let scene = |hull: f32| {
            let mut app = empty_app();
            app.insert_resource(SimRng::from_seed(seed));
            let ai = spawn_test_ai(&mut app, Vec2::ZERO);
            let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 45.0));
            app.update();
            app.update();
            give_items(&mut app, ai, ItemKind::RepairKit, 1);
            let mut health = app.world_mut().get_mut::<Health>(ai).unwrap();
            health.current = health.max * hull;
            (app, ai, enemy)
        };
        let (mut app, ai, enemy) = scene(0.6);
        for _ in 0..64 * 2 {
            app.update();
            assert_eq!(item_use(&app, ai), ItemUse::Idle, "watched");
        }
        // Gone for good: anywhere else the pilot might wander within sight of it.
        app.world_mut().despawn(enemy);
        // Once it no longer minds the enemy it lost.
        let suspicion_ticks = app.world().resource::<AiConfig>().suspicion_ticks;
        let patience = suspicion_ticks + 64 * 3;
        assert!(uses_item(&mut app, ai, ItemKind::RepairKit, patience));

        let (mut app, ai, _) = scene(0.2);
        assert!(uses_item(&mut app, ai, ItemKind::RepairKit, 64 * 2));
    });
}
