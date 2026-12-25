//! How matches start and end, and the world they start in.

use std::time::Duration;

use bevy::prelude::*;
use kyper_sim::arena::{ArenaConfig, ArenaPart, GridCell};
use kyper_sim::health::DamageKind;
use kyper_sim::prelude::*;

use crate::common::*;

#[test]
fn ai_ships_wear_different_colors_by_the_seed() {
    let colors = |seed| {
        let mut app = match_app(MatchSettings {
            ai_count: 4,
            seed: Some(seed),
            ..default()
        });
        for _ in 0..3 {
            app.update();
        }
        let world = app.world_mut();
        let mut ships = world.query::<(&Name, &ShipColor)>();
        let mut colors: Vec<(String, ShipColor)> = ships
            .iter(world)
            .map(|(name, &color)| (name.to_string(), color))
            .collect();
        colors.sort_by(|(a, _), (b, _)| a.cmp(b));
        colors
    };
    let first = colors(5);
    let different: std::collections::HashSet<ShipColor> =
        first.iter().map(|&(_, color)| color).collect();
    assert_eq!((first.len(), different.len()), (4, 4), "{first:?}");
    assert_eq!(first, colors(5));
}

#[test]
fn match_ends_when_the_time_is_up() {
    let mut app = match_app(MatchSettings {
        ai_count: 1,
        duration: Duration::from_secs(1),
        seed: Some(1),
        ..default()
    });
    for _ in 0..(kyper_sim::TICK_HZ as u32 + 3) {
        app.update();
    }
    assert_eq!(match_state(&app), MatchState::Idle);
    let results = app.world().resource::<MatchResults>();
    assert_eq!(results.seed, 1);
    assert_eq!(results.ships.len(), 1);
    assert_eq!(results.ships[0].name, "AI 1");
    assert_eq!(results.ships[0].fate, ShipFate::Stranded);
    assert!(world_snapshot(&mut app).is_empty());
}

#[test]
fn the_match_ends_once_every_ship_is_out() {
    let mut app = match_app(MatchSettings {
        ai_count: 0,
        seed: Some(1),
        ..default()
    });
    app.update();
    let config = app.world().resource::<ShipConfig>().clone();
    let ships: Vec<Entity> = [Vec2::new(-5.0, 0.0), Vec2::new(5.0, 0.0)]
        .into_iter()
        .map(|position| {
            let mut commands = app.world_mut().commands();
            spawn_ship(&mut commands, &config, position)
        })
        .collect();
    app.world_mut().flush();
    app.update();

    destroy_ship(&mut app, ships[0]);
    assert!(matches!(
        app.world().get::<ShipInactive>(ships[0]),
        Some(ShipInactive::Destroyed { .. })
    ));
    assert_eq!(
        match_state(&app),
        MatchState::Running,
        "one ship is still in"
    );

    destroy_ship(&mut app, ships[1]);
    linger_after_the_last_player(&mut app);
    let results = app.world().resource::<MatchResults>();
    assert!(
        results
            .ships
            .iter()
            .all(|ship| matches!(ship.fate, ShipFate::Destroyed { .. }))
    );
}

/// A ship destroyed by another's hits counts as that ship's kill, and the results name
/// who destroyed it.
#[test]
fn the_results_credit_a_kill_to_the_ship_that_made_it() {
    let mut app = match_app(MatchSettings {
        ai_count: 0,
        seed: Some(1),
        ..default()
    });
    app.update();
    let config = app.world().resource::<ShipConfig>().clone();
    let [hunter, prey] = [
        ("Hunter", Vec2::new(-5.0, 0.0)),
        ("Prey", Vec2::new(5.0, 0.0)),
    ]
    .map(|(name, position)| {
        let mut commands = app.world_mut().commands();
        let ship = spawn_ship(&mut commands, &config, position);
        commands.entity(ship).insert(Name::new(name));
        ship
    });
    app.world_mut().flush();
    app.update();

    for _ in 0..2 {
        app.world_mut().write_message(kyper_sim::health::Damage {
            target: prey,
            amount: 1000.0,
            point: Vec2::ZERO,
            direction: Vec2::X,
            area: HitArea::Point,
            source: Some(hunter),
            kind: DamageKind::Force,
        });
    }
    for _ in 0..3 {
        app.update();
    }
    destroy_ship(&mut app, hunter);
    linger_after_the_last_player(&mut app);

    let results = app.world().resource::<MatchResults>();
    let result = |name: &str| results.ships.iter().find(|ship| ship.name == name).unwrap();
    assert_eq!(result("Hunter").kills, 1);
    assert_eq!(result("Hunter").fate, ShipFate::Destroyed { by: None });
    assert_eq!(result("Prey").kills, 0);
    assert_eq!(
        result("Prey").fate,
        ShipFate::Destroyed {
            by: Some(Killer::Ship("Hunter".into()))
        }
    );
}

/// The match goes on for a moment after the last player is out, so they see it, then
/// ends.
fn linger_after_the_last_player(app: &mut App) {
    let linger_ticks = (kyper_sim::match_loop::OUT_LINGER_SECS * kyper_sim::TICK_HZ).round() as u64;
    for _ in 0..linger_ticks - 2 {
        app.update();
    }
    assert_eq!(match_state(app), MatchState::Running, "still lingering");
    for _ in 0..4 {
        app.update();
    }
    assert_eq!(match_state(app), MatchState::Idle);
}

/// What holds for the world of any match as it starts, on several seeds. Each check stands by the
/// tests of what it is about.
#[test]
fn every_match_starts_as_it_should() {
    let starts = on_several_seeds(|seed| {
        let mut app = match_app(MatchSettings {
            ai_count: 3,
            seed: Some(seed),
            ..default()
        });
        app.update();
        assert_no_hazard_starts_near_a_spawn(&mut app);
        assert_rich_veins_are_hidden(&mut app);
        assert_gas_rocks_hold_nothing_else(&mut app);
        assert_empty_canisters_float_loose(&mut app);
        assert_mines_are_clear_of_rocks(&mut app);
        assert_sentries_stand_on_rich_rocks(&mut app);
        assert_wrecks_and_satellites_are_placed(&mut app);
        (count_motherlodes(&mut app), field_spread(&mut app))
    });
    let (motherlodes, spreads): (Vec<usize>, Vec<FieldSpread>) = starts.into_iter().unzip();
    let motherlodes_per_match = SubstanceConfig::default().motherlodes;
    assert!(
        motherlodes
            .iter()
            .all(|count| motherlodes_per_match.contains(count))
    );
    assert!(
        motherlodes.contains(&1) && motherlodes.contains(&2),
        "{motherlodes:?}"
    );
    assert_open_ring_is_nearly_empty(&spreads);
}

/// Nothing that hurts ships starts near where they spawn: the players round the origin, the
/// AI ships at theirs.
fn assert_no_hazard_starts_near_a_spawn(app: &mut App) {
    use avian2d::prelude::Position;
    let field = app
        .world()
        .resource::<kyper_sim::asteroid::AsteroidFieldConfig>()
        .clone();
    let hazards: Vec<Vec2> = app
        .world_mut()
        .query_filtered::<&Position, Or<(With<Mine>, With<Seeker>, With<Grappler>)>>()
        .iter(app.world())
        .map(|position| position.0)
        .collect();
    let ai_spawns: Vec<Vec2> = app
        .world_mut()
        .query_filtered::<&Position, With<AiPilot>>()
        .iter(app.world())
        .map(|position| position.0)
        .collect();
    assert!(hazards.len() > 20 && ai_spawns.len() == 3);
    for hazard in &hazards {
        assert!(hazard.length() > field.hazard_clearance, "{hazard}");
        // AI spawns are as far from the mines and seekers as the field lets them be;
        // grapplers keep the full distance.
        for spawn in &ai_spawns {
            assert!(spawn.distance(*hazard) > 20.0, "{spawn} {hazard}");
        }
    }
}

/// Where the rocks of a match are as it starts, and how many derelicts and canisters are loose
/// in the ring round the field.
struct FieldSpread {
    rocks_per_quarter: [usize; 4],
    rocks_in_corners: usize,
    in_ring: usize,
}

/// The rocks of a match fill the asteroid field, corners included, and leave the ring round
/// it open. So does what goes with them, but for a few derelicts and loose canisters.
fn field_spread(app: &mut App) -> FieldSpread {
    use avian2d::prelude::Position;
    let arena = ArenaConfig::default();
    let mut rocks_per_quarter = [0; 4];
    let mut rocks_in_corners = 0;
    let mut rocks = app.world_mut().query::<(&Position, &AsteroidShape)>();
    let rocks: Vec<(Vec2, f32)> = rocks
        .iter(app.world())
        .map(|(position, shape)| (position.0, shape.reach()))
        .collect();
    assert!(rocks.len() > 120, "{} rocks", rocks.len());
    for (rock, reach) in rocks {
        // It may have drifted a little in the first tick.
        assert!(
            arena.distance_to_edge(ArenaPart::Field, rock) >= reach - 0.1,
            "a rock at {rock} reaches into the ring"
        );
        rocks_per_quarter[usize::from(rock.x > 0.0) + 2 * usize::from(rock.y > 0.0)] += 1;
        rocks_in_corners += usize::from(rock.abs().min_element() > 150.0);
    }
    let mut hazards = app.world_mut().query_filtered::<&Position, Or<(
        With<Mine>,
        With<Seeker>,
        With<Grappler>,
        With<Nest>,
        With<AiPilot>,
    )>>();
    for hazard in hazards.iter(app.world()) {
        assert!(
            arena.is_inside(ArenaPart::Field, hazard.0, 0.0),
            "{}",
            hazard.0
        );
    }
    let mut loose = app
        .world_mut()
        .query_filtered::<&Position, Or<(With<Derelict>, With<Canister>)>>();
    let in_ring = loose
        .iter(app.world())
        .filter(|position| !arena.is_inside(ArenaPart::Field, position.0, 0.0))
        .count();
    FieldSpread {
        rocks_per_quarter,
        rocks_in_corners,
        in_ring,
    }
}

/// That all the matches together leave the ring open and the field full. A single one may roll
/// an odd one.
fn assert_open_ring_is_nearly_empty(spreads: &[FieldSpread]) {
    let rocks_per_quarter: [usize; 4] = std::array::from_fn(|quarter| {
        spreads
            .iter()
            .map(|spread| spread.rocks_per_quarter[quarter])
            .sum()
    });
    let rocks_in_corners: usize = spreads.iter().map(|spread| spread.rocks_in_corners).sum();
    let in_ring: usize = spreads.iter().map(|spread| spread.in_ring).sum();
    // About 135 a match.
    assert!(
        rocks_per_quarter.iter().all(|&count| count > 180),
        "{rocks_per_quarter:?}"
    );
    // A sixteenth of the field, less for the big ones.
    assert!(rocks_in_corners > 30, "{rocks_in_corners}");
    assert!((16..120).contains(&in_ring), "{in_ring} in the ring");
}

/// What drifts past the edge comes back: straight in at a side, diagonally at a corner.
#[test]
fn the_boundary_pushes_bodies_back_in_at_a_side_and_in_a_corner() {
    let mut app = small_arena_app();
    let arena = app.world().resource::<ArenaConfig>().clone();
    let substances = Pickup::Substances {
        kind: SubstanceKind::Brack,
        units: 1,
    };
    let bodies = [
        (
            spawn_test_asteroid(&mut app, Vec2::new(60.0, 10.0), 2.0),
            Vec2::NEG_X,
        ),
        (
            spawn_test_asteroid(&mut app, Vec2::new(-60.0, 60.0), 2.0),
            Vec2::new(1.0, -1.0).normalize(),
        ),
        (
            spawn_test_pickup(&mut app, Vec2::new(-60.0, -60.0), substances),
            Vec2::ONE.normalize(),
        ),
    ];
    for _ in 0..16 {
        app.update();
    }
    for (body, inward) in bodies {
        let velocity = app
            .world()
            .get::<avian2d::prelude::LinearVelocity>(body)
            .unwrap();
        assert!(
            velocity.normalize().dot(inward) > 0.99,
            "pushed {inward}: {velocity:?}"
        );
    }
    for _ in 0..64 * 2 {
        app.update();
    }
    for (body, _) in bodies {
        let at = pos(&app, body);
        assert!(arena.is_inside(ArenaPart::Whole, at, 0.0), "back in: {at}");
    }
}

/// A match starts with its extraction zones at the edge, clear of the megastructure, and
/// nothing placed in them.
#[test]
fn extraction_zones_start_clear() {
    use avian2d::prelude::Position;
    for seed in 1..=4 {
        let mut app = match_app(MatchSettings {
            ai_count: 0,
            seed: Some(seed),
            ..default()
        });
        app.insert_resource(MegastructureConfig {
            layout: MegastructureLayout::WreckedSpar,
        });
        app.update();
        let config = app.world().resource::<ExtractionZoneConfig>().clone();
        let zones: Vec<ExtractionZone> = app
            .world_mut()
            .query::<&ExtractionZone>()
            .iter(app.world())
            .copied()
            .collect();
        assert_eq!(zones.len(), config.count, "seed {seed}");
        let footprint = app
            .world()
            .resource::<kyper_sim::megastructure::MegastructureFootprint>();
        for zone in &zones {
            assert!(
                footprint.is_clear(
                    zone.centre(),
                    GridCell::SIZE * std::f32::consts::FRAC_1_SQRT_2
                ),
                "seed {seed}"
            );
        }
        let rocks: Vec<(Vec2, f32)> = app
            .world_mut()
            .query::<(&Position, &AsteroidShape)>()
            .iter(app.world())
            .map(|(position, shape)| {
                let radius = shape
                    .vertices
                    .iter()
                    .map(|v| v.length())
                    .fold(0.0, f32::max);
                (position.0, radius)
            })
            .collect();
        assert!(!rocks.is_empty());
        for (rock, radius) in rocks {
            assert!(
                zones.iter().all(|zone| zone.is_clear(rock, radius)),
                "seed {seed}: a rock at {rock}"
            );
        }
        let placed: Vec<Vec2> = app
            .world_mut()
            .query_filtered::<&Position, Or<(
                With<Mine>,
                With<Seeker>,
                With<Grappler>,
                With<Derelict>,
                With<Nest>,
                With<Canister>,
            )>>()
            .iter(app.world())
            .map(|position| position.0)
            .collect();
        assert!(placed.len() > 20);
        for at in placed {
            assert!(
                zones.iter().all(|zone| !zone.contains(at)),
                "seed {seed}: something placed at {at}"
            );
        }
    }
}

/// AI ships don't keep a match going once the players are out. How the ones still
/// in play would have done is unknown; the others keep their fate.
#[test]
fn the_match_ends_once_the_players_are_out_even_with_ai_flying() {
    let (mut app, player) = match_with_a_player_and_ai_ships(4);
    let ai_ship = |app: &mut App, name: &str| {
        let mut ships = app.world_mut().query::<(Entity, &Name)>();
        let mut ships = ships.iter(app.world());
        ships.find(|(_, ship)| ship.as_str() == name).unwrap().0
    };
    let [aboard, extracted, destroyed] =
        ["AI 2", "AI 3", "AI 4"].map(|name| ai_ship(&mut app, name));

    destroy_ship(&mut app, destroyed);
    destroy_ship(&mut app, player);
    app.world_mut()
        .entity_mut(aboard)
        .insert(ShipInactive::Aboard);
    app.world_mut()
        .entity_mut(extracted)
        .insert(ShipInactive::Extracted {
            banked: Substances::NONE,
        });
    linger_after_the_last_player(&mut app);
    assert_eq!(
        fates(&app),
        [
            ("AI 1", ShipFate::Unknown { earlier_runs: 0 }),
            ("AI 2", ShipFate::Unknown { earlier_runs: 0 }),
            ("AI 3", ShipFate::Extracted),
            ("AI 4", ShipFate::Destroyed { by: None }),
            ("P1", ShipFate::Destroyed { by: None }),
        ]
        .map(|(name, fate)| (name.to_owned(), fate))
    );
}

/// The results tell that a pilot still in play was on a later run, as the gear it took in is
/// settled then.
#[test]
fn a_match_cut_short_knows_the_earlier_runs_of_ai_ships() {
    let (mut app, player) = match_with_a_player_and_ai_ships(1);
    let pilot = app
        .world_mut()
        .query_filtered::<Entity, With<AiPilot>>()
        .single(app.world())
        .unwrap();
    app.world_mut().resource_mut::<AiConfig>().next_run = Some(NextRunConfig {
        after_ticks: 64,
        least_left_ticks: 0,
    });
    destroy_ship(&mut app, pilot);
    run_until_next_run(&mut app, pilot);
    destroy_ship(&mut app, player);
    linger_after_the_last_player(&mut app);
    assert_eq!(
        fates(&app),
        [
            ("AI 1".to_owned(), ShipFate::Unknown { earlier_runs: 1 }),
            ("P1".to_owned(), ShipFate::Destroyed { by: None }),
        ]
    );
}

/// The last player goes out so shortly before the time is up that the match isn't cut short.
#[test]
fn ships_in_play_are_stranded_if_the_last_player_goes_out_just_before_the_end() {
    let (mut app, player) = match_with_a_player_and_ai_ships(1);
    end_match_in_ticks(&mut app, 64);
    destroy_ship(&mut app, player);
    run_until(&mut app, 64, |app| match_state(app) == MatchState::Idle);
    assert_eq!(
        fates(&app),
        [
            ("AI 1".to_owned(), ShipFate::Stranded),
            ("P1".to_owned(), ShipFate::Destroyed { by: None }),
        ]
    );
}

/// A running match with a player's ship, `P1`, and AI ships.
fn match_with_a_player_and_ai_ships(ai_count: usize) -> (App, Entity) {
    let mut app = match_app(MatchSettings {
        ai_count,
        seed: Some(1),
        ..default()
    });
    app.update();
    let config = app.world().resource::<ShipConfig>().clone();
    let mut commands = app.world_mut().commands();
    let player = spawn_ship(&mut commands, &config, Vec2::new(-5.0, 0.0));
    commands.entity(player).insert(Name::new("P1"));
    app.world_mut().flush();
    app.update();
    (app, player)
}

/// An AI pilot flies another run a while after its last one ended, as
/// long as there is time for it; a player is out.
#[test]
fn ai_pilots_fly_on_while_there_is_time() {
    let (mut app, player) = match_with_a_player_and_ai_ships(1);
    let pilot = app
        .world_mut()
        .query_filtered::<Entity, With<AiPilot>>()
        .single(app.world())
        .unwrap();
    // Keeps the match going when `P1` is out.
    let config = app.world().resource::<ShipConfig>().clone();
    let other = spawn_ship(
        &mut app.world_mut().commands(),
        &config,
        Vec2::new(5.0, 0.0),
    );
    app.world_mut().flush();
    app.world_mut().resource_mut::<AiConfig>().next_run = Some(NextRunConfig {
        after_ticks: 64,
        least_left_ticks: 640,
    });
    let next_run_tick = |app: &App| app.world().get::<AiPilot>(pilot).unwrap().next_run_tick;
    // A miner brings machines for another operation.
    temper(&mut app, pilot, Temperament::Miner);
    destroy_ship(&mut app, player);
    destroy_ship(&mut app, pilot);
    assert!(app.world().get::<ShipInactive>(pilot).is_some());
    assert!(next_run_tick(&app).is_some());
    run_until(&mut app, 128, |app| {
        app.world().get::<ShipInactive>(pilot).is_none()
    });
    assert!(app.world().get::<ShipInactive>(pilot).is_none());
    assert_eq!(next_run_tick(&app), None);
    assert!(app.world().get::<ShipInactive>(player).is_some());
    assert_eq!(health(&app, pilot), main_strength(&app, pilot));
    assert_eq!(shield(&app, pilot), config.max_shield);
    assert!(pos(&app, pilot).distance(pos(&app, other)) > 40.0);
    assert_eq!(item_count(&app, pilot, ItemKind::MiningRig), 2);

    // Too late for another one.
    let end_tick = app.world().resource::<RunningMatch>().end_tick();
    app.world_mut()
        .resource_mut::<AiConfig>()
        .next_run
        .as_mut()
        .unwrap()
        .least_left_ticks = end_tick as u32;
    destroy_ship(&mut app, pilot);
    assert!(app.world().get::<ShipInactive>(pilot).is_some());
    assert_eq!(next_run_tick(&app), None);
}

/// Also with several frames per tick, a miner comes back with machines that fit its hold.
#[test]
fn ai_miner_comes_back_with_machines_at_any_frame_rate() {
    const FRAMES_PER_TICK: u32 = 4;
    let mut app = empty_app();
    spawn_bystander(&mut app);
    let miner = spawn_test_ship(&mut app, Vec2::ZERO);
    // Its next run's fitting has another hold than the one it is destroyed with.
    app.world_mut()
        .entity_mut(miner)
        .insert(StockFitting::Light.fitting());
    app.update();
    hand_to_pilot(&mut app, miner);
    temper(&mut app, miner, Temperament::Miner);
    destroy_ship(&mut app, miner);
    assert!(app.world().get::<ShipInactive>(miner).is_some());
    let hold_of_last_run = app.world().get::<Hold>(miner).unwrap().capacity_grams();

    run_frames_per_tick(&mut app, FRAMES_PER_TICK);
    run_until(&mut app, (64 + 5) * FRAMES_PER_TICK, |app| {
        app.world().get::<ShipInactive>(miner).is_none()
    });
    assert!(app.world().get::<ShipInactive>(miner).is_none(), "back");
    // Into the next ticks, which could still spill what doesn't fit.
    run_ticks(&mut app, 2 * FRAMES_PER_TICK);
    assert_eq!(item_count(&app, miner, ItemKind::MiningRig), 2);
    let hold = app.world().get::<Hold>(miner).unwrap();
    assert!(hold.capacity_grams() > hold_of_last_run);
    assert!(HoldConfig::default().gear_grams(&hold.gear()) <= hold.capacity_grams());
}

/// How each ship's run ended, by name.
fn fates(app: &App) -> Vec<(String, ShipFate)> {
    let results = app.world().resource::<MatchResults>();
    let ships = results.ships.iter();
    ships
        .map(|ship| (ship.name.clone(), ship.fate.clone()))
        .collect()
}

/// How many motherlodes a match has: big rocks that keep four rigs busy.
fn count_motherlodes(app: &mut App) -> usize {
    let substances = app.world().resource::<SubstanceConfig>().clone();
    let drill = app.world().resource::<DrillConfig>().clone();
    let rig = app.world().resource::<RigConfig>().clone();
    let mut rocks = app
        .world_mut()
        .query::<(&AsteroidShape, &SubstanceDeposit)>();
    let motherlodes: Vec<_> = rocks
        .iter(app.world())
        .filter(|(_, deposit)| substances.is_motherlode(deposit, &drill))
        .collect();
    for (shape, deposit) in &motherlodes {
        assert!(shape.area() > 200.0, "{} m²", shape.area());
        assert!(deposit.richness >= 4.0 * rig.rate(RigKind::Mining, deposit.kind, &drill));
    }
    let deposits = rocks.iter(app.world()).count();
    assert!(deposits > 8 + motherlodes.len(), "{deposits}");
    motherlodes.len()
}

fn assert_empty_canisters_float_loose(app: &mut App) {
    let per_ship = app.world().resource::<CanisterConfig>().loose_per_ship;
    let found = canisters(app);
    assert_eq!(found.len(), per_ship * 3);
    assert!(
        found
            .iter()
            .all(|(_, canister)| canister.substances.is_empty())
    );
}

/// Every match hides a few rare and exotic veins, richer than what shows, in rocks without a
/// deposit to see.
fn assert_rich_veins_are_hidden(app: &mut App) {
    let drill = app.world().resource::<DrillConfig>().clone();
    let config = app.world().resource::<SubstanceConfig>().clone();
    let mut veins = app
        .world_mut()
        .query::<(&HiddenVein, Has<SubstanceDeposit>)>();
    let veins: Vec<_> = veins.iter(app.world()).collect();
    for kind in DepositKind::BY_WORTH {
        let count = veins.iter().filter(|(vein, _)| vein.0.kind == kind).count();
        assert_eq!(count, config.hidden_veins(kind), "{kind:?}");
    }
    for (vein, shows) in veins {
        assert!(!shows);
        assert!(vein.0.drills_fed(&drill) >= *config.drills_fed.end());
        assert!(!config.is_motherlode(&vein.0, &drill));
    }
}

fn assert_mines_are_clear_of_rocks(app: &mut App) {
    use avian2d::prelude::Position;
    let world = app.world_mut();
    let mines: Vec<(MineKind, Vec2)> = world
        .query_filtered::<(&MineKind, &Position), With<Mine>>()
        .iter(world)
        .map(|(kind, position)| (*kind, position.0))
        .collect();
    let config = MineConfig::default();
    assert_eq!(mines.len(), config.count);
    // EMP mines only come from ships.
    assert!(mines.iter().all(|(kind, _)| *kind == MineKind::Field));

    let rocks: Vec<(Vec2, f32)> = world
        .query::<(&Position, &AsteroidShape)>()
        .iter(world)
        .map(|(position, shape)| (position.0, shape.reach()))
        .collect();
    assert!(!rocks.is_empty());
    for (_, mine) in mines {
        for &(rock, reach) in &rocks {
            let gap = mine.distance(rock) - reach - config.radius;
            assert!(gap > 0.0, "the mine at {mine} is in the rock at {rock}");
        }
    }
}

fn assert_sentries_stand_on_rich_rocks(app: &mut App) {
    let config = SentryConfig::default();
    let mut sentries = app.world_mut().query_filtered::<&Machine, With<Sentry>>();
    let mounts: Vec<Entity> = sentries
        .iter(app.world())
        .map(|sentry| sentry.rock().expect("sentries start working"))
        .collect();
    assert!(!mounts.is_empty(), "the field should have rich rocks");
    assert!(mounts.len() <= config.count);
    for rock in mounts {
        assert!(
            app.world().get::<SubstanceDeposit>(rock).is_some(),
            "a sentry guards a rock with substances"
        );
    }
}

fn assert_wrecks_and_satellites_are_placed(app: &mut App) {
    let mut derelicts = app.world_mut().query::<&Derelict>();
    let kinds: Vec<(DerelictKind, usize)> = derelicts
        .iter(app.world())
        .map(|derelict| (derelict.kind.clone(), derelict.spots.len()))
        .collect();
    let wrecks: Vec<usize> = kinds
        .iter()
        .filter(|(kind, _)| *kind == DerelictKind::Wreck)
        .map(|(_, spots)| *spots)
        .collect();
    let config = app.world().resource::<SalvageConfig>().clone();
    assert_eq!(wrecks.len(), config.wreck_count);
    assert!(
        wrecks.iter().all(|spots| (3..=4).contains(spots)),
        "wrecks have 3–4 spots: {wrecks:?}"
    );
    assert_eq!(
        kinds
            .iter()
            .filter(|(kind, spots)| *kind == DerelictKind::Satellite && *spots == 1)
            .count(),
        config.satellite_count
    );
}

/// Every match has a few rocks with gas, which hold nothing else.
fn assert_gas_rocks_hold_nothing_else(app: &mut App) {
    let config = app.world().resource::<GasConfig>().clone();
    let mut pockets = app
        .world_mut()
        .query::<(&GasPocket, Has<SubstanceDeposit>, Has<HiddenVein>)>();
    let pockets: Vec<_> = pockets.iter(app.world()).collect();
    assert_eq!(pockets.len(), config.gas_rocks);
    for (pocket, shows, hides) in pockets {
        assert!(config.pocket_units.contains(&pocket.units));
        assert!(!shows && !hides);
    }
}
