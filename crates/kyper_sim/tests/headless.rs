//! The simulation must run without any rendering or windowing (future dedicated server).

use std::time::Duration;

use bevy::{prelude::*, time::TimeUpdateStrategy};
use kyper_sim::arena::{ArenaConfig, ArenaPart, GridCell};
use kyper_sim::fitting::{Bow, Core, Engine, Jets, Segment, Spine, Stern};
use kyper_sim::health::DamageKind;
use kyper_sim::prelude::*;
use kyper_sim::salvage::{HatchPart, Stowage};

/// App whose match starts with the next update: no AI, a fixed seed.
fn headless_app() -> App {
    match_app(MatchSettings {
        ai_count: 0,
        seed: Some(0x6b_7970_6572),
        ..default()
    })
}

fn match_app(settings: MatchSettings) -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, SimPlugin::default()))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / kyper_sim::TICK_HZ,
        )))
        .insert_resource(settings)
        // The scenes the tests build need the arena's middle clear.
        .insert_resource(MegastructureConfig {
            layout: MegastructureLayout::Absent,
        })
        // And no Guards coming in, unless a test wants them.
        .insert_resource(GuardConfig {
            schedule: GuardSchedule::Absent,
            ..default()
        });
    app.finish();
    app.cleanup();
    run_on_one_thread(&mut app);
    start_match(&mut app);
    app
}

/// Many tests run at once, and an app is too small to gain from more threads of its own.
fn run_on_one_thread(app: &mut App) {
    for (_, schedule) in app.world_mut().resource_mut::<Schedules>().iter_mut() {
        schedule.set_executor(bevy::ecs::schedule::SingleThreadedExecutor::new());
    }
}

fn start_match(app: &mut App) {
    app.world_mut()
        .resource_mut::<NextState<MatchState>>()
        .set(MatchState::Running);
}

#[test]
fn ship_thrusts_and_turns_headless() {
    let mut app = headless_app();
    let config = app.world().resource::<ShipConfig>().clone();
    let ship = {
        let mut commands = app.world_mut().commands();
        spawn_ship(&mut commands, &config, Vec2::ZERO)
    };
    app.world_mut().flush();

    // Thrust right, aim down: the hull faces the thrust, the turret the aim.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute { thrust: Vec2::X },
        aim: Vec2::NEG_Y,
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }

    let tf = app.world().get::<Transform>(ship).unwrap();
    assert!(
        tf.translation.x > 0.5,
        "ship should have moved right: {:?}",
        tf.translation
    );
    let heading = (tf.rotation * Vec3::Y).truncate();
    assert!(
        heading.angle_to(Vec2::X).abs() < 0.2,
        "hull should face right: {heading:?}"
    );
    let barrel = app.world().get::<Turret>(ship).unwrap().direction();
    assert!(
        barrel.angle_to(Vec2::NEG_Y).abs() < 0.01,
        "turret should face down: {barrel:?}"
    );

    let asteroids = app
        .world_mut()
        .query::<&Asteroid>()
        .iter(app.world())
        .count();
    assert!(
        asteroids > 20,
        "asteroid field should spawn, got {asteroids}"
    );
}

#[test]
fn same_seed_same_world() {
    let positions = |seed| {
        let mut app = match_app(MatchSettings {
            ai_count: 0,
            seed: Some(seed),
            ..default()
        });
        app.update();
        let mut q = app
            .world_mut()
            .query_filtered::<&Transform, With<Asteroid>>();
        let mut v: Vec<_> = q
            .iter(app.world())
            .map(|t| t.translation.truncate())
            .collect();
        v.sort_by(|a, b| a.x.total_cmp(&b.x));
        v
    };
    assert_eq!(positions(1), positions(1));
    assert_ne!(positions(1), positions(2));
}

#[test]
fn same_seed_same_fog() {
    let clouds = |seed| {
        let mut app = match_app(MatchSettings {
            ai_count: 0,
            seed: Some(seed),
            ..default()
        });
        app.update();
        let mut q = app.world_mut().query::<&FogCloud>();
        q.iter(app.world()).cloned().collect::<Vec<_>>()
    };
    let first = clouds(1);
    assert!(
        (2..=3).contains(&first.len()),
        "two or three clouds, got {}",
        first.len()
    );
    assert_eq!(first, clouds(1));
    assert_ne!(first, clouds(2));
}

/// What else the app has spawned shifts the archetypes' ids, and with them the order a query
/// gives the rocks in. It must not shift the fog.
#[test]
fn same_seed_same_fog_whatever_the_archetypes() {
    #[derive(Component)]
    struct Other<const NUMBER: usize>;

    let clouds = |spawn_others: fn(&mut World)| {
        let mut app = match_app(MatchSettings {
            ai_count: 0,
            seed: Some(6),
            ..default()
        });
        spawn_others(app.world_mut());
        app.update();
        let mut q = app.world_mut().query::<&FogCloud>();
        q.iter(app.world()).cloned().collect::<Vec<_>>()
    };
    let first = clouds(|_| {});
    let others: [fn(&mut World); 4] = [
        |world| {
            world.spawn(Other::<0>);
        },
        |world| {
            world.spawn(Other::<0>);
            world.spawn(Other::<1>);
        },
        |world| {
            world.spawn(Other::<0>);
            world.spawn(Other::<1>);
            world.spawn(Other::<2>);
        },
        |world| {
            world.spawn(Other::<0>);
            world.spawn(Other::<1>);
            world.spawn(Other::<2>);
            world.spawn(Other::<3>);
        },
    ];
    for spawn_others in others {
        assert_eq!(first, clouds(spawn_others));
    }
}

// --- Match loop ------------------------------------------------------------------------

fn match_state(app: &App) -> MatchState {
    *app.world().resource::<State<MatchState>>().get()
}

/// Positions of every ship and asteroid, in a stable order.
fn world_snapshot(app: &mut App) -> Vec<(bool, Vec2)> {
    let mut q = app
        .world_mut()
        .query::<(&Transform, Has<Ship>, Has<Asteroid>)>();
    let mut bodies: Vec<_> = q
        .iter(app.world())
        .filter(|(_, ship, asteroid)| *ship || *asteroid)
        .map(|(tf, ship, _)| (ship, tf.translation.truncate()))
        .collect();
    bodies.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.x.total_cmp(&b.1.x)));
    bodies
}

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
fn matches_with_the_same_seed_start_identically() {
    let mut app = match_app(MatchSettings {
        ai_count: 2,
        seed: Some(5),
        ..default()
    });
    // Play to a tick count rather than a frame count: the fixed timestep's leftover time
    // carries over between matches, so the frame a tick lands on can shift.
    let play = |app: &mut App| {
        app.update();
        while app.world().resource::<SimTick>().0 < 30 {
            app.update();
        }
        assert_eq!(match_state(app), MatchState::Running);
        (*app.world().resource::<SimTick>(), world_snapshot(app))
    };
    let first = play(&mut app);
    assert_eq!(
        first.1.iter().filter(|(ship, _)| *ship).count(),
        2,
        "AI ships spawn"
    );

    app.world_mut()
        .resource_mut::<NextState<MatchState>>()
        .set(MatchState::Idle);
    app.update();
    assert!(
        world_snapshot(&mut app).is_empty(),
        "match entities despawn with the match"
    );
    let ticks = *app.world().resource::<SimTick>();
    app.update();
    assert_eq!(
        *app.world().resource::<SimTick>(),
        ticks,
        "no ticks between matches"
    );

    start_match(&mut app);
    assert_eq!(play(&mut app), first);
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
            ("AI 1", ShipFate::Unknown),
            ("AI 2", ShipFate::Unknown),
            ("AI 3", ShipFate::Extracted),
            ("AI 4", ShipFate::Destroyed { by: None }),
            ("P1", ShipFate::Destroyed { by: None }),
        ]
        .map(|(name, fate)| (name.to_owned(), fate))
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

/// A server or a fast client runs several frames per tick, and most frames have none.
fn run_frames_per_tick(app: &mut App, frames: u32) {
    app.insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / (kyper_sim::TICK_HZ * f64::from(frames)),
    )));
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

/// App whose arena has nothing in it, for controlled scenarios.
fn empty_app() -> App {
    use kyper_sim::asteroid::AsteroidFieldConfig;
    let mut app = headless_app();
    let world = app.world_mut();
    world.resource_mut::<AsteroidFieldConfig>().count = 0;
    world.resource_mut::<MineConfig>().count = 0;
    world.resource_mut::<SeekerConfig>().count = 0;
    world.resource_mut::<SentryConfig>().count = 0;
    world.resource_mut::<GrapplerConfig>().count = 0;
    world.resource_mut::<ScavengerConfig>().nest_count = 0;
    world.resource_mut::<ExtractionZoneConfig>().count = 0;
    let mut salvage = world.resource_mut::<SalvageConfig>();
    (salvage.wreck_count, salvage.satellite_count) = (0, 0);
    let mut fog = world.resource_mut::<FogConfig>();
    (fog.min_clouds, fog.max_clouds) = (0, 0);
    app.update(); // starts the match

    // Zones and clouds have no `Position`, but like all of a match they go when it ends.
    type OfTheMatch = Or<(
        With<avian2d::prelude::Position>,
        With<DespawnOnExit<MatchState>>,
    )>;
    let world = app.world_mut();
    let left: Vec<String> = world
        .query_filtered::<NameOrEntity, OfTheMatch>()
        .iter(world)
        .map(|thing| thing.to_string())
        .collect();
    assert!(left.is_empty(), "set the count of these to 0: {left:?}");

    // So a change to how the match starts doesn't change the rolls in every scenario.
    app.insert_resource(SimRng::from_seed(1));
    app
}

/// Runs `scene` for several seeds at once, to reseed `SimRng` with: for what pilots do, whatever
/// their dice say. A panic names its seed, as the thread's name.
fn on_several_seeds<T: Send>(scene: impl Fn(u64) -> T + Sync) -> Vec<T> {
    std::thread::scope(|scope| {
        let runs: Vec<_> = (1..=8)
            .map(|seed| {
                let scene = &scene;
                std::thread::Builder::new()
                    .name(format!("seed {seed}"))
                    .spawn_scoped(scope, move || scene(seed))
                    .unwrap()
            })
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    })
}

fn spawn_test_asteroid(app: &mut App, position: Vec2, radius: f32) -> Entity {
    use kyper_sim::asteroid::{AsteroidFieldConfig, asteroid_bundle};
    let config = app.world().resource::<AsteroidFieldConfig>().clone();
    let shape = AsteroidShape::procedural(RockFamily::Boulder, 7, radius);
    app.world_mut()
        .spawn(asteroid_bundle(shape, &config, position, 0.0))
        .id()
}

fn total_asteroid_area(app: &mut App) -> (usize, f32) {
    let mut q = app.world_mut().query::<&AsteroidShape>();
    let shapes: Vec<_> = q.iter(app.world()).collect();
    let area = shapes
        .iter()
        .map(|s| kyper_sim::geometry::polygon_area(&s.vertices))
        .sum();
    (shapes.len(), area)
}

#[test]
fn shooting_damages_and_splits_asteroid() {
    let mut app = empty_app();
    let config = app.world().resource::<ShipConfig>().clone();
    let ship = {
        let mut commands = app.world_mut().commands();
        spawn_ship(&mut commands, &config, Vec2::ZERO)
    };
    app.world_mut().flush();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 15.0), 2.0);
    app.update();
    let (_, area_before) = total_asteroid_area(&mut app);
    let hp_before = app.world().get::<Health>(rock).unwrap().current;

    // Ship faces +Y by default; hold fire.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        ..default()
    });
    for _ in 0..30 {
        app.update();
    }
    let hp_now = app.world().get::<Health>(rock).map(|h| h.current);
    assert!(
        hp_now.is_none_or(|hp| hp < hp_before),
        "rock should take damage"
    );

    // Keep firing until the rock is destroyed.
    for _ in 0..600 {
        app.update();
        if app.world().get_entity(rock).is_err() {
            break;
        }
    }
    assert!(
        app.world().get_entity(rock).is_err(),
        "rock should be destroyed"
    );
    app.update();
    let (count, area_after) = total_asteroid_area(&mut app);
    assert!(count >= 1, "rock should leave fragments, got {count}");
    assert!(
        area_after <= area_before + 1e-3 && area_after > area_before * 0.5,
        "fragments should keep most of the area: {area_before} -> {area_after}"
    );
}

#[test]
fn glancing_hit_breaks_a_rock_into_two_real_pieces() {
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 15.0), 4.0);
    app.update();
    let parent = app.world().get::<AsteroidShape>(rock).unwrap().clone();
    // A shot along +X that grazes the top of the rock.
    let top = parent.vertices.iter().map(|v| v.y).fold(f32::MIN, f32::max);
    let position = app
        .world()
        .get::<avian2d::prelude::Position>(rock)
        .unwrap()
        .0;
    app.world_mut().write_message(kyper_sim::health::Destroyed {
        damage: 1000.0,
        area: HitArea::Point,
        entity: rock,
        point: position + Vec2::new(0.0, top * 0.9),
        direction: Vec2::X,
        source: None,
        kind: DamageKind::Force,
    });
    app.update();

    let mut shapes = app.world_mut().query::<&AsteroidShape>();
    let fragments: Vec<AsteroidShape> = shapes.iter(app.world()).cloned().collect();
    assert_eq!(fragments.len(), 2, "both sides survive");
    for fragment in &fragments {
        assert!(
            fragment.area() > parent.area() * 0.15,
            "no sliver: {} of {}",
            fragment.area(),
            parent.area()
        );
        assert!(
            fragment.thickness() > parent.thickness() * 0.2,
            "no sliver: {} thick of {}",
            fragment.thickness(),
            parent.thickness()
        );
        assert!(fragment.height <= parent.height);
    }
}

fn hit(app: &mut App, target: Entity, amount: f32) {
    hit_at(app, target, amount, Vec2::ZERO);
}

fn hit_at(app: &mut App, target: Entity, amount: f32, point: Vec2) {
    app.world_mut().write_message(kyper_sim::health::Damage {
        target,
        amount,
        point,
        direction: Vec2::X,
        area: HitArea::Point,
        source: None,
        kind: DamageKind::Force,
    });
}

/// Two overwhelming hits in one tick: the first breaks the shield, the second the hull. They
/// land in the ship's middle, on its core, so wherever it is, they break no engine or jet.
fn destroy_ship(app: &mut App, ship: Entity) {
    let middle = app
        .world()
        .get::<avian2d::prelude::Position>(ship)
        .unwrap()
        .0;
    hit_at(app, ship, 1000.0, middle);
    hit_at(app, ship, 1000.0, middle);
    for _ in 0..3 {
        app.update();
    }
}

/// A player's ship far off, so that the match goes on once the others are out.
fn spawn_bystander(app: &mut App) -> Entity {
    spawn_test_ship(app, Vec2::new(-180.0, 180.0))
}

/// Everything aboard survives an explosion, for tests of what comes off a ship.
fn spare_what_is_aboard(app: &mut App) {
    app.world_mut()
        .resource_mut::<ShipEndConfig>()
        .survival_chance = 1.0;
}

/// How much damage `ship`'s main parts take in all.
fn main_strength(app: &App, ship: Entity) -> f32 {
    app.world().get::<ShipStats>(ship).unwrap().main_strength
}

fn shield(app: &App, ship: Entity) -> f32 {
    app.world().get::<Shield>(ship).unwrap().charge
}

fn spawn_test_ship(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<ShipConfig>().clone();
    let ship = {
        let mut commands = app.world_mut().commands();
        spawn_ship(&mut commands, &config, position)
    };
    app.world_mut().flush();
    ship
}

fn pos(app: &App, e: Entity) -> Vec2 {
    app.world()
        .get::<Transform>(e)
        .unwrap()
        .translation
        .truncate()
}

fn heading(app: &App, ship: Entity) -> Vec2 {
    (app.world().get::<Transform>(ship).unwrap().rotation * Vec3::Y).truncate()
}

/// Fits `ship` with the cannon, for tests of what its bolts do.
/// Fits `ship` with `kind`.
fn fit_weapon(app: &mut App, ship: Entity, kind: WeaponKind) {
    app.world_mut().get_mut::<Weapons>(ship).unwrap().fit(kind);
}

/// How many substance units `ship`'s empty hold takes.
fn substance_capacity(app: &App, ship: Entity) -> u32 {
    let config = app.world().resource::<HoldConfig>();
    app.world().get::<Hold>(ship).unwrap().capacity_grams() / config.substance_grams
}

fn spawn_test_ship_of(app: &mut App, fitting: Fitting, position: Vec2) -> Entity {
    let ship = spawn_test_ship(app, position);
    app.world_mut().entity_mut(ship).insert(fitting);
    app.world_mut().flush();
    ship
}

/// Rotate-and-thrust: turning spins the hull and stops when let go; thrust pushes along
/// the hull, weaker backwards.
#[test]
fn relative_steering_turns_and_thrusts_along_the_hull() {
    use avian2d::prelude::{AngularVelocity, LinearVelocity};
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let steer = |app: &mut App, thrust: Vec2, turn: f32| {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            steering: Steering::Relative { thrust, turn },
            ..default()
        });
    };

    // Turn left (counter-clockwise) for a quarter second, then let go.
    steer(&mut app, Vec2::ZERO, 1.0);
    for _ in 0..16 {
        app.update();
    }
    let turned = Vec2::Y.angle_to(heading(&app, ship));
    assert!(turned > 0.3, "the hull should turn left: {turned}");
    steer(&mut app, Vec2::ZERO, 0.0);
    for _ in 0..32 {
        app.update();
    }
    let spin = app.world().get::<AngularVelocity>(ship).unwrap().0;
    assert!(spin.abs() < 0.05, "the spin should stop: {spin}");

    // Full throttle: along the hull, not along the world's +Y.
    let facing = heading(&app, ship);
    steer(&mut app, Vec2::Y, 0.0);
    for _ in 0..32 {
        app.update();
    }
    let velocity = app.world().get::<LinearVelocity>(ship).unwrap().0;
    assert!(
        velocity.angle_to(facing).abs() < 0.05,
        "thrust along the hull {facing}: {velocity}"
    );
    let forward_speed = velocity.length();

    // Backwards for as long: slower than forwards.
    app.world_mut()
        .entity_mut(ship)
        .insert(LinearVelocity(Vec2::ZERO));
    steer(&mut app, Vec2::NEG_Y, 0.0);
    for _ in 0..32 {
        app.update();
    }
    let velocity = app.world().get::<LinearVelocity>(ship).unwrap().0;
    assert!(
        velocity.dot(facing) < 0.0 && velocity.length() < forward_speed * 0.7,
        "reverse is weaker: {velocity} vs {forward_speed} forwards"
    );
}

/// Point-and-burn: thrust behind the ship turns the hull round while the retros push
/// weakly; once it faces the thrust, the main engine burns. Holding the heading keeps the
/// hull still and only translates.
#[test]
fn point_steering_turns_then_burns_along_the_hull() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let steer = |app: &mut App, thrust: Vec2, heading: PointHeading| {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            steering: Steering::Point { thrust, heading },
            ..default()
        });
    };
    let velocity = |app: &App| app.world().get::<LinearVelocity>(ship).unwrap().0;

    // Held heading: the hull stays put and the retros push it backwards, gently.
    steer(&mut app, Vec2::NEG_Y, PointHeading::Hold);
    for _ in 0..16 {
        app.update();
    }
    let facing = heading(&app, ship);
    assert!(facing.angle_to(Vec2::Y).abs() < 0.01, "held: {facing}");
    let reversing = velocity(&app);
    assert!(reversing.y < 0.0, "the retros push back: {reversing}");

    // Let go of the heading: the hull turns round, then the main engine takes over.
    app.world_mut()
        .entity_mut(ship)
        .insert(LinearVelocity(Vec2::ZERO));
    steer(&mut app, Vec2::NEG_Y, PointHeading::FollowThrust);
    for _ in 0..16 {
        app.update();
    }
    assert!(
        velocity(&app).y > reversing.y * 1.5,
        "turning round, it is no faster than on the retros: {} vs {reversing}",
        velocity(&app)
    );
    for _ in 0..64 {
        app.update();
    }
    let facing = heading(&app, ship);
    assert!(
        facing.angle_to(Vec2::NEG_Y).abs() < 0.1,
        "the hull faces the thrust: {facing}"
    );
    let speed_before = velocity(&app).y;
    for _ in 0..16 {
        app.update();
    }
    let gained = speed_before - velocity(&app).y;
    assert!(
        gained > -reversing.y * 1.3,
        "facing the thrust, the main engine burns harder than the retros: {gained} vs {}",
        -reversing.y
    );
}

/// Spawns a ship of each fitting side by side, gives them all `input` for `ticks` ticks.
fn fly_fittings(
    app: &mut App,
    fittings: &[Fitting],
    input: ShipInput,
    ticks: usize,
) -> Vec<Entity> {
    let ships: Vec<Entity> = fittings
        .iter()
        .enumerate()
        .map(|(index, fitting)| {
            spawn_test_ship_of(
                app,
                fitting.clone(),
                Vec2::new(index as f32 * 15.0 - 15.0, 0.0),
            )
        })
        .collect();
    app.update();
    for &ship in &ships {
        app.world_mut().entity_mut(ship).insert(input);
    }
    for _ in 0..ticks {
        app.update();
    }
    ships
}

fn fitting(fore: Vec<Segment>, aft: Vec<Segment>, stern: Option<Engine>) -> Fitting {
    Fitting::new(Spine {
        bow: Bow::Basic,
        bow_jets: Jets::Basic,
        fore,
        core: Core::Basic,
        aft,
        stern: Stern {
            engine: stern,
            jets: Jets::Basic,
        },
    })
    .unwrap()
}

/// The stock fittings differ in size and handling: the heavy one is longer and heavier
/// and turns slower than the light one, from its inertia alone.
#[test]
fn stock_fittings_differ_in_size_and_turning() {
    use avian2d::prelude::Mass;
    let mut app = empty_app();
    let turn = ShipInput {
        steering: Steering::Relative {
            thrust: Vec2::ZERO,
            turn: 1.0,
        },
        ..default()
    };
    let ships = fly_fittings(
        &mut app,
        &StockFitting::ALL.map(StockFitting::fitting),
        turn,
        32,
    );
    let masses: Vec<f32> = ships
        .iter()
        .map(|&ship| app.world().get::<Mass>(ship).unwrap().0)
        .collect();
    assert!(
        masses[0] < masses[1] && masses[1] < masses[2],
        "light < medium < heavy: {masses:?}"
    );
    let lengths: Vec<f32> = ships
        .iter()
        .map(|&ship| {
            app.world()
                .get::<ShipStats>(ship)
                .unwrap()
                .bounds()
                .height()
        })
        .collect();
    assert!(
        lengths[2] > lengths[1] * 1.5 && lengths[0] < lengths[1],
        "{lengths:?}"
    );
    let turned: Vec<f32> = ships
        .iter()
        .map(|&ship| Vec2::Y.angle_to(heading(&app, ship)).abs())
        .collect();
    assert!(
        turned[0] > turned[1] && turned[1] > 1.5 * turned[2],
        "light turns fastest, heavy slowest: {turned:?}"
    );
}

/// The same ship with more frame segments has more inertia, so it turns slower, in every
/// steering scheme.
#[test]
fn a_longer_ship_turns_slower() {
    let short = fitting(vec![], vec![], Some(Engine::Large));
    let long = fitting(
        vec![Segment::frame(None), Segment::frame(None)],
        vec![Segment::frame(None), Segment::frame(None)],
        Some(Engine::Large),
    );
    for steering in [
        Steering::Relative {
            thrust: Vec2::ZERO,
            turn: 1.0,
        },
        // Twin-stick: thrust to the left, the hull turns towards it.
        Steering::Absolute {
            thrust: Vec2::NEG_X,
        },
        Steering::Point {
            thrust: Vec2::NEG_X,
            heading: PointHeading::FollowThrust,
        },
    ] {
        let mut app = empty_app();
        let input = ShipInput {
            steering,
            ..default()
        };
        let ships = fly_fittings(&mut app, &[short.clone(), long.clone()], input, 12);
        let turned: Vec<f32> = ships
            .iter()
            .map(|&ship| Vec2::Y.angle_to(heading(&app, ship)))
            .collect();
        assert!(
            turned[0] > 0.1 && turned[1] > 0.0 && turned[0] > 1.5 * turned[1],
            "{steering:?}: the short ship turns faster: {turned:?}"
        );
    }
}

/// Engines on the flanks add their thrust to the stern's.
#[test]
fn more_engines_thrust_harder() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let single = fitting(vec![Segment::frame(None)], vec![], Some(Engine::Large));
    let triple = fitting(
        vec![Segment::frame(Some(Engine::Small))],
        vec![],
        Some(Engine::Large),
    );
    let full_throttle = ShipInput {
        steering: Steering::Relative {
            thrust: Vec2::Y,
            turn: 0.0,
        },
        ..default()
    };
    let ships = fly_fittings(&mut app, &[single, triple], full_throttle, 16);
    let speeds: Vec<f32> = ships
        .iter()
        .map(|&ship| app.world().get::<LinearVelocity>(ship).unwrap().0.y)
        .collect();
    assert!(speeds[1] > speeds[0] * 1.3, "{speeds:?}");
}

/// An engine on one flank pushes off-centre: at full throttle it turns the ship away from
/// it, so the ship turns that way faster than the other, its gyros and jets fighting the
/// engine.
#[test]
fn an_off_centre_engine_turns_the_ship() {
    let lopsided = fitting(
        vec![Segment::Frame {
            left: None,
            right: Some(Engine::Large),
        }],
        vec![Segment::CargoPod, Segment::CargoPod],
        None,
    );
    let turned = [1.0, -1.0].map(|turn| {
        let mut app = empty_app();
        let input = ShipInput {
            steering: Steering::Relative {
                thrust: Vec2::Y,
                turn,
            },
            ..default()
        };
        let ships = fly_fittings(&mut app, std::slice::from_ref(&lopsided), input, 8);
        Vec2::Y.angle_to(heading(&app, ships[0]))
    });
    assert!(
        turned[0] > 0.0 && turned[1] < 0.0 && turned[0] > 1.2 * -turned[1],
        "away from the engine (left) is faster: {turned:?}"
    );
}

/// Each cargo pod adds to the hold.
#[test]
fn cargo_pods_add_hold() {
    let mut app = empty_app();
    let fittings = [
        fitting(vec![], vec![], Some(Engine::Large)),
        fitting(vec![], vec![Segment::CargoPod], Some(Engine::Large)),
        fitting(
            vec![Segment::CargoPod],
            vec![Segment::CargoPod],
            Some(Engine::Large),
        ),
    ];
    let ships = fly_fittings(&mut app, &fittings, ShipInput::default(), 1);
    let holds: Vec<u32> = ships
        .iter()
        .map(|&ship| substance_capacity(&app, ship))
        .collect();
    assert!(
        holds[0] > 0 && holds[1] > holds[0] && holds[2] - holds[1] == holds[1] - holds[0],
        "{holds:?}"
    );
}

#[test]
fn hull_follows_thrust_while_gun_follows_turret() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, ship, WeaponKind::Cannon);
    app.update();

    // Thrust left, aim down: the turret snaps to the aim at once.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::NEG_X,
        },
        aim: Vec2::NEG_Y,
        ..default()
    });
    app.update();
    let barrel = app.world().get::<Turret>(ship).unwrap().direction();
    assert!(
        barrel.angle_to(Vec2::NEG_Y).abs() < 1e-4,
        "the turret should follow the aim at once: {barrel:?}"
    );
    for _ in 0..64 {
        app.update();
    }
    assert!(
        heading(&app, ship).angle_to(Vec2::NEG_X).abs() < 0.1,
        "hull should face the thrust: {:?}",
        heading(&app, ship)
    );

    // Drifting left without thrust, aim released: hull and turret keep their angles.
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    for _ in 0..64 {
        app.update();
    }
    assert!(
        heading(&app, ship).angle_to(Vec2::NEG_X).abs() < 0.1,
        "hull should keep its heading: {:?}",
        heading(&app, ship)
    );
    let barrel = app.world().get::<Turret>(ship).unwrap().direction();
    assert!(
        barrel.angle_to(Vec2::NEG_Y).abs() < 1e-4,
        "turret should keep its angle: {barrel:?}"
    );

    // Brake, then thrust right: the hull turns round, against its drift.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        brake: true,
        ..default()
    });
    for _ in 0..128 {
        app.update();
    }
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute { thrust: Vec2::X },
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }
    assert!(
        heading(&app, ship).angle_to(Vec2::X).abs() < 0.1,
        "hull should turn to the new thrust: {:?}",
        heading(&app, ship)
    );

    // Fire while aiming down: the shot leaves along the turret, not the hull.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::NEG_Y,
        fire: true,
        ..default()
    });
    let velocity_before = app.world().get::<LinearVelocity>(ship).unwrap().0;
    app.update();
    let ship_velocity = app.world().get::<LinearVelocity>(ship).unwrap().0;
    let shot = app
        .world_mut()
        .query_filtered::<&LinearVelocity, With<Projectile>>()
        .single(app.world())
        .expect("one shot")
        .0;
    let relative = shot - ship_velocity;
    assert!(
        relative.angle_to(Vec2::NEG_Y).abs() < 0.01,
        "shot should follow the turret: {relative:?}"
    );
    assert!(
        ship_velocity.y > velocity_before.y,
        "recoil pushes against the barrel: {ship_velocity:?}"
    );
}

fn speed(app: &App, ship: Entity) -> f32 {
    app.world()
        .get::<avian2d::prelude::LinearVelocity>(ship)
        .unwrap()
        .0
        .length()
}

fn brake(app: &App, ship: Entity) -> Brake {
    *app.world().get::<Brake>(ship).unwrap()
}

/// A ship drifting at `velocity`, with no input.
fn spawn_drifting_ship(app: &mut App, velocity: Vec2) -> Entity {
    let ship = spawn_test_ship(app, Vec2::ZERO);
    app.update();
    app.world_mut()
        .get_mut::<avian2d::prelude::LinearVelocity>(ship)
        .unwrap()
        .0 = velocity;
    ship
}

fn press(app: &mut App, ship: Entity, input: ShipInput) {
    app.world_mut().entity_mut(ship).insert(input);
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
}

#[test]
fn a_brake_press_stops_the_ship() {
    let mut app = empty_app();
    let ship = spawn_drifting_ship(&mut app, Vec2::new(20.0, 0.0));
    press(
        &mut app,
        ship,
        ShipInput {
            brake: true,
            ..default()
        },
    );
    assert_eq!(brake(&app, ship), Brake::Engaged);
    for _ in 0..64 {
        app.update();
    }
    assert!(
        speed(&app, ship) < 0.01,
        "a single press should brake to a stop: {}",
        speed(&app, ship)
    );
    assert_eq!(
        brake(&app, ship),
        Brake::Released,
        "stopping releases the brake"
    );
}

/// A full hold is heavy: the same thrust gets a loaded ship going slower, and the same
/// brake takes longer to stop it.
#[test]
fn a_full_hold_makes_the_ship_sluggish() {
    let mut app = empty_app();
    let empty = spawn_test_ship(&mut app, Vec2::new(-20.0, 0.0));
    let loaded = spawn_test_ship(&mut app, Vec2::new(20.0, 0.0));
    let capacity = substance_capacity(&app, loaded);
    app.world_mut()
        .get_mut::<Hold>(loaded)
        .unwrap()
        .set_substances(brack(capacity));
    for ship in [empty, loaded] {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            steering: Steering::Absolute { thrust: Vec2::Y },
            ..default()
        });
    }
    for _ in 0..32 {
        app.update();
    }
    let (empty_speed, loaded_speed) = (speed(&app, empty), speed(&app, loaded));
    assert!(
        loaded_speed < empty_speed * 0.7,
        "loaded {loaded_speed} against empty {empty_speed}"
    );

    // From the same speed, the loaded ship needs longer to brake to a stop.
    for ship in [empty, loaded] {
        app.world_mut()
            .get_mut::<avian2d::prelude::LinearVelocity>(ship)
            .unwrap()
            .0 = Vec2::Y * 15.0;
        app.world_mut().entity_mut(ship).insert(ShipInput {
            brake: true,
            ..default()
        });
    }
    let mut stopped = [None, None];
    for frame in 0..256 {
        app.update();
        for (index, ship) in [empty, loaded].into_iter().enumerate() {
            if stopped[index].is_none() && speed(&app, ship) < 0.01 {
                stopped[index] = Some(frame);
            }
        }
    }
    let [Some(empty_frames), Some(loaded_frames)] = stopped else {
        panic!("both stop: {stopped:?}")
    };
    assert!(
        loaded_frames as f32 > empty_frames as f32 * 1.4,
        "loaded {loaded_frames} against empty {empty_frames} frames"
    );
}

#[test]
fn thrust_cancels_the_brake() {
    let mut app = empty_app();
    let ship = spawn_drifting_ship(&mut app, Vec2::new(20.0, 0.0));
    press(
        &mut app,
        ship,
        ShipInput {
            brake: true,
            ..default()
        },
    );
    press(
        &mut app,
        ship,
        ShipInput {
            steering: Steering::Absolute { thrust: Vec2::Y },
            ..default()
        },
    );
    assert_eq!(brake(&app, ship), Brake::Released);
    for _ in 0..64 {
        app.update();
    }
    assert!(
        speed(&app, ship) > 15.0,
        "the ship should drift on: {}",
        speed(&app, ship)
    );

    // Thrust inside the dead zone doesn't.
    press(
        &mut app,
        ship,
        ShipInput {
            brake: true,
            ..default()
        },
    );
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::Y * 0.05,
        },
        ..default()
    });
    app.update();
    assert_eq!(brake(&app, ship), Brake::Engaged);
}

#[test]
fn a_brake_press_while_stopped_does_nothing() {
    let mut app = empty_app();
    let ship = spawn_drifting_ship(&mut app, Vec2::ZERO);
    press(
        &mut app,
        ship,
        ShipInput {
            brake: true,
            ..default()
        },
    );
    assert_eq!(brake(&app, ship), Brake::Released);
    // Pushed afterwards, it drifts.
    app.world_mut()
        .get_mut::<avian2d::prelude::LinearVelocity>(ship)
        .unwrap()
        .0 = Vec2::X * 5.0;
    for _ in 0..16 {
        app.update();
    }
    assert!(
        speed(&app, ship) > 4.0,
        "the brake should not be engaged: {}",
        speed(&app, ship)
    );
}

#[test]
fn holding_the_brake_keeps_the_ship_still() {
    let mut app = empty_app();
    let ship = spawn_drifting_ship(&mut app, Vec2::new(20.0, 0.0));
    app.world_mut().entity_mut(ship).insert(ShipInput {
        brake: true,
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }
    assert!(
        speed(&app, ship) < 0.01,
        "holding should brake to a stop: {}",
        speed(&app, ship)
    );
    // Pushed while it is held, it brakes again.
    app.world_mut()
        .get_mut::<avian2d::prelude::LinearVelocity>(ship)
        .unwrap()
        .0 = Vec2::X * 5.0;
    for _ in 0..32 {
        app.update();
    }
    assert!(
        speed(&app, ship) < 0.01,
        "a held brake should stop the ship again: {}",
        speed(&app, ship)
    );
}

#[test]
fn beam_reels_in_small_rock() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 0.6);
    app.update();

    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        reel: 1.0,
        ..default()
    });
    for _ in 0..3 {
        app.update();
    }
    assert!(
        matches!(app.world().get::<TractorBeam>(ship), Some(TractorBeam::Attached { target, .. }) if *target == rock),
        "beam should latch onto the rock: {:?}",
        app.world().get::<TractorBeam>(ship)
    );
    let rock_start = pos(&app, rock);
    for _ in 0..128 {
        app.update();
    }
    let gap = pos(&app, rock).distance(pos(&app, ship));
    assert!(gap < 6.0, "rock should be reeled close, gap {gap}");
    assert_eq!(
        shield(&app, ship),
        100.0,
        "the catch doesn't hurt its own ship"
    );
    assert!(
        pos(&app, rock).distance(rock_start) > 3.0,
        "light rock should move a lot"
    );
}

#[test]
fn beam_pulls_ship_to_big_rock() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 25.0), 10.0);
    app.update();
    let rock_start = pos(&app, rock);

    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        reel: 1.0,
        ..default()
    });
    for _ in 0..128 {
        app.update();
    }
    assert!(
        pos(&app, ship).y > 5.0,
        "ship should be pulled towards the rock: {:?}",
        pos(&app, ship)
    );
    let rock_moved = pos(&app, rock).distance(rock_start);
    assert!(
        rock_moved < 0.5,
        "heavy rock should barely move, moved {rock_moved}"
    );
}

#[test]
fn beam_snaps_under_overload() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<BeamConfig>().ship_max_force = 2500.0;
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 8.0);
    app.update();

    // Latch, then thrust away at full power (15 kN > 2.5 kN max rope force).
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        ..default()
    });
    app.update();
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        steering: Steering::Absolute { thrust: -Vec2::Y },
        ..default()
    });
    let mut states = Vec::new();
    for _ in 0..256 {
        app.update();
        let state = *app.world().get::<TractorBeam>(ship).unwrap();
        let tag = format!("{:?}", std::mem::discriminant(&state));
        if states
            .last()
            .map(|(t, _): &(String, TractorBeam)| t != &tag)
            .unwrap_or(true)
        {
            states.push((tag, state));
        }
    }
    assert_eq!(
        app.world().get::<TractorBeam>(ship),
        Some(&TractorBeam::Broken),
        "transitions: {states:?}, destroyed: {:?}",
        app.world().get::<ShipInactive>(ship)
    );
}

#[test]
fn shots_drain_the_shield_before_the_hull() {
    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 10.0));
    app.update();
    app.world_mut().entity_mut(shooter).insert(ShipInput {
        fire: true,
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }
    let config = ShipConfig::default();
    let charge = shield(&app, target);
    assert!(
        charge < config.max_shield,
        "shots should drain the shield (charge {charge})"
    );
    assert!(charge > 0.0, "a second of fire shouldn't break it yet");
    assert_eq!(
        health(&app, target),
        main_strength(&app, target),
        "the parts are behind the shield"
    );
}

/// The surfaces of the `ProjectileHit`s on `target` so far, oldest first.
fn hit_surfaces(app: &mut App, target: Entity) -> Vec<HitSurface> {
    let mut hits = app.world_mut().query::<(Entity, &ProjectileHit)>();
    let mut hits: Vec<_> = hits
        .iter(app.world())
        .filter(|(_, hit)| hit.target == target)
        .map(|(entity, hit)| (entity, hit.surface))
        .collect();
    hits.sort_by_key(|(entity, _)| *entity);
    hits.into_iter().map(|(_, surface)| surface).collect()
}

/// The mining laser burns at full strength up close and weaker the farther its target is,
/// fading out towards its range.
#[test]
fn the_mining_laser_burns_less_the_farther_away() {
    let burnt_at = |distance: f32| {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        fit_weapon(&mut app, ship, WeaponKind::MiningLaser);
        let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, distance), 6.0);
        app.update();
        let health = |app: &App| app.world().get::<Health>(rock).unwrap().current;
        let before = health(&app);
        app.world_mut().entity_mut(ship).insert(ShipInput {
            fire: true,
            ..default()
        });
        for _ in 0..32 {
            app.update();
        }
        before - health(&app)
    };
    // Rock faces about 4 m and 23 m from the muzzle.
    let near = burnt_at(12.0);
    let far = burnt_at(31.0);
    let laser = MiningLaserConfig::default();
    let full = laser.rock_damage_per_second * 0.5;
    assert!(
        (near - full).abs() < full * 0.1,
        "near: {near} of about {full}"
    );
    assert!(
        far > 0.0 && far < near * 0.7,
        "far burns less: {far} against {near}"
    );
}

/// The mining laser burns what its beam reaches every tick:
/// rock fast, a shield slowly, a bare hull at full strength; nothing beyond its range.
#[test]
fn the_mining_laser_burns_rock_fast_and_shields_slowly() {
    let laser = MiningLaserConfig::default();
    let secs = 0.5;
    let ticks = (secs * 64.0) as usize;
    let fire = ShipInput {
        fire: true,
        ..default()
    };

    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, ship, WeaponKind::MiningLaser);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 6.0);
    app.update();
    let health = |app: &App| app.world().get::<Health>(rock).unwrap().current;
    let before = health(&app);
    app.world_mut().entity_mut(ship).insert(fire);
    for _ in 0..ticks {
        app.update();
    }
    let burnt = before - health(&app);
    let expected = laser.rock_damage_per_second * secs;
    assert!(
        (burnt - expected).abs() < expected * 0.1,
        "rock: {burnt} of about {expected}"
    );
    assert_eq!(
        app.world_mut()
            .query::<&Projectile>()
            .iter(app.world())
            .count(),
        0,
        "a beam, no shots"
    );

    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, ship, WeaponKind::MiningLaser);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 8.0));
    app.update();
    let shield = |app: &App| app.world().get::<Shield>(target).unwrap().charge;
    let before = shield(&app);
    app.world_mut().entity_mut(ship).insert(fire);
    for _ in 0..ticks {
        app.update();
    }
    let worn = before - shield(&app);
    let expected = laser.shield_damage_per_second * secs;
    assert!(
        (worn - expected).abs() < expected * 0.1,
        "shield: {worn} of about {expected}"
    );
    app.world_mut().get_mut::<Shield>(target).unwrap().charge = 0.0;
    // What the main parts and the part it burns have left.
    let hull = |app: &App| {
        let absorbing = part_conditions(app, target, |module| module != Module::CargoPod);
        let left: f32 = absorbing.iter().map(|part| part.current).sum();
        app.world().get::<Health>(target).unwrap().current + left
    };
    let before = hull(&app);
    for _ in 0..16 {
        app.update();
    }
    let expected = laser.hull_damage_per_second * 0.25;
    assert!(
        (before - hull(&app) - expected).abs() < expected * 0.1,
        "bare hull: {} of about {expected}",
        before - hull(&app)
    );

    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, ship, WeaponKind::MiningLaser);
    let far = laser.muzzle_offset + laser.range + 4.0;
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, far + 2.0), 2.0);
    app.update();
    let health = |app: &App| app.world().get::<Health>(rock).unwrap().current;
    let before = health(&app);
    app.world_mut().entity_mut(ship).insert(fire);
    for _ in 0..ticks {
        app.update();
    }
    assert_eq!(health(&app), before, "out of reach");
}

/// Every shot leaves a hit marker saying what took it: the shield while it has charge,
/// the hit that empties it too, then the hull; a rock is rock.
#[test]
fn shots_leave_a_hit_saying_what_took_it() {
    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, shooter, WeaponKind::Cannon);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 10.0));
    app.update();
    // One shot short of breaking it.
    let damage = app.world().resource::<CannonConfig>().damage;
    app.world_mut().get_mut::<Shield>(target).unwrap().charge = damage * 0.5;
    app.world_mut().entity_mut(shooter).insert(ShipInput {
        fire: true,
        ..default()
    });
    let mut seen = Vec::new();
    for _ in 0..40 {
        app.update();
        for surface in hit_surfaces(&mut app, target) {
            if seen.len() < 2 && seen.last() != Some(&surface) {
                seen.push(surface);
            }
        }
    }
    assert_eq!(seen, vec![HitSurface::Shield, HitSurface::Hull]);

    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, shooter, WeaponKind::Cannon);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 15.0), 2.0);
    app.update();
    app.world_mut().entity_mut(shooter).insert(ShipInput {
        fire: true,
        ..default()
    });
    for _ in 0..20 {
        app.update();
    }
    let surfaces = hit_surfaces(&mut app, rock);
    assert!(
        !surfaces.is_empty() && surfaces.iter().all(|&surface| surface == HitSurface::Rock),
        "{surfaces:?}"
    );
}

/// The hit that breaks the shield is absorbed whole and exposes the ship; after that,
/// the hull lasts about three gun hits.
#[test]
fn breaking_the_shield_is_a_warning_then_the_hull_goes_fast() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let config = ShipConfig::default();
    let gun_damage = CannonConfig::default().damage;

    hit(&mut app, ship, config.max_shield - 1.0);
    app.update();
    assert_eq!(shield(&app, ship), 1.0);
    let tick = app.world().resource::<SimTick>().0;
    assert!(
        app.world().get::<Exposure>(ship).unwrap().until_tick <= tick,
        "not exposed yet"
    );

    hit(&mut app, ship, 50.0);
    app.update();
    assert_eq!(shield(&app, ship), 0.0, "the shield breaks");
    assert_eq!(
        health(&app, ship),
        main_strength(&app, ship),
        "the breaking hit doesn't carry over"
    );
    let tick = app.world().resource::<SimTick>().0;
    assert!(
        app.world().get::<Exposure>(ship).unwrap().until_tick > tick,
        "the break exposes the ship"
    );

    for _ in 0..3 {
        hit(&mut app, ship, gun_damage);
        app.update();
    }
    assert!(
        app.world().get::<ShipInactive>(ship).is_none(),
        "three hits on the bare core aren't fatal"
    );
    hit(&mut app, ship, gun_damage);
    app.update();
    app.update();
    assert!(
        app.world().get::<ShipInactive>(ship).is_some(),
        "the fourth hit is"
    );
}

#[test]
fn ramming_a_rock_hurts_but_touching_does_not() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 6.0);
    app.update();

    // Fly into it slowly: no damage.
    app.world_mut()
        .entity_mut(ship)
        .insert(avian2d::prelude::LinearVelocity(Vec2::new(0.0, 2.0)));
    for _ in 0..256 {
        app.update();
    }
    assert_eq!(shield(&app, ship), 100.0, "slow contact should not hurt");

    // Back off, then ram it fast.
    app.world_mut().entity_mut(ship).insert((
        avian2d::prelude::Position(Vec2::new(0.0, -10.0)),
        avian2d::prelude::LinearVelocity(Vec2::new(0.0, 25.0)),
    ));
    for _ in 0..128 {
        app.update();
    }
    let charge = shield(&app, ship);
    assert!(
        charge < 100.0,
        "fast impact should hurt the shield (charge {charge})"
    );
    assert_eq!(
        health(&app, ship),
        main_strength(&app, ship),
        "the parts are behind the shield"
    );
}

// --- Resources -------------------------------------------------------------------------

fn brack(units: u32) -> Substances {
    Substances::of(SubstanceKind::Brack, units)
}

/// Puts substances of `kind` into `rock`, as many as keep one ship's drill busy.
fn set_deposit(app: &mut App, rock: Entity, kind: DepositKind) {
    set_deposit_feeding(app, rock, kind, 1.0);
}

/// Puts substances of `kind` into `rock` that keep `drills` ships' drills busy.
fn set_deposit_feeding(app: &mut App, rock: Entity, kind: DepositKind, drills: f32) {
    let deposit = SubstanceDeposit::feeding(kind, drills, app.world().resource::<DrillConfig>());
    app.world_mut().entity_mut(rock).insert(deposit);
}

/// The units a second all rocks with substances yield together.
fn total_richness(app: &mut App) -> f32 {
    let mut deposits = app.world_mut().query::<&SubstanceDeposit>();
    deposits
        .iter(app.world())
        .map(|deposit| deposit.richness)
        .sum()
}

fn loose_units(app: &mut App) -> u32 {
    let mut q = app.world_mut().query::<&Pickup>();
    q.iter(app.world())
        .map(|pickup| match pickup {
            Pickup::Substances { units, .. } => *units,
            Pickup::Item(_)
            | Pickup::Weapon(_)
            | Pickup::Module(_)
            | Pickup::DamagedPart(_)
            | Pickup::Valuable(_)
            | Pickup::Material(_) => 0,
        })
        .sum()
}

fn clamp(app: &App, ship: Entity) -> Clamp {
    *app.world().get::<Clamp>(ship).unwrap()
}

/// A ship below a rock with substances, close enough to drill, its turret on it.
fn drilling_setup(kind: DepositKind) -> (App, Entity, Entity) {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.5), 4.0);
    app.update();
    set_deposit(&mut app, rock, kind);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        ..default()
    });
    app.update();
    (app, ship, rock)
}

/// Holds the beam on the rock above `ship` until it latches on, presses drill with it, then
/// lets go of both, flying `steering` meanwhile (which the approach ignores).
fn beam_and_press_drill(app: &mut App, ship: Entity, steering: Steering) {
    let held = |attach: bool| ShipInput {
        aim: Vec2::Y,
        beam: true,
        attach,
        ..default()
    };
    app.world_mut().entity_mut(ship).insert(held(false));
    run_until(app, 64, |app| {
        app.world()
            .get::<TractorBeam>(ship)
            .unwrap()
            .target()
            .is_some()
    });
    app.world_mut().entity_mut(ship).insert(held(true));
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        steering,
        ..default()
    });
}

/// A fresh press of the drill button, released the tick after.
fn press_drill(app: &mut App, ship: Entity) {
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        attach: true,
        ..default()
    });
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        ..default()
    });
}

/// A fresh press that lets go, released the tick after.
fn press_let_go(app: &mut App, ship: Entity) {
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        let_go: true,
        ..default()
    });
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        ..default()
    });
}

/// Runs until the approach clamps the ship on (a few seconds at most).
fn approach_until_clamped(app: &mut App, ship: Entity) {
    run_until(app, 64 * 8, |app| clamp(app, ship).is_welded());
    assert!(
        matches!(clamp(app, ship), Clamp::Gripping { .. }),
        "the approach should clamp on: {:?}",
        clamp(app, ship)
    );
}

/// With the beam on a rock with substances, a press of drill flies the ship in, nose to the rock, whatever
/// its pilot thrusts; there it clamps on, can't fly, and once the bit bit in, units of the
/// rock's kind go into the hold.
#[test]
fn drilling_approaches_the_rock_clamps_on_and_fills_the_hold() {
    let (mut app, ship, rock) = drilling_setup(DepositKind::Halcene);
    let config = app.world().resource::<DrillConfig>().clone();
    // Off to the side and turned away, so it has to fly and turn.
    app.world_mut().entity_mut(ship).insert((
        avian2d::prelude::Position(Vec2::new(1.0, -6.0)),
        avian2d::prelude::Rotation::degrees(70.0),
    ));
    app.update();
    // Trying to fly off: the approach takes no notice.
    beam_and_press_drill(
        &mut app,
        ship,
        Steering::Absolute {
            thrust: Vec2::NEG_X,
        },
    );
    assert!(
        matches!(clamp(&app, ship), Clamp::Approaching { rock: target, .. } if target == rock),
        "{:?}",
        clamp(&app, ship)
    );
    approach_until_clamped(&mut app, ship);
    let to_rock = (pos(&app, rock) - pos(&app, ship)).normalize();
    assert!(
        heading(&app, ship).dot(to_rock) > 0.8,
        "nose to the rock: heading {}, rock {to_rock}",
        heading(&app, ship)
    );
    let clamped_distance = pos(&app, ship).distance(pos(&app, rock));
    // Hands off: the engines would push the rock.
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    let units = 3;
    let unit_ticks = 64.0 / config.rate(DepositKind::Halcene);
    let drilling_ticks = (units as f32 * unit_ticks) as u32 + 4;
    let ticks = grip_ticks(&app) + config.spin_up_ticks + drilling_ticks;
    run_ticks(&mut app, ticks);
    let hold = app.world().get::<Hold>(ship).unwrap().substances();
    assert_eq!(hold, Substances::of(SubstanceKind::Halcene, units));
    let distance = pos(&app, ship).distance(pos(&app, rock));
    assert!(
        (distance - clamped_distance).abs() < 0.02,
        "clamped: {distance} m off instead of {clamped_distance}"
    );
}

/// How long the arms take to grip, before the drill starts.
fn grip_ticks(app: &App) -> u32 {
    app.world().resource::<ClampConfig>().grip_ticks
}

fn run_ticks(app: &mut App, ticks: u32) {
    for _ in 0..ticks {
        app.update();
    }
}

fn is_clamped_without_drilling(app: &App, ship: Entity) -> bool {
    matches!(
        clamp(app, ship),
        Clamp::Clamped {
            drill: Drill::Idle,
            ..
        }
    )
}

/// Runs until the drill is done, then checks that the ship stays clamped on until it lets go.
fn assert_stays_until_a_press_lets_go(app: &mut App, ship: Entity) {
    run_until(app, 64 * 10, |app| is_clamped_without_drilling(app, ship));
    run_ticks(app, 64 * 2);
    assert!(
        is_clamped_without_drilling(app, ship),
        "{:?}",
        clamp(app, ship)
    );
    // Drilling is what the press started, and another one doesn't end it.
    press_drill(app, ship);
    assert!(is_clamped_without_drilling(app, ship));
    app.update();
    press_let_go(app, ship);
    assert!(matches!(clamp(app, ship), Clamp::Releasing { .. }));
    let release_ticks = app.world().resource::<ClampConfig>().release_ticks;
    run_ticks(app, release_ticks + 1);
    assert_eq!(clamp(app, ship), Clamp::Open);
    assert_eq!(weld_joints(app), 0, "a free ship has no joint");
}

/// A full hold stops the drill by itself; the ship stays clamped on until a press.
#[test]
fn a_full_hold_stops_the_drill_and_the_ship_stays_on() {
    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    let capacity = substance_capacity(&app, ship);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(capacity - 2));
    beam_and_press_drill(&mut app, ship, Steering::default());
    approach_until_clamped(&mut app, ship);
    assert_stays_until_a_press_lets_go(&mut app, ship);
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances(),
        brack(capacity)
    );
}

/// Letting go while the ship approaches aborts it at once: the pilot flies again.
#[test]
fn letting_go_aborts_the_approach_at_once() {
    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    app.world_mut()
        .entity_mut(ship)
        .insert(avian2d::prelude::Position(Vec2::new(0.0, -8.0)));
    app.update();
    beam_and_press_drill(&mut app, ship, Steering::default());
    for _ in 0..8 {
        app.update();
    }
    assert!(matches!(clamp(&app, ship), Clamp::Approaching { .. }));
    press_drill(&mut app, ship);
    assert!(matches!(clamp(&app, ship), Clamp::Approaching { .. }));
    press_let_go(&mut app, ship);
    assert_eq!(clamp(&app, ship), Clamp::Open);
    // Its own thrust flies it again.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::NEG_Y,
        },
        ..default()
    });
    let from = pos(&app, ship);
    for _ in 0..32 {
        app.update();
    }
    assert!(
        pos(&app, ship).y < from.y - 0.5,
        "flies off: {}",
        pos(&app, ship)
    );
}

/// Letting go while drilling pulls the bit back, then opens the arms, then the ship is free.
#[test]
fn letting_go_while_drilling_releases_the_ship_after_a_moment() {
    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    let retract_ticks = app.world().resource::<DrillConfig>().retract_ticks;
    let release_ticks = app.world().resource::<ClampConfig>().release_ticks;
    beam_and_press_drill(&mut app, ship, Steering::default());
    approach_until_clamped(&mut app, ship);
    let grip_ticks = grip_ticks(&app);
    run_ticks(&mut app, grip_ticks + 8);
    assert!(matches!(clamp(&app, ship).drill(), Drill::Drilling { .. }));
    press_let_go(&mut app, ship);
    assert!(matches!(
        clamp(&app, ship).drill(),
        Drill::Retracting { .. }
    ));
    // Another press doesn't cut it short.
    app.update();
    press_let_go(&mut app, ship);
    run_ticks(&mut app, retract_ticks + release_ticks - 4);
    assert!(clamp(&app, ship).is_welded(), "still letting go");
    run_ticks(&mut app, 4);
    assert_eq!(clamp(&app, ship), Clamp::Open);
    app.update();
    assert_eq!(weld_joints(&mut app), 0, "a free ship has no joint");
}

/// A ship clamps onto any rock its beam holds; without substances or room for them it doesn't
/// drill, and is neither loud nor exposed.
#[test]
fn a_ship_clamps_onto_any_rock_and_drills_only_what_it_can_hold() {
    let (mut app, ship, _) = drilling_setup(DepositKind::Brack);
    press_drill(&mut app, ship);
    assert_eq!(clamp(&app, ship), Clamp::Open, "without the beam");

    let (mut bare, bare_ship, rock) = drilling_setup(DepositKind::Brack);
    bare.world_mut()
        .entity_mut(rock)
        .remove::<SubstanceDeposit>();
    let (mut full, full_ship, _) = drilling_setup(DepositKind::Brack);
    let capacity = substance_capacity(&full, full_ship);
    full.world_mut()
        .get_mut::<Hold>(full_ship)
        .unwrap()
        .set_substances(brack(capacity));
    for (what, mut app, ship) in [
        ("bare rock", bare, bare_ship),
        ("a full hold", full, full_ship),
    ] {
        beam_and_press_drill(&mut app, ship, Steering::default());
        approach_until_clamped(&mut app, ship);
        // Long enough for the beam's exposure and noise to pass, and for a drill to spin up.
        run_ticks(&mut app, 64 * 4);
        assert!(
            is_clamped_without_drilling(&app, ship),
            "{what}: {:?}",
            clamp(&app, ship)
        );
        let tick = app.world().resource::<SimTick>().0;
        assert!(
            app.world().get::<Exposure>(ship).unwrap().until_tick <= tick,
            "{what}: exposed"
        );
        let sight = Sight::default();
        let noises = app.world().resource::<Noises>();
        let heard = noises.heard(rock, pos(&app, ship), &sight, 0..tick + 1);
        assert!(heard.is_none(), "{what}: {heard:?}");
    }
}

/// A ship below a bare rock of `radius`, its engines `steering` once it is clamped on.
fn pushing_setup(radius: f32) -> (App, Entity, Entity) {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, radius + 2.5), radius);
    app.update();
    beam_and_press_drill(&mut app, ship, Steering::default());
    approach_until_clamped(&mut app, ship);
    run_ticks(&mut app, 64);
    assert!(is_clamped_without_drilling(&app, ship));
    (app, ship, rock)
}

fn body_velocity(app: &App, body: Entity) -> (Vec2, f32) {
    use avian2d::prelude::{AngularVelocity, LinearVelocity};
    (
        app.world().get::<LinearVelocity>(body).unwrap().0,
        app.world().get::<AngularVelocity>(body).unwrap().0,
    )
}

/// The velocity of the common centre of mass of `ship` and `rock`.
fn common_velocity(app: &App, ship: Entity, rock: Entity) -> Vec2 {
    let (ship_mass, rock_mass) = (mass(app, ship), mass(app, rock));
    (body_velocity(app, ship).0 * ship_mass + body_velocity(app, rock).0 * rock_mass)
        / (ship_mass + rock_mass)
}

/// Clamped on, full thrust moves ship and rock where the stick points, whichever side of the
/// rock the ship is on, as fast as the engines' force makes a body of their mass; it never
/// tears the ship off.
#[test]
fn a_clamped_ship_pushes_its_rock_where_the_stick_points() {
    let secs = 2;
    for radius in [1.5, 10.0] {
        for thrust in [Vec2::Y, Vec2::X, Vec2::NEG_Y] {
            let (mut app, ship, rock) = pushing_setup(radius);
            let before = common_velocity(&app, ship, rock);
            steer(&mut app, ship, Steering::Absolute { thrust });
            run_ticks(&mut app, 64 * secs);
            assert!(
                is_clamped_without_drilling(&app, ship),
                "torn off a {radius} m rock: {:?}",
                clamp(&app, ship)
            );
            let force = app
                .world()
                .get::<ShipStats>(ship)
                .unwrap()
                .whole
                .forward
                .force;
            let expected = thrust * force * secs as f32 / (mass(&app, ship) + mass(&app, rock));
            let gained = common_velocity(&app, ship, rock) - before;
            assert!(
                gained.distance(expected) < 0.15 * expected.length(),
                "a {radius} m rock pushed {thrust}: {gained} instead of {expected}"
            );
            let propulsion = app.world().get::<Propulsion>(ship).unwrap();
            assert!(propulsion.linear.length() > 0.9, "its engines show");
            let tick = app.world().resource::<SimTick>().0;
            assert!(
                app.world().get::<Exposure>(ship).unwrap().until_tick > tick,
                "hard thrust exposes it"
            );
        }
    }
}

/// The strongest engines there are don't tear the ship off either, also not while they swing
/// the rock round.
#[test]
fn the_strongest_engines_do_not_tear_a_clamped_ship_off() {
    for radius in [1.5, 10.0] {
        for steering in [
            Steering::Absolute {
                thrust: Vec2::NEG_Y,
            },
            Steering::Absolute { thrust: Vec2::X },
            Steering::Relative {
                thrust: Vec2::X,
                turn: 1.0,
            },
        ] {
            let (mut app, ship, _) = pushing_setup(radius);
            // Five times the free ship's forward thrust, any way it can push.
            let mut modules = app.world_mut().resource_mut::<ModuleConfig>();
            modules.large_engine.forward_thrust = 75_000.0;
            modules.large_engine.reverse_thrust = 75_000.0;
            modules.basic_jets.lateral_thrust = 37_500.0;
            app.update();
            let output = app.world().get::<ShipOutput>(ship).unwrap();
            assert!(output.forward.force >= 75_000.0 && output.strafe.force >= 75_000.0);
            steer(&mut app, ship, steering);
            run_ticks(&mut app, 64 * 4);
            assert!(
                clamp(&app, ship).is_welded(),
                "torn off a {radius} m rock by {steering:?}"
            );
        }
    }
}

/// While drilling, the engines push too.
#[test]
fn a_drilling_ship_pushes_its_rock() {
    let (mut app, ship, rock) = drilling_setup(DepositKind::Brack);
    beam_and_press_drill(&mut app, ship, Steering::default());
    approach_until_clamped(&mut app, ship);
    steer(&mut app, ship, Steering::Absolute { thrust: Vec2::Y });
    run_ticks(&mut app, 64 * 4);
    assert!(matches!(clamp(&app, ship).drill(), Drill::Drilling { .. }));
    assert!(body_velocity(&app, rock).0.y > 1.0);
    assert!(app.world().get::<Hold>(ship).unwrap().substances().units() > 0);
}

/// Only the pilot's own turning turns the rock. The brake stops the rock and its spin; hands
/// off, the engines are idle.
#[test]
fn a_clamped_ship_turns_and_brakes_its_rock() {
    let (mut app, ship, rock) = pushing_setup(3.0);
    steer(
        &mut app,
        ship,
        Steering::Relative {
            thrust: Vec2::Y,
            turn: 1.0,
        },
    );
    run_ticks(&mut app, 64 * 3);
    let (velocity, spin) = body_velocity(&app, rock);
    assert!(spin > 0.1, "turned: {spin}");
    assert!(velocity.length() > 1.0, "pushed: {velocity}");

    steer(&mut app, ship, Steering::default());
    run_ticks(&mut app, 32);
    assert_eq!(
        *app.world().get::<Propulsion>(ship).unwrap(),
        Propulsion::default(),
        "hands off"
    );
    assert!(body_velocity(&app, rock).1 > 0.1, "it spins on");

    app.world_mut().entity_mut(ship).insert(ShipInput {
        brake: true,
        ..default()
    });
    app.update();
    steer(&mut app, ship, Steering::default());
    run_ticks(&mut app, 64 * 12);
    let (velocity, spin) = body_velocity(&app, rock);
    assert!(
        velocity.length() < 0.01 && spin.abs() < 0.01,
        "braked: {velocity}, {spin}"
    );
    assert_eq!(*app.world().get::<Brake>(ship).unwrap(), Brake::Released);
    assert!(is_clamped_without_drilling(&app, ship));
}

/// A rival that beams a clamped ship and pulls tears it off, also while that one thrusts
/// against its rock.
#[test]
fn a_rivals_beam_tears_a_clamped_ship_off() {
    for thrust in [Vec2::ZERO, Vec2::Y] {
        let (mut app, ship, _) = pushing_setup(6.0);
        steer(&mut app, ship, Steering::Absolute { thrust });
        let at = pos(&app, ship);
        let rival = spawn_test_ship(&mut app, at - Vec2::Y * 15.0);
        app.update();
        app.world_mut().entity_mut(rival).insert(ShipInput {
            aim: Vec2::Y,
            beam: true,
            reel: 1.0,
            steering: Steering::Absolute {
                thrust: Vec2::NEG_Y,
            },
            ..default()
        });
        run_until(&mut app, 64 * 2, |app| clamp(app, ship) == Clamp::Open);
        assert_eq!(
            clamp(&app, ship),
            Clamp::Open,
            "holds on, thrusting {thrust}"
        );
    }
}

/// Ramming with a rock clamped on: what it hits is hurt as by any thrown rock, credited to the
/// pusher, which sits behind its rock and takes nothing. A small rock breaks at that speed, as
/// a thrown one does, and frees the ship; on a big one it holds on.
#[test]
fn ramming_with_a_clamped_rock_hurts_the_target_not_the_pusher() {
    use avian2d::prelude::LinearVelocity;
    for (radius, survives) in [(2.5, false), (4.0, true)] {
        let (mut app, ship, rock) = pushing_setup(radius);
        let ahead = pos(&app, rock) + Vec2::Y * (radius + 8.0);
        let target = spawn_test_ship(&mut app, ahead);
        log_impacts(&mut app);
        for body in [ship, rock] {
            app.world_mut()
                .entity_mut(body)
                .insert(LinearVelocity(Vec2::Y * 16.0));
        }
        steer(&mut app, ship, Steering::Absolute { thrust: Vec2::Y });
        run_ticks(&mut app, 64);
        let hits = impacts_on(&app, target);
        let damage: f32 = hits.iter().map(|hit| hit.amount).sum();
        assert!(damage > 100.0, "{radius} m: breaks a shield: {damage}");
        assert!(hits.iter().all(|hit| hit.source == Some(ship)), "{hits:?}");
        assert!(impacts_on(&app, ship).is_empty(), "{radius} m");
        assert_eq!(app.world().get_entity(rock).is_ok(), survives);
        assert_eq!(clamp(&app, ship).is_welded(), survives, "{radius} m");
    }
}

/// A pilot with a full hold lets go by itself, and doesn't use its engines while clamped on.
#[test]
fn ai_lets_go_of_a_rock_once_its_hold_is_full() {
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 4.0);
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    app.update();
    set_deposit(&mut app, rock, DepositKind::Brack);
    run_until(&mut app, 64 * 15, |app| clamp(app, ai).is_welded());
    let capacity = substance_capacity(&app, ai);
    load_substances(&mut app, ai, capacity - 3);
    // The first tick still shows what flew it in.
    app.update();
    run_until(&mut app, 64 * 30, |app| {
        if clamp(app, ai).is_welded() {
            assert_eq!(
                *app.world().get::<Propulsion>(ai).unwrap(),
                Propulsion::default()
            );
        }
        clamp(app, ai) == Clamp::Open
    });
    assert_eq!(clamp(&app, ai), Clamp::Open);
    let hold = app.world().get::<Hold>(ai).unwrap().substances();
    assert_eq!(hold.units(), capacity);
}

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

/// Has `ship` set a rig of `kind` on the rock above it; `None` if it is refused.
fn try_set_rig(app: &mut App, ship: Entity, kind: RigKind) -> Option<Entity> {
    give_items(app, ship, kind.item(), 1);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        use_item: Some(kind.item()),
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    app.world_mut()
        .query_filtered::<Entity, With<Rig>>()
        .single(app.world())
        .ok()
}

fn set_test_rig(app: &mut App, ship: Entity) -> Entity {
    try_set_rig(app, ship, RigKind::Mining).expect("a rig should be set")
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

/// Holds the beam and the attach button on the machine above `ship` for `ticks`, or until it is
/// gone, and returns after how many ticks it was.
fn pack_up(app: &mut App, ship: Entity, machine: Entity, ticks: u32) -> Option<u32> {
    let aim = Vec2::Y;
    hold_beam(app, ship, aim, true);
    run_until(app, 64, |app| beam_target(app, ship) == Some(machine));
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim,
        beam: true,
        attach: true,
        ..default()
    });
    (1..=ticks).find(|_| {
        app.update();
        app.world().get_entity(machine).is_err()
    })
}

fn packing(app: &App, ship: Entity) -> Packing {
    *app.world().get::<Packing>(ship).unwrap()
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

/// Another ship takes twice as long, and the owner hears of it once when it begins and again
/// when the rig is gone, also after their own ship is.
#[test]
fn stealing_a_rig_takes_longer_and_alarms_its_owner() {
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
    assert!(config.steal_ticks == 2 * config.pack_ticks);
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

/// Makes every drill `factor` times as fast, to see in a second what takes a minute.
fn speed_up_drills(app: &mut App, factor: f32) {
    let mut config = app.world_mut().resource_mut::<DrillConfig>();
    config.brack_rate *= factor;
    config.halcene_rate *= factor;
    config.morvane_rate *= factor;
}

/// A depot of "Owner" on the lower side of a rock at (0, 6.5) and 4 m in radius: its pylon hangs
/// from about (0, 2.5) down to -2.7. The ship "Owner" is far off to its left.
fn depot_setup() -> (App, Entity, Entity) {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -6.5));
    app.world_mut().entity_mut(ship).insert(Name::new("Owner"));
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.5), 4.0);
    app.update();
    let depot = set_test_depot(&mut app, ship).expect("a depot should be set");
    teleport(&mut app, ship, Vec2::new(-40.0, -30.0));
    set_velocity(&mut app, ship, Vec2::ZERO);
    (app, ship, depot)
}

fn set_test_depot(app: &mut App, ship: Entity) -> Option<Entity> {
    give_items(app, ship, ItemKind::CanisterDepot, 1);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        ..default()
    });
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        use_item: Some(ItemKind::CanisterDepot),
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    let mut machines = app.world_mut().query::<(Entity, &Machine)>();
    machines
        .iter(app.world())
        .find(|(_, machine)| machine.kind == MachineKind::CanisterDepot)
        .map(|(entity, _)| entity)
}

/// A canister that a machine of `owner` pushed out.
fn spawn_pushed_out_canister(app: &mut App, owner: &str, at: Vec2, units: u32) -> Entity {
    let canister = spawn_loose_canister(app, at, units);
    app.world_mut()
        .get_mut::<Canister>(canister)
        .unwrap()
        .custody = Custody::PushedOut {
        owner: Name::new(owner.to_string()),
    };
    canister
}

fn custody(app: &App, canister: Entity) -> &Custody {
    &app.world().get::<Canister>(canister).unwrap().custody
}

fn is_moored(app: &App, canister: Entity) -> bool {
    matches!(custody(app, canister), Custody::Moored { .. })
}

/// Puts canisters of `units` into the first `count` berths of `depot`.
fn moor_canisters(app: &mut App, depot: Entity, count: u8, units: u32) -> Vec<Entity> {
    use avian2d::prelude::{Position, Rotation};
    let config = app.world().resource::<DepotConfig>().clone();
    let rock = app.world().get::<Machine>(depot).unwrap().rock().unwrap();
    let pose = |app: &App, entity: Entity| {
        Isometry2d::new(
            pos(app, entity),
            Rot2::from(*app.world().get::<Rotation>(entity).unwrap()),
        )
    };
    let (rock_pose, depot_pose) = (pose(app, rock), pose(app, depot));
    let moored = (0..count)
        .map(|berth| {
            let at = depot_pose * config.moorings.berth_pose(berth);
            let canister = spawn_loose_canister(app, at.translation, units);
            app.world_mut().entity_mut(canister).insert((
                Canister {
                    substances: brack(units),
                    custody: Custody::Moored {
                        owner: Name::new("Owner"),
                        machine: depot,
                        berth,
                        weld: kyper_sim::weld::Weld::new(rock, rock_pose, at),
                    },
                },
                Position(at.translation),
                Rotation::from(at.rotation),
            ));
            canister
        })
        .collect();
    app.update();
    moored
}

fn collectors(app: &mut App) -> Vec<Entity> {
    let mut tugs = app.world_mut().query::<(Entity, &Tug)>();
    tugs.iter(app.world())
        .filter(|(_, tug)| matches!(tug.kind, TugKind::MachineCollector { .. }))
        .map(|(entity, _)| entity)
        .collect()
}

/// The collectors fetch what their owner's machines pushed out, from round the rock too, and
/// moor it. They leave alone what is someone else's, nobody's, empty or too far off, and wait
/// on their perches in between.
#[test]
fn collectors_moor_the_canisters_of_their_owner() {
    let (mut app, _, depot) = depot_setup();
    let own = [
        Vec2::new(20.0, -8.0),
        Vec2::new(-15.0, 4.0),
        // Behind the rock.
        Vec2::new(1.0, 17.0),
        Vec2::new(5.0, -12.0),
        Vec2::new(-30.0, 25.0),
    ]
    .map(|at| spawn_pushed_out_canister(&mut app, "Owner", at, 12));
    let others = [
        spawn_pushed_out_canister(&mut app, "Rival", Vec2::new(12.0, -4.0), 12),
        spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(14.0, -12.0), 0),
        spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(66.0, -8.0), 12),
        spawn_loose_canister(&mut app, Vec2::new(-12.0, -8.0), 12),
    ];
    let custody_before = others.map(|canister| custody(&app, canister).clone());
    run_until(&mut app, 64 * 60, |app| {
        own.iter().all(|&canister| is_moored(app, canister))
    });
    for canister in own {
        assert!(
            is_moored(&app, canister),
            "{:?} at {}",
            custody(&app, canister),
            pos(&app, canister)
        );
        assert!(pos(&app, canister).distance(pos(&app, depot)) < 3.0);
    }
    let health_before = health(&app, depot);
    for _ in 0..64 * 5 {
        app.update();
    }
    for (canister, before) in others.into_iter().zip(custody_before) {
        assert_eq!(*custody(&app, canister), before);
    }
    assert_eq!(health(&app, depot), health_before);
    let config = app.world().resource::<DepotConfig>().clone();
    let facing = *app
        .world()
        .get::<avian2d::prelude::Rotation>(depot)
        .unwrap();
    for drone in collectors(&mut app) {
        assert_eq!(task(&app, drone), TugTask::Waiting);
        let perched = (0..config.moorings.collectors)
            .map(|perch| pos(&app, depot) + facing * config.moorings.perch(perch))
            .any(|perch| pos(&app, drone).distance(perch) < 1.0);
        assert!(perched, "{} is on its perch", pos(&app, drone));
    }
}

/// Filling a depot leaves its rock about where it is: what the collectors bring bumps into it at
/// times, but what is moored doesn't push it along.
#[test]
fn a_depot_at_work_stays_put() {
    use avian2d::prelude::LinearVelocity;
    let (mut app, _, depot) = depot_setup();
    let rock = app.world().get::<Machine>(depot).unwrap().rock().unwrap();
    let rock_at = pos(&app, rock);
    let units = app.world().resource::<CanisterConfig>().capacity;
    let own = [0, 1, 2, 3, 4, 5, 6, 7].map(|index| {
        let angle = (index as f32 + 0.5) / 4.0 - 1.0;
        let away = Rot2::radians(angle) * Vec2::NEG_Y * (14.0 + 3.0 * index as f32);
        spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(0.0, 2.5) + away, units)
    });
    run_until(&mut app, 64 * 60, |app| {
        own.iter().all(|&canister| is_moored(app, canister))
    });
    let moored = own.iter().filter(|&&own| is_moored(&app, own)).count();
    assert_eq!(moored, 8);
    let speed = app.world().get::<LinearVelocity>(rock).unwrap().length();
    let moved = pos(&app, rock).distance(rock_at);
    assert!(speed < 0.3 && moved < 5.0, "{speed} m/s, {moved} m");
}

/// With all berths taken the rest stays outside, until one is free again.
#[test]
fn a_depot_moors_as_many_as_it_has_berths() {
    let (mut app, _, depot) = depot_setup();
    let moored = moor_canisters(&mut app, depot, 7, 12);
    let more =
        [10.0, 14.0].map(|x| spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(x, -8.0), 12));
    let moored_of = |app: &App| more.iter().filter(|&&more| is_moored(app, more)).count();
    run_until(&mut app, 64 * 30, |app| moored_of(app) == 1);
    for _ in 0..64 * 5 {
        app.update();
    }
    assert_eq!(moored_of(&app), 1, "no berth for the other");
    assert!(moored.iter().all(|&canister| is_moored(&app, canister)));
    app.world_mut().despawn(moored[3]);
    run_until(&mut app, 64 * 30, |app| moored_of(app) == 2);
    assert_eq!(moored_of(&app), 2);
}

/// A canister belongs to whose machine pushed it out until another ship has it on its beam. Its
/// owner may move it about.
#[test]
fn another_ship_takes_a_canister_over() {
    let mut app = empty_app();
    let owner = spawn_test_ship(&mut app, Vec2::ZERO);
    let thief = spawn_test_ship(&mut app, Vec2::new(20.0, 0.0));
    for (ship, name) in [(owner, "Owner"), (thief, "Thief")] {
        app.world_mut().entity_mut(ship).insert(Name::new(name));
    }
    let canister = spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(10.0, 0.0), 12);
    app.update();
    hold_beam(&mut app, owner, Vec2::X, true);
    run_until(&mut app, 64, |app| {
        beam_target(app, owner) == Some(canister)
    });
    app.update();
    hold_beam(&mut app, owner, Vec2::X, false);
    app.update();
    app.update();
    assert_eq!(custody(&app, canister).owner(), Some(&Name::new("Owner")));
    hold_beam(&mut app, thief, Vec2::NEG_X, true);
    run_until(&mut app, 64, |app| {
        beam_target(app, thief) == Some(canister)
    });
    app.update();
    assert_eq!(*custody(&app, canister), Custody::Unowned);
}

/// Any ship takes a moored canister with its beam, onto its mounts too.
#[test]
fn a_thief_mounts_a_moored_canister() {
    let (mut app, _, depot) = depot_setup();
    let moored = moor_canisters(&mut app, depot, 8, 12);
    let at = pos(&app, moored[7]);
    let thief = spawn_test_ship(&mut app, at + Vec2::new(8.0, 0.0));
    app.update();
    app.world_mut().entity_mut(thief).insert(ShipInput {
        beam: true,
        aim: Vec2::NEG_X,
        reel: 1.0,
        brake: true,
        ..default()
    });
    run_until(&mut app, 64 * 5, |app| {
        mounts(app, thief).slots().iter().any(Option::is_some)
    });
    let taken = mounts(&app, thief).slots().iter().flatten().count();
    assert_eq!(taken, 1);
    let left = moored
        .iter()
        .filter(|&&canister| app.world().get_entity(canister).is_ok())
        .count();
    assert_eq!(left, 7);
}

/// A transport that waits close by takes the moored canisters within its reach aboard.
#[test]
fn a_transport_takes_moored_canisters_aboard() {
    let (mut app, ship, depot) = depot_setup();
    let moored = moor_canisters(&mut app, depot, 4, 3);
    let transport = spawn_test_transport(&mut app, ship, Vec2::new(8.0, -3.0));
    run_until(&mut app, 64 * 15, |app| load(app, transport) == 6);
    assert_eq!(load(&app, transport), 6, "the two on its side");
    let left: Vec<bool> = moored
        .iter()
        .filter(|&&canister| app.world().get_entity(canister).is_ok())
        .map(|&canister| is_moored(&app, canister))
        .collect();
    assert_eq!(left, [true, true]);
    assert!(app.world().get::<Machine>(depot).unwrap().is_working());
}

/// Packed up, a depot takes its collectors along and lets the canisters go, still its owner's.
#[test]
fn a_depot_packed_up_lets_its_canisters_go() {
    let (mut app, ship, depot) = depot_setup();
    let moored = moor_canisters(&mut app, depot, 8, 12);
    // The collectors on their perches leave the way to its tip free.
    teleport(&mut app, ship, Vec2::new(0.0, -10.0));
    set_velocity(&mut app, ship, Vec2::ZERO);
    let ticks = app.world().resource::<MachineConfig>().pack_ticks;
    let taken = pack_up(&mut app, ship, depot, ticks + 5);
    assert!(taken.is_some(), "packed up");
    app.update();
    assert_eq!(item_count(&app, ship, ItemKind::CanisterDepot), 1);
    assert_eq!(collectors(&mut app), []);
    for canister in moored {
        assert_eq!(
            *custody(&app, canister),
            Custody::PushedOut {
                owner: Name::new("Owner")
            }
        );
    }
}

/// Destroyed, a depot leaves its canisters behind, and its collectors break up with it.
#[test]
fn a_depot_destroyed_lets_its_canisters_go() {
    let (mut app, _, depot) = depot_setup();
    let moored = moor_canisters(&mut app, depot, 3, 12);
    hit(&mut app, depot, 1e4);
    for _ in 0..4 {
        app.update();
    }
    assert!(app.world().get_entity(depot).is_err());
    assert_eq!(collectors(&mut app), []);
    for canister in moored {
        assert_eq!(custody(&app, canister).berth(), None);
    }
}

/// A collector shot down is gone for good and drops what it tows; the others carry on.
#[test]
fn collectors_can_be_shot_down() {
    let (mut app, _, _) = depot_setup();
    let canister = spawn_pushed_out_canister(&mut app, "Owner", Vec2::new(25.0, -10.0), 12);
    let towing = |app: &mut App| {
        collectors(app)
            .into_iter()
            .find(|&drone| task(app, drone).load() == Some(canister))
    };
    run_until(&mut app, 64 * 10, |app| towing(app).is_some());
    let first = towing(&mut app).expect("one tows it");
    hit(&mut app, first, 1e3);
    run_until(&mut app, 64 * 40, |app| is_moored(app, canister));
    assert!(is_moored(&app, canister), "another one brought it");
    assert_eq!(collectors(&mut app).len(), 2);
}

/// What a collector can't get to it gives up on, and fetches something else.
#[test]
fn a_collector_gives_up_on_what_it_cannot_reach() {
    let (mut app, _, _) = depot_setup();
    app.world_mut().resource_mut::<TugConfig>().fetch_ticks = 64 * 5;
    let at = Vec2::new(30.0, -20.0);
    // Walled in by rocks.
    for index in 0..8 {
        let around = Rot2::radians(index as f32 * std::f32::consts::FRAC_PI_4) * Vec2::X;
        spawn_test_asteroid(&mut app, at + around * 7.0, 3.2);
    }
    let walled_in = spawn_pushed_out_canister(&mut app, "Owner", at, 12);
    let drones = collectors(&mut app);
    let after_it = |app: &App| {
        drones
            .iter()
            .any(|&drone| task(app, drone).loot() == Some(walled_in))
    };
    run_until(&mut app, 64, |app| after_it(app));
    assert!(after_it(&app));
    run_until(&mut app, 64 * 6, |app| !after_it(app));
    assert!(!after_it(&app), "gave up");
    for _ in 0..64 * 5 {
        app.update();
        assert!(!after_it(&app), "leaves it alone for a while");
    }
}

/// A depot needs a rock within reach and room for its canisters and collectors.
#[test]
fn a_depot_needs_room() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -6.5));
    app.update();
    assert_eq!(set_test_depot(&mut app, ship), None, "no rock");
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.5), 4.0);
    let beside = spawn_test_asteroid(&mut app, Vec2::new(3.0, -0.5), 2.0);
    app.update();
    assert_eq!(set_test_depot(&mut app, ship), None, "a rock in the way");
    assert_eq!(item_count(&app, ship, ItemKind::CanisterDepot), 2);
    app.world_mut().despawn(beside);
    app.update();
    assert!(set_test_depot(&mut app, ship).is_some());
}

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

fn stock(app: &mut App, entity: Entity, store: Substances, empty_canisters: u32) {
    let mut synthesizer = app.world_mut().get_mut::<Synthesizer>(entity).unwrap();
    synthesizer.store = store;
    synthesizer.empty_canisters = empty_canisters;
}

fn mix(brack: u32, halcene: u32) -> Substances {
    let mut substances = Substances::of(SubstanceKind::Brack, brack);
    substances.add(Substances::of(SubstanceKind::Halcene, halcene));
    substances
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

/// Scavengers take what floats about, but not what a depot has moored.
#[test]
fn scavengers_leave_moored_canisters() {
    let (mut app, _, depot) = depot_setup();
    let moored = moor_canisters(&mut app, depot, 2, 12);
    let (_, drone) = spawn_test_nest(&mut app, Vec2::new(25.0, -10.0));
    for _ in 0..64 * 3 {
        app.update();
        assert_eq!(task(&app, drone), TugTask::Waiting);
    }
    assert!(moored.iter().all(|&canister| is_moored(&app, canister)));
}

/// Sets `count` rigs on `rock`, spread round it.
fn set_rigs_round(app: &mut App, rock: Entity, count: usize) {
    let config = app.world().resource::<RigConfig>().clone();
    let section = app.world().get::<CrossSection>(rock).unwrap().clone();
    let at = pos(app, rock);
    for index in 0..count {
        let direction = Vec2::from_angle(std::f32::consts::TAU * index as f32 / count as f32);
        let (surface, normal) = section.nearest_surface(direction * 100.0).unwrap();
        let spot = MachineSpot {
            rock,
            surface: at + surface,
            normal,
        };
        let rock_pose = Isometry2d::from_translation(at);
        kyper_sim::rig::spawn_rig(
            &mut app.world_mut().commands(),
            &config,
            RigKind::Mining,
            Name::new("Ship"),
            spot,
            rock_pose,
        );
    }
    app.world_mut().flush();
}

/// The units rigs drilled, in their stores and in the canisters they pushed out.
fn units_from_rigs(app: &mut App) -> u32 {
    let stored: u32 = app
        .world_mut()
        .query::<&Rig>()
        .iter(app.world())
        .map(|rig| rig.store.units())
        .sum();
    let pushed_out: u32 = canisters(app)
        .iter()
        .map(|(_, canister)| canister.substances.units())
        .sum();
    stored + pushed_out
}

/// Rigs add up until the rock yields no more; then they share it.
#[test]
fn more_rigs_get_no_more_than_the_rock_yields() {
    let secs = 4;
    for (rigs, drills_fed) in [(1, 0.5), (2, 1.0), (4, 1.0), (6, 1.0)] {
        let mut app = empty_app();
        speed_up_drills(&mut app, 20.0);
        let rock = spawn_test_asteroid(&mut app, Vec2::ZERO, 8.0);
        app.update();
        set_deposit(&mut app, rock, DepositKind::Brack);
        set_rigs_round(&mut app, rock, rigs);
        run_ticks(&mut app, 64 * secs);
        let units = units_from_rigs(&mut app) as f32;
        let rate = app.world().resource::<DrillConfig>().brack_rate;
        let expected = drills_fed * rate * secs as f32;
        assert!(
            // Up to a unit under way in each rig.
            units <= expected + 1.0 && units >= expected - rigs as f32 - 1.0,
            "{rigs} rigs: {units} units of {expected}"
        );
    }
}

/// A ship that drills a rock with rigs on it shares what it yields with them, by speed.
#[test]
fn a_ship_shares_a_rock_with_a_rig() {
    let (mut app, ship, rock) = drilling_setup(DepositKind::Brack);
    speed_up_drills(&mut app, 10.0);
    set_deposit(&mut app, rock, DepositKind::Brack);
    beam_and_press_drill(&mut app, ship, Steering::default());
    approach_until_clamped(&mut app, ship);
    let config = app.world().resource::<DrillConfig>().clone();
    let ticks = grip_ticks(&app) + config.spin_up_ticks;
    run_ticks(&mut app, ticks);
    // On the far side, away from the ship.
    let config = app.world().resource::<RigConfig>().clone();
    let at = pos(&app, rock);
    let section = app.world().get::<CrossSection>(rock).unwrap();
    let (surface, normal) = section.nearest_surface(Vec2::Y * 100.0).unwrap();
    let spot = MachineSpot {
        rock,
        surface: at + surface,
        normal,
    };
    let rock_pose = Isometry2d::from_translation(at);
    kyper_sim::rig::spawn_rig(
        &mut app.world_mut().commands(),
        &config,
        RigKind::Mining,
        Name::new("Ship"),
        spot,
        rock_pose,
    );
    app.world_mut().flush();
    let before = app.world().get::<Hold>(ship).unwrap().substances().units();
    run_ticks(&mut app, 64 * 5);
    let in_hold = app.world().get::<Hold>(ship).unwrap().substances().units() - before;
    let from_rig = units_from_rigs(&mut app);
    let rig_speed = config.mining.speed;
    let total = 10.0 * DrillConfig::default().brack_rate * 5.0;
    assert!(
        (in_hold as f32 - total / (1.0 + rig_speed)).abs() <= 2.0,
        "{in_hold} in the hold"
    );
    assert!(
        (from_rig as f32 - total * rig_speed / (1.0 + rig_speed)).abs() <= 2.0,
        "{from_rig} from the rig"
    );
}

/// A broken rock's fragments share its richness by area, but for what was blasted out, so
/// they never yield more together than the rock did.
#[test]
fn splitting_a_rock_makes_it_yield_no_more() {
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 10.0), 6.0);
    app.update();
    set_deposit(&mut app, rock, DepositKind::Brack);
    let whole = total_richness(&mut app);
    let area = app.world().get::<AsteroidShape>(rock).unwrap().area();
    hit_surface(&mut app, rock, 10_000.0);
    run_ticks(&mut app, 3);
    let release = app.world().resource::<SubstanceConfig>().break_release;
    let mut rocks = app
        .world_mut()
        .query::<(&AsteroidShape, &SubstanceDeposit)>();
    let fragments: Vec<(f32, f32)> = rocks
        .iter(app.world())
        .map(|(shape, deposit)| (shape.area(), deposit.richness))
        .collect();
    assert!(fragments.len() > 1, "{fragments:?}");
    for (fragment_area, richness) in fragments {
        let share = whole * (1.0 - release) * fragment_area / area;
        assert!((richness - share).abs() < 0.01, "{richness} of {share}");
    }

    // On and on: chips and breaks only take away from it.
    let mut before = whole;
    for shot in 0..200 {
        let Some(biggest) = biggest_rock(&mut app) else {
            break;
        };
        let damage = if shot % 3 == 0 { 1000.0 } else { 10.0 };
        hit_surface(&mut app, biggest, damage);
        run_ticks(&mut app, 2);
        let now = total_richness(&mut app);
        assert!(now <= before * 1.0001, "shot {shot}: {before} to {now}");
        before = now;
    }
    assert!(before < whole * 0.5, "{before} left of {whole}");
}

/// Hits `rock` on its underside.
fn hit_surface(app: &mut App, rock: Entity, damage: f32) {
    let rotation = *app.world().get::<avian2d::prelude::Rotation>(rock).unwrap();
    let section = app.world().get::<CrossSection>(rock).unwrap();
    let below = rotation.inverse() * (Vec2::NEG_Y * 100.0);
    let (surface, _) = section.nearest_surface(below).unwrap();
    let point = pos(app, rock) + rotation * surface;
    hit_at(app, rock, damage, point);
}

/// The biggest rock with substances left.
fn biggest_rock(app: &mut App) -> Option<Entity> {
    let mut rocks = app
        .world_mut()
        .query_filtered::<(Entity, &AsteroidShape), With<SubstanceDeposit>>();
    rocks
        .iter(app.world())
        .max_by(|(_, a), (_, b)| a.area().total_cmp(&b.area()))
        .map(|(rock, _)| rock)
}

/// Shooting a small, rich rock to dust with the strongest mining tool, never missing, knocks
/// some substances out, but far fewer on average than a drill gets in the same time. (Each piece
/// rounds to whole units by chance, so a single small rock may give a few more.)
#[test]
fn shooting_a_rock_gets_less_out_of_it_than_drilling() {
    let outcomes = on_several_seeds(|seed| {
        let mut app = empty_app();
        app.insert_resource(SimRng::from_seed(seed));
        let config = app.world().resource::<SubstanceConfig>().clone();
        let radius = config.min_deposit_radius;
        let rock = spawn_test_asteroid(&mut app, Vec2::ZERO, radius);
        app.update();
        let richest = *config.drills_fed.end();
        set_deposit_feeding(&mut app, rock, DepositKind::Brack, richest);
        let laser = app.world().resource::<MiningLaserConfig>().clone();
        // Ten hits a second, each deep enough to chip.
        let hit_ticks = 64 / 10;
        let damage = laser.rock_damage_per_second * hit_ticks as f32 / 64.0;
        let mut ticks = 0;
        while let Some(target) = biggest_rock(&mut app) {
            hit_surface(&mut app, target, damage);
            run_ticks(&mut app, hit_ticks);
            ticks += hit_ticks;
        }
        let drilled = app.world().resource::<DrillConfig>().brack_rate * ticks as f32 / 64.0;
        (loose_units(&mut app) as f32, drilled)
    });
    println!("shot out, drilled meanwhile: {outcomes:?}");
    let shot_out: f32 = outcomes.iter().map(|(shot_out, _)| shot_out).sum();
    let drilled: f32 = outcomes.iter().map(|(_, drilled)| drilled).sum();
    assert!(shot_out > 0.0);
    assert!(
        shot_out < 0.7 * drilled,
        "{shot_out} shot out, {drilled} drilled"
    );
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

#[test]
fn gun_hits_wear_a_rock_down_and_it_stays_convex() {
    use avian2d::prelude::ComputedMass;
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, ship, WeaponKind::Cannon);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 10.0);
    app.update();
    let before = app.world().get::<AsteroidShape>(rock).unwrap().clone();
    let mass_before = app.world().get::<ComputedMass>(rock).unwrap().value();
    let position_before = app
        .world()
        .get::<avian2d::prelude::Position>(rock)
        .unwrap()
        .0;

    // About 20 hits, less than half its health. Without heat, so the cannon never locks.
    app.world_mut().resource_mut::<CannonConfig>().heat_per_shot = 0.0;
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        ..default()
    });
    for _ in 0..160 {
        app.update();
    }
    let after = app
        .world()
        .get::<AsteroidShape>(rock)
        .expect("still whole")
        .clone();
    assert!(
        kyper_sim::geometry::is_convex(&after.vertices),
        "{:?}",
        after.vertices
    );
    assert!(
        after.area() < before.area() * 0.97,
        "worn down: {} -> {}",
        before.area(),
        after.area()
    );
    assert!(
        !after.cuts.is_empty() && after.cuts.len() <= after.vertices.len(),
        "only cuts that form an edge: {}",
        after.cuts.len()
    );
    assert_eq!(
        after.source_offset, before.source_offset,
        "chips keep the frame"
    );
    // The chips came off the side facing the ship, so the rock's centroid moved away from it.
    let position = app
        .world()
        .get::<avian2d::prelude::Position>(rock)
        .unwrap()
        .0;
    assert!((position + after.centroid()).y > position_before.y + before.centroid().y);

    let mass = app.world().get::<ComputedMass>(rock).unwrap().value();
    let config = app
        .world()
        .resource::<kyper_sim::asteroid::AsteroidFieldConfig>()
        .clone();
    assert!(mass < mass_before);
    assert!(
        (mass - after.area() * config.density).abs() < 0.01 * mass,
        "mass {mass} follows the area {}",
        after.area()
    );
    let health = app.world().get::<Health>(rock).unwrap();
    assert!((health.max - after.area() * config.health_per_area).abs() < 1e-2);
}

#[test]
fn a_hit_on_a_small_rock_crumbles_it() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 1.2);
    app.update();
    let parent = app.world().get::<AsteroidShape>(rock).unwrap().clone();
    let crumble_area = app
        .world()
        .resource::<kyper_sim::asteroid::AsteroidFieldConfig>()
        .crumble_area;
    assert!(parent.area() < crumble_area);

    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        ..default()
    });
    for _ in 0..120 {
        app.update();
        if app.world().get_entity(rock).is_err() {
            break;
        }
    }
    assert!(app.world().get_entity(rock).is_err(), "one hit breaks it");
    let mut shapes = app.world_mut().query::<&AsteroidShape>();
    let pieces: Vec<AsteroidShape> = shapes.iter(app.world()).cloned().collect();
    assert!(pieces.len() <= 4);
    for piece in &pieces {
        assert!(
            piece.area() < parent.area() * 0.4,
            "chips, not halves: {} of {}",
            piece.area(),
            parent.area()
        );
    }
}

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

/// Units in a loose chunk of substances.
fn units_in(app: &App, pickup: Entity) -> u32 {
    app.world().get::<Pickup>(pickup).unwrap().units()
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

fn canisters(app: &mut App) -> Vec<(Entity, Canister)> {
    let mut q = app.world_mut().query::<(Entity, &Canister)>();
    q.iter(app.world())
        .map(|(entity, canister)| (entity, canister.clone()))
        .collect()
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

fn spawn_loose_canister(app: &mut App, position: Vec2, units: u32) -> Entity {
    use kyper_sim::canister::canister_bundle;
    let config = app.world().resource::<CanisterConfig>().clone();
    let canister = Canister::unowned(brack(units));
    app.world_mut()
        .spawn(canister_bundle(&config, canister, position, Rot2::IDENTITY))
        .id()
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

// --- Evac transports ------------------------------------------------------------------

/// Small arena (100 m square) so transports reach the edge quickly, and a short telegraph.
fn small_arena_app() -> App {
    let mut app = empty_app();
    shrink_arena(&mut app, 2);
    app
}

/// Makes the arena `cells` cells wide and high, and transports warp in sooner: a pilot gets out
/// in a fraction of the usual time.
fn shrink_arena(app: &mut App, cells: u8) {
    let mut arena = app.world_mut().resource_mut::<ArenaConfig>();
    (arena.columns, arena.rows) = (cells, cells);
    app.world_mut()
        .resource_mut::<TransportConfig>()
        .telegraph_ticks = 128;
}

fn spawn_test_pickup(app: &mut App, position: Vec2, pickup: Pickup) -> Entity {
    use avian2d::prelude::Position;
    use kyper_sim::pickup::pickup_physics;
    let config = app.world().resource::<PickupConfig>().clone();
    app.world_mut()
        .spawn((
            pickup,
            pickup_physics(&config),
            Position(position),
            Transform::from_translation(position.extend(0.0)),
        ))
        .id()
}

/// A transport waiting at `beacon` for `caller` to dock, facing +Y.
fn spawn_test_transport(app: &mut App, caller: Entity, beacon: Vec2) -> Entity {
    spawn_test_transport_in(
        app,
        caller,
        beacon,
        TransportState::Waiting {
            departs_tick: u64::MAX,
        },
    )
}

/// A transport for `caller` at `beacon` in `state`, facing +Y.
fn spawn_test_transport_in(
    app: &mut App,
    caller: Entity,
    beacon: Vec2,
    state: TransportState,
) -> Entity {
    use kyper_sim::transport::transport_bundle;
    let config = app.world().resource::<TransportConfig>().clone();
    app.world_mut()
        .spawn(transport_bundle(&config, caller, beacon, Vec2::Y, state))
        .id()
}

/// The extraction zone of the grid cell `point` lies in.
fn spawn_test_zone(app: &mut App, point: Vec2) -> Entity {
    app.world_mut().spawn(ExtractionZone::at(point)).id()
}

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

fn tick(app: &App) -> u64 {
    app.world().resource::<SimTick>().0
}

fn collides(app: &App, entity: Entity) -> bool {
    app.world()
        .get::<avian2d::prelude::ColliderDisabled>(entity)
        .is_none()
}

/// The substances aboard `transport`.
fn load(app: &App, transport: Entity) -> u32 {
    app.world()
        .get::<Transport>(transport)
        .unwrap()
        .load()
        .units()
}

/// Puts `units` aboard `transport`, filling its containers in order.
fn stow(app: &mut App, transport: Entity, units: u32) {
    let capacity = app.world().resource::<TransportConfig>().container_capacity;
    app.world_mut()
        .get_mut::<Transport>(transport)
        .unwrap()
        .stow(brack(units), capacity);
}

fn transports(app: &mut App) -> Vec<(Entity, Transport)> {
    let mut q = app.world_mut().query::<(Entity, &Transport)>();
    q.iter(app.world()).map(|(e, t)| (e, *t)).collect()
}

/// Runs until `done`, which has to come true within `max_ticks`.
#[track_caller]
fn run_until(app: &mut App, max_ticks: u32, done: impl FnMut(&mut App) -> bool) {
    assert!(
        happens_within(app, max_ticks, done),
        "not done within {max_ticks} ticks"
    );
}

/// Runs for `ticks`, or until `happens` comes true; whether it did. For what may not happen;
/// what has to is for [`run_until`].
#[must_use]
fn happens_within(app: &mut App, ticks: u32, mut happens: impl FnMut(&mut App) -> bool) -> bool {
    (0..ticks).any(|_| {
        app.update();
        happens(app)
    })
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

/// Puts `ship`'s beam on `transport` at `anchor` (its frame).
fn beam_transport(app: &mut App, ship: Entity, transport: Entity, anchor: Vec2) {
    app.world_mut()
        .entity_mut(ship)
        .insert(TractorBeam::Attached {
            target: transport,
            local_anchor: anchor,
            pull: BeamPull::Rope { length: 20.0 },
            tension: 0.0,
        });
}

/// A press of the attach button with the beam button held.
fn press_attach(app: &mut App, ship: Entity) {
    let held = |attach| ShipInput {
        beam: true,
        attach,
        ..default()
    };
    app.world_mut().entity_mut(ship).insert(held(true));
    app.update();
    app.world_mut().entity_mut(ship).insert(held(false));
    app.update();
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

/// Starts docking with the beam on the middle of the stern, then lets go of all buttons.
fn start_docking(app: &mut App, ship: Entity, transport: Entity) {
    app.update();
    let stern = app.world().resource::<TransportConfig>().winch();
    beam_transport(app, ship, transport, stern);
    press_attach(app, ship);
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    let state = transport_state(app, transport);
    assert!(
        matches!(state, TransportState::Docking { .. }),
        "docking should start: {state:?}"
    );
}

fn transport_state(app: &App, transport: Entity) -> TransportState {
    app.world().get::<Transport>(transport).unwrap().state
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

fn is_aboard(app: &App, ship: Entity) -> bool {
    app.world().get::<ShipInactive>(ship) == Some(&ShipInactive::Aboard)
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
        let started = app.world().resource::<SimTick>().0;
        run_until(&mut app, 64 * 10, |app| is_aboard(app, ship));
        let took = app.world().resource::<SimTick>().0 - started;
        println!("{at}: {:.1} s", took as f32 / 64.0);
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

/// The shield takes every hit until it breaks; the hull behind it goes down from a few
/// cannon hits after that, and the load spills, the caller aboard with it.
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
    // A full shield takes a sustained attack, at least the cannon's sustained rate for a
    // good while, then the hull only a few bolts.
    let shield_bolts = (config.max_shield / bolt).ceil() as u32;
    let hull_bolts = (config.max_health / bolt).ceil() as u32;
    assert!(shield_bolts >= 20, "{shield_bolts} bolts break the shield");
    assert!(hull_bolts <= 8, "{hull_bolts} bolts finish the hull");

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

/// Where transports warped out so far.
fn warp_outs(app: &mut App) -> Vec<Vec2> {
    use avian2d::prelude::Position;
    let mut q = app.world_mut().query_filtered::<&Position, With<WarpOut>>();
    q.iter(app.world()).map(|position| position.0).collect()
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
        });
    app.update();
    assert!(app.world().get_entity(transport).is_err());
}

// --- Light & visibility ----------------------------------------------------------------

/// Star towards +X; a rock at (10, 0) shades the area just left of it.
/// Observer A at (4, 20), target B at (4, 0) inside the shadow.
fn visibility_scene() -> (App, Entity, Entity) {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    let a = spawn_test_ship(&mut app, Vec2::new(4.0, 20.0));
    let b = spawn_test_ship(&mut app, Vec2::new(4.0, 0.0));
    app.update();
    app.update();
    (app, a, b)
}

fn sees(app: &App, observer: Entity, target: Entity) -> bool {
    app.world()
        .get::<Sight>(observer)
        .unwrap()
        .visible
        .contains(&target)
}

fn teleport(app: &mut App, entity: Entity, to: Vec2) {
    use avian2d::prelude::Position;
    app.world_mut()
        .entity_mut(entity)
        .insert((Position(to), Transform::from_translation(to.extend(0.0))));
    app.update();
    app.update();
}

#[test]
fn ships_hide_in_asteroid_shadows() {
    let (mut app, a, b) = visibility_scene();
    assert!(!sees(&app, a, b), "B is in the rock's shadow");
    // Lit, open space: beside the shadow, which the low star makes long.
    teleport(&mut app, b, Vec2::new(4.0, -12.0));
    assert!(sees(&app, a, b), "B is lit and in line of sight");
}

#[test]
fn asteroids_block_line_of_sight() {
    let (mut app, a, b) = visibility_scene();
    // B lit, on the star side of the rock; A on the far side, rock in between.
    teleport(&mut app, b, Vec2::new(18.0, 0.0));
    teleport(&mut app, a, Vec2::new(-12.0, 0.0));
    assert!(!sees(&app, a, b), "the rock blocks the view");
}

/// A wreck-like body: a static box that is no asteroid but blocks light and sight.
fn spawn_test_solid(app: &mut App, position: Vec2) -> Entity {
    use avian2d::prelude::{Collider, Position, RigidBody};
    let half = Vec2::new(3.0, 4.0);
    let outline = vec![
        -half,
        Vec2::new(half.x, -half.y),
        half,
        Vec2::new(-half.x, half.y),
    ];
    app.world_mut()
        .spawn((
            RigidBody::Static,
            Collider::rectangle(half.x * 2.0, half.y * 2.0),
            CrossSection::convex(&outline),
            ShadowCaster::prism(&outline, 3.2),
            Position(position),
            Transform::from_translation(position.extend(0.0)),
        ))
        .id()
}

#[test]
fn any_solid_body_casts_shadows_and_blocks_sight() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    spawn_test_solid(&mut app, Vec2::new(10.0, 0.0));
    let a = spawn_test_ship(&mut app, Vec2::new(4.0, 20.0));
    let b = spawn_test_ship(&mut app, Vec2::new(4.0, 0.0));
    app.update();
    app.update();
    assert!(!sees(&app, a, b), "B is in the body's shadow");
    teleport(&mut app, b, Vec2::new(4.0, -12.0));
    assert!(sees(&app, a, b), "B is lit and in line of sight");
    // B lit, on the star side; A on the far side, the body in between.
    teleport(&mut app, b, Vec2::new(18.0, 0.0));
    teleport(&mut app, a, Vec2::new(-12.0, 0.0));
    assert!(!sees(&app, a, b), "the body blocks the view");
}

#[test]
fn sensors_see_through_shadow() {
    let (mut app, a, b) = visibility_scene();
    teleport(&mut app, a, Vec2::new(4.0, 6.0));
    assert!(sees(&app, a, b), "B is within sensor range");
}

#[test]
fn headlight_reveals_shadowed_ships_and_firing_exposes() {
    let (mut app, a, b) = visibility_scene();
    // A's turret (and headlight) turns towards B; the hull stays put.
    app.world_mut().entity_mut(a).insert(ShipInput {
        aim: Vec2::NEG_Y,
        lights: true,
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }
    assert!(sees(&app, a, b), "A's headlight lights B");

    app.world_mut().entity_mut(a).insert(ShipInput {
        aim: Vec2::NEG_Y,
        ..default()
    });
    app.update();
    assert!(!sees(&app, a, b), "lights off: B is back in the dark");

    // Firing exposes B, even in the shadow (it fires away from A).
    app.world_mut().entity_mut(b).insert(ShipInput {
        fire: true,
        ..default()
    });
    app.update();
    app.update();
    assert!(sees(&app, a, b), "firing reveals B");
}

/// In open, starlit space: seen within `ship_sight_range`, not beyond it (once out of
/// view: one in view is kept a little farther).
#[test]
fn ships_see_nothing_beyond_their_sight_range() {
    let mut app = empty_app();
    let range = app.world().resource::<LightConfig>().ship_sight_range;
    let a = spawn_test_ship(&mut app, Vec2::ZERO);
    let b = spawn_test_ship(&mut app, Vec2::new(range + 2.0, 0.0));
    app.update();
    app.update();
    assert!(!sees(&app, a, b), "B is beyond A's sight range");
    assert!(!sees(&app, b, a), "and A beyond B's");
    teleport(&mut app, b, Vec2::new(range - 2.0, 0.0));
    assert!(sees(&app, a, b), "B is lit, in line of sight and in range");
}

/// Balance (PLAN §7.3): a ship in a rock's shadow is seen only close, not at the range a
/// lit one is.
#[test]
fn a_ship_in_star_shadow_is_seen_only_close() {
    let (mut app, a, b) = visibility_scene();
    assert!(!sees(&app, a, b), "20 m away in the shadow");
    teleport(&mut app, a, Vec2::new(4.0, 12.0));
    assert!(sees(&app, a, b), "12 m away, beyond the sensor");
}

/// A ship on the threshold doesn't flicker: once seen, it is kept a little beyond the
/// reach it is found at, and found again only within that reach.
#[test]
fn sight_holds_a_ship_on_the_threshold() {
    let (mut app, a, b) = visibility_scene();
    let reach = 15.0; // 100 m optics, 0.85 concealment in the shadow
    teleport(&mut app, a, Vec2::new(4.0, reach - 1.0));
    assert!(sees(&app, a, b));
    teleport(&mut app, a, Vec2::new(4.0, reach + 1.0));
    assert!(sees(&app, a, b), "kept just past the reach");
    teleport(&mut app, a, Vec2::new(4.0, reach * 1.1 + 0.5));
    assert!(!sees(&app, a, b), "lost past the margin");
    teleport(&mut app, a, Vec2::new(4.0, reach + 1.0));
    assert!(!sees(&app, a, b), "not found again until within the reach");
}

/// One fog cloud like a match's dense patch: a blob of radius 12 m and density 0.9 at the
/// origin, in open starlit space, with a ship in its middle.
fn fog_scene() -> (App, Entity) {
    let mut app = empty_app();
    app.world_mut().spawn(FogCloud::new(
        FogKind::Patch,
        vec![FogBlob {
            center: Vec2::ZERO,
            radius: 12.0,
            density: 0.9,
        }],
    ));
    let hidden = spawn_test_ship(&mut app, Vec2::ZERO);
    (app, hidden)
}

/// Balance (PLAN §7.3): fog hides a ship even closer than a shadow does.
#[test]
fn a_ship_in_fog_is_seen_closer_still() {
    let (mut app, hidden) = fog_scene();
    let observer = spawn_test_ship(&mut app, Vec2::new(12.0, 0.0));
    app.update();
    app.update();
    assert!(
        !sees(&app, observer, hidden),
        "12 m away: a shadow would show it"
    );
    teleport(&mut app, observer, Vec2::new(9.0, 0.0));
    assert!(sees(&app, observer, hidden), "9 m away, beyond the sensor");
    // The fog in between blinds the observer too: a ship it looks at through the cloud
    // is about as hidden as one in it.
    let behind = spawn_test_ship(&mut app, Vec2::new(-12.0, 0.0));
    teleport(&mut app, observer, Vec2::new(12.0, 0.0));
    assert!(
        !sees(&app, observer, behind),
        "24 m away, through the cloud"
    );
    teleport(&mut app, observer, Vec2::new(-12.0, 30.0));
    assert!(sees(&app, observer, behind), "30 m away, past the cloud");
}

/// Balance (PLAN §7.3): firing in fog gives a ship away from afar.
#[test]
fn firing_in_fog_gives_a_ship_away() {
    let (mut app, hidden) = fog_scene();
    let observer = spawn_test_ship(&mut app, Vec2::new(60.0, 0.0));
    app.update();
    app.update();
    assert!(!sees(&app, observer, hidden));
    // It fires away from the observer.
    app.world_mut().entity_mut(hidden).insert(ShipInput {
        aim: Vec2::NEG_X,
        fire: true,
        ..default()
    });
    app.update();
    app.update();
    assert!(sees(&app, observer, hidden), "60 m away, firing");
}

/// How clearly `observer` makes out `target` (PLAN §7.3): 1 seen, less glimpsed, 0 hidden.
fn clarity(app: &App, observer: Entity, target: Entity) -> f32 {
    app.world().get::<Sight>(observer).unwrap().clarity(target)
}

fn glimpsed(app: &App, observer: Entity, target: Entity) -> bool {
    let clarity = clarity(app, observer, target);
    !sees(app, observer, target) && clarity > 0.0 && clarity < 1.0
}

/// Beyond its reach for a ship in a shadow, an observer glimpses it, out to the band's
/// edge (reach 15 m, band to 22.5 m).
#[test]
fn a_ship_slipping_into_shadow_is_glimpsed_then_hidden_farther_away() {
    let (mut app, a, b) = visibility_scene();
    teleport(&mut app, b, Vec2::new(4.0, -12.0));
    assert!(sees(&app, a, b), "lit");
    assert_eq!(clarity(&app, a, b), 1.0);
    teleport(&mut app, b, Vec2::new(4.0, 0.0));
    assert!(glimpsed(&app, a, b), "20 m away in the shadow");
    let in_band = clarity(&app, a, b);
    teleport(&mut app, a, Vec2::new(4.0, 17.0));
    assert!(clarity(&app, a, b) > in_band, "clearer closer to the reach");
    teleport(&mut app, a, Vec2::new(4.0, 30.0));
    assert_eq!(clarity(&app, a, b), 0.0, "30 m away, beyond the band");
}

#[test]
fn a_ship_in_fog_is_glimpsed_then_hidden_farther_away() {
    let (mut app, hidden) = fog_scene();
    let observer = spawn_test_ship(&mut app, Vec2::new(12.0, 0.0));
    app.update();
    app.update();
    assert!(
        glimpsed(&app, observer, hidden),
        "12 m away, just past the reach"
    );
    teleport(&mut app, observer, Vec2::new(9.0, 0.0));
    assert!(sees(&app, observer, hidden));
    teleport(&mut app, observer, Vec2::new(20.0, 0.0));
    assert_eq!(clarity(&app, observer, hidden), 0.0, "20 m away");
}

#[test]
fn a_ship_flying_away_is_glimpsed_past_the_sight_range() {
    let mut app = empty_app();
    let range = app.world().resource::<LightConfig>().ship_sight_range;
    let a = spawn_test_ship(&mut app, Vec2::ZERO);
    let b = spawn_test_ship(&mut app, Vec2::new(range - 2.0, 0.0));
    app.update();
    app.update();
    assert!(sees(&app, a, b));
    teleport(&mut app, b, Vec2::new(range * 1.2, 0.0));
    assert!(glimpsed(&app, a, b));
    teleport(&mut app, b, Vec2::new(range * 1.6, 0.0));
    assert_eq!(clarity(&app, a, b), 0.0);
}

/// Line of sight comes first: a ship in plain view behind a rock is hidden, not glimpsed.
#[test]
fn a_ship_out_of_line_of_sight_is_never_glimpsed() {
    let (mut app, a, b) = visibility_scene();
    teleport(&mut app, b, Vec2::new(18.0, 0.0));
    teleport(&mut app, a, Vec2::new(-12.0, 0.0));
    assert_eq!(clarity(&app, a, b), 0.0);
    teleport(&mut app, a, Vec2::new(-40.0, 0.0));
    assert_eq!(clarity(&app, a, b), 0.0, "farther, still behind the rock");
}

/// A headlight shining out from behind a rock is to be seen, but its ship stays hidden.
#[test]
fn a_headlight_shows_past_a_rock_without_its_ship() {
    use bevy::ecs::system::RunSystemOnce;
    let mut app = empty_app();
    // Big enough to hide the ship's pool and, pointed at it, the whole headlight.
    spawn_test_asteroid(&mut app, Vec2::ZERO, 12.0);
    let a = spawn_test_ship(&mut app, Vec2::new(-30.0, 0.0));
    let b = spawn_test_ship(&mut app, Vec2::new(15.0, 0.0));
    let light_shows = |app: &mut App| {
        app.world_mut()
            .run_system_once(
                move |surroundings: Surroundings,
                      positions: Query<&avian2d::prelude::Position>,
                      lights: Query<&LightSource>| {
                    let [observer, origin] = [a, b].map(|ship| positions.get(ship).unwrap().0);
                    surroundings.light_shows(lights.get(b).unwrap(), origin, observer, 100.0)
                },
            )
            .unwrap()
    };
    let shine = |app: &mut App, aim: Vec2| {
        app.world_mut().entity_mut(b).insert(ShipInput {
            aim,
            lights: true,
            ..default()
        });
        // The turret takes a moment to turn.
        for _ in 0..128 {
            app.update();
        }
    };
    shine(&mut app, Vec2::Y);
    assert!(light_shows(&mut app), "shining out from behind the rock");
    assert_eq!(clarity(&app, a, b), 0.0, "the ship itself stays hidden");
    shine(&mut app, Vec2::NEG_X);
    assert!(!light_shows(&mut app), "shining at the rock");
}

/// A tractor beam is in view if any part of it is within range and past the rock, however
/// dark it is there.
#[test]
fn a_beam_shows_where_no_cross_section_hides_it() {
    use bevy::ecs::system::RunSystemOnce;
    let mut app = empty_app();
    spawn_test_asteroid(&mut app, Vec2::ZERO, 8.0);
    app.update();
    let mut shows = |from: Vec2, to: Vec2, range: f32| {
        app.world_mut()
            .run_system_once(move |surroundings: Surroundings| {
                surroundings.beam_shows(from, to, Vec2::new(-30.0, 0.0), range)
            })
            .unwrap()
    };
    let behind_rock = Vec2::new(15.0, 0.0);
    assert!(
        !shows(behind_rock, Vec2::new(45.0, 0.0), 100.0),
        "wholly behind"
    );
    assert!(
        shows(behind_rock, Vec2::new(15.0, 38.0), 100.0),
        "partly past it"
    );
    assert!(
        shows(Vec2::new(15.0, 38.0), behind_rock, 100.0),
        "either way round"
    );
    assert!(
        !shows(behind_rock, Vec2::new(15.0, 38.0), 40.0),
        "out of range"
    );
    assert!(
        shows(Vec2::new(-20.0, 0.0), Vec2::new(-8.0, 0.0), 100.0),
        "held onto the rock's near side"
    );
}

fn contacts(app: &App, observer: Entity) -> Vec<kyper_sim::light::Contact> {
    app.world().get::<Sight>(observer).unwrap().contacts.clone()
}

/// B starts lit and in A's view at (4, -12), then slips into the rock's shadow.
fn lost_contact_scene() -> (App, Entity, Entity) {
    let (mut app, a, b) = visibility_scene();
    teleport(&mut app, b, Vec2::new(4.0, -12.0));
    assert!(sees(&app, a, b));
    assert!(contacts(&app, a).is_empty());
    teleport(&mut app, b, Vec2::new(4.0, 0.0));
    assert!(!sees(&app, a, b));
    (app, a, b)
}

#[test]
fn losing_sight_of_a_ship_remembers_where_it_was() {
    let (mut app, a, b) = lost_contact_scene();
    let lost = contacts(&app, a);
    assert_eq!(lost.len(), 1);
    assert_eq!(lost[0].ship, b);
    assert!(
        lost[0].position.distance(Vec2::new(4.0, 0.0)) < 0.1,
        "{:?}",
        lost[0]
    );
    assert!(
        contacts(&app, b).iter().all(|contact| contact.ship != a),
        "B never lost A"
    );

    teleport(&mut app, b, Vec2::new(4.0, -12.0));
    assert!(sees(&app, a, b));
    assert!(contacts(&app, a).is_empty(), "seen again: no longer lost");
}

#[test]
fn a_lost_contact_is_forgotten_when_the_ship_is_destroyed() {
    let (mut app, a, b) = lost_contact_scene();
    app.world_mut()
        .entity_mut(b)
        .insert(ShipInactive::Destroyed {
            end: ShipEnd::Explosion,
            at: Vec2::ZERO,
        });
    app.update();
    assert!(contacts(&app, a).is_empty());
}

#[test]
fn a_lost_contact_expires() {
    let (mut app, a, _) = lost_contact_scene();
    let memory_ticks = app.world().resource::<LightConfig>().contact_memory_ticks;
    // `lost_contact_scene` already ran a tick past the loss.
    for _ in 0..memory_ticks - 2 {
        app.update();
    }
    assert_eq!(contacts(&app, a).len(), 1, "still remembered");
    app.update();
    assert!(contacts(&app, a).is_empty(), "forgotten");
}

// --- Probes ----------------------------------------------------------------------------

/// A at (20, 0) and B at (4, 0) on either side of the rock at (10, 0), B in its shadow:
/// neither sees the other, and neither remembers the other.
fn probe_scene() -> (App, Entity, Entity) {
    let (mut app, a, b) = visibility_scene();
    teleport(&mut app, a, Vec2::new(20.0, 0.0));
    assert!(!sees(&app, a, b) && !sees(&app, b, a));
    for ship in [a, b] {
        app.world_mut()
            .get_mut::<Sight>(ship)
            .unwrap()
            .contacts
            .clear();
    }
    (app, a, b)
}

/// Turns `ship`'s turret to `aim`, then presses `kind`'s use button for a tick.
fn launch_item(app: &mut App, ship: Entity, kind: ItemKind, aim: Vec2) {
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput { aim, ..default() });
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim,
        use_item: Some(kind),
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput { aim, ..default() });
}

fn probes(app: &mut App) -> Vec<(Entity, Probe, Vec2)> {
    use avian2d::prelude::Position;
    app.world_mut()
        .query::<(Entity, &Probe, &Position)>()
        .iter(app.world())
        .map(|(entity, probe, position)| (entity, *probe, position.0))
        .collect()
}

/// Smoke dropped by a lit ship in plain view hides it within a moment, and once it has
/// thinned out and is gone, the ship is in view again.
#[test]
fn smoke_hides_a_ship_until_it_thins_out() {
    let (mut app, a, b) = visibility_scene();
    {
        let mut config = app.world_mut().resource_mut::<SmokeConfig>();
        config.lifetime_ticks = 128;
        config.thin_ticks = 32;
    }
    teleport(&mut app, b, Vec2::new(4.0, -12.0));
    assert!(sees(&app, a, b), "lit, 32 m away");
    give_items(&mut app, b, ItemKind::Smoke, 1);
    launch_item(&mut app, b, ItemKind::Smoke, Vec2::Y);
    assert_eq!(item_count(&app, b, ItemKind::Smoke), 0);
    let smoke = |app: &mut App| {
        app.world_mut()
            .query::<&FogCloud>()
            .iter(app.world())
            .filter(|cloud| cloud.kind() == FogKind::Smoke)
            .count()
    };
    assert_eq!(smoke(&mut app), 1);
    for _ in 0..48 {
        app.update();
    }
    assert!(!sees(&app, a, b), "in the smoke");
    for _ in 0..96 {
        app.update();
    }
    assert_eq!(smoke(&mut app), 0, "gone");
    assert!(sees(&app, a, b), "in view again");
}

/// A flare shot towards a ship hiding in a rock's shadow lights it up, until it burns out.
#[test]
fn a_flare_lights_up_a_ship_in_a_shadow_until_it_burns_out() {
    let (mut app, a, b) = visibility_scene();
    {
        let mut config = app.world_mut().resource_mut::<FlareConfig>();
        // It stops about 12 m out, 7 m short of B.
        config.launch_speed = 12.0 * config.damping;
        config.burn_ticks = 192;
    }
    assert!(!sees(&app, a, b), "20 m away in the shadow");
    give_items(&mut app, a, ItemKind::Flare, 1);
    launch_item(&mut app, a, ItemKind::Flare, Vec2::NEG_Y);
    let flares = |app: &mut App| {
        app.world_mut()
            .query::<(&Flare, &avian2d::prelude::Position)>()
            .iter(app.world())
            .map(|(_, position)| position.0)
            .collect::<Vec<_>>()
    };
    for _ in 0..128 {
        app.update();
    }
    let [flare] = flares(&mut app)[..] else {
        panic!("one flare: {:?}", flares(&mut app));
    };
    assert!(
        flare.distance(Vec2::new(4.0, 0.0)) < 12.0,
        "near B: {flare}"
    );
    assert!(sees(&app, a, b), "lit by the flare");
    for _ in 0..64 {
        app.update();
    }
    assert!(flares(&mut app).is_empty(), "burnt out");
    assert!(!sees(&app, a, b), "in the dark again");
}

/// A decoy sounds like a ship's engine, and another ship's probe pings it as if it were
/// one.
#[test]
fn a_decoy_is_heard_and_pinged_like_a_ship() {
    let (mut app, a, b) = probe_scene();
    give_items(&mut app, b, ItemKind::Decoy, 1);
    give_items(&mut app, a, ItemKind::BasicProbe, 1);
    // Along the rock's shadow, so A doesn't see it.
    launch_item(&mut app, b, ItemKind::Decoy, Vec2::NEG_X);
    let mut decoys = app.world_mut().query_filtered::<Entity, With<Decoy>>();
    let [decoy] = decoys.iter(app.world()).collect::<Vec<_>>()[..] else {
        panic!("one decoy");
    };
    app.update();
    let tick = app.world().resource::<SimTick>().0;
    let heard = app
        .world()
        .resource::<Noises>()
        .heard(a, Vec2::new(-20.0, 0.0), &Sight::default(), tick - 1..tick)
        .copied();
    assert!(
        heard.is_some_and(|noise| noise.source == decoy),
        "an engine: {heard:?}"
    );
    launch_item(&mut app, a, ItemKind::BasicProbe, Vec2::new(-1.0, 0.7));
    for _ in 0..64 {
        app.update();
    }
    let pinged: Vec<Entity> = contacts(&app, a)
        .iter()
        .map(|contact| contact.ship)
        .collect();
    assert!(!sees(&app, a, decoy), "a ping, not sight");
    assert!(pinged.contains(&decoy), "{pinged:?}");
    let own: Vec<Entity> = contacts(&app, b)
        .iter()
        .map(|contact| contact.ship)
        .collect();
    assert!(!own.contains(&decoy), "not by its own ship's probes");
}

/// A mine dropped behind a ship stays inert while the ship gets clear; once live, it is
/// anybody's: a ship that stayed by it sets it off.
#[test]
fn a_dropped_mine_spares_its_ship_for_a_moment_then_arms() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::Mine, 1);
    launch_item(&mut app, ship, ItemKind::Mine, Vec2::Y);
    assert_eq!(item_count(&app, ship, ItemKind::Mine), 0);
    let mine = |app: &mut App| {
        app.world_mut()
            .query::<(&Mine, &avian2d::prelude::Position)>()
            .iter(app.world())
            .map(|(mine, position)| (*mine, position.0))
            .next()
    };
    let Some((Mine::Settling { live_tick }, spot)) = mine(&mut app) else {
        panic!("settling: {:?}", mine(&mut app));
    };
    assert!(spot.y < -1.0, "behind the ship: {spot}");
    while app.world().resource::<SimTick>().0 < live_tick {
        assert!(matches!(mine(&mut app), Some((Mine::Settling { .. }, _))));
        app.update();
    }
    app.update();
    assert!(
        matches!(mine(&mut app), Some((Mine::Armed { .. }, _))),
        "{:?}",
        mine(&mut app)
    );
}

/// A rocket leaves slowly, speeds up to its top speed and blows up the ship in its way.
#[test]
fn a_rocket_speeds_up_and_blows_up_what_it_hits() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let a = spawn_test_ship(&mut app, Vec2::ZERO);
    let b = spawn_test_ship(&mut app, Vec2::new(0.0, 60.0));
    app.update();
    give_items(&mut app, a, ItemKind::Rocket, 1);
    launch_item(&mut app, a, ItemKind::Rocket, Vec2::Y);
    assert_eq!(item_count(&app, a, ItemKind::Rocket), 0);
    let speed = |app: &mut App| -> Option<f32> {
        app.world_mut()
            .query::<(&Projectile, &LinearVelocity)>()
            .iter(app.world())
            .find(|(projectile, _)| projectile.kind == ProjectileKind::Rocket)
            .map(|(_, velocity)| velocity.length())
    };
    let launch_speed = speed(&mut app).expect("a rocket in flight");
    let config = app.world().resource::<RocketConfig>().clone();
    assert!(launch_speed < config.launch_speed + 5.0, "{launch_speed}");
    for _ in 0..30 {
        app.update();
    }
    let later = speed(&mut app).expect("still flying");
    assert!(later > launch_speed + 20.0, "{launch_speed} -> {later}");
    let shield_before = app.world().get::<Shield>(b).unwrap().max;
    for _ in 0..64 {
        app.update();
    }
    assert!(speed(&mut app).is_none(), "exploded");
    let shield = app.world().get::<Shield>(b).unwrap().charge;
    assert!(shield < shield_before - 50.0, "{shield}");
}

/// A rocket fired from a ship drifting sideways flies along the turret, not off at an angle.
#[test]
fn a_rocket_flies_along_the_turret_from_a_drifting_ship() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let a = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    app.world_mut()
        .entity_mut(a)
        .insert(LinearVelocity(Vec2::new(25.0, 10.0)));
    give_items(&mut app, a, ItemKind::Rocket, 1);
    launch_item(&mut app, a, ItemKind::Rocket, Vec2::Y);
    for _ in 0..20 {
        app.update();
        let velocity = app
            .world_mut()
            .query::<(&Projectile, &LinearVelocity)>()
            .iter(app.world())
            .find(|(projectile, _)| projectile.kind == ProjectileKind::Rocket)
            .map(|(_, velocity)| velocity.0)
            .expect("a rocket in flight");
        assert!(velocity.x.abs() < 0.01 && velocity.y > 10.0, "{velocity}");
    }
}

fn controls(app: &App, ship: Entity) -> ShipControls {
    *app.world().get::<ShipControls>(ship).unwrap()
}

/// An EMP rocket takes no shield, but the ship it hits drifts on without answering its
/// pilot, spinning as it was, until the pulse wears off.
#[test]
fn an_emp_rocket_leaves_a_ship_drifting() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let a = spawn_test_ship(&mut app, Vec2::ZERO);
    let b = spawn_test_ship(&mut app, Vec2::new(0.0, 40.0));
    app.update();
    give_items(&mut app, a, ItemKind::EmpRocket, 1);
    launch_item(&mut app, a, ItemKind::EmpRocket, Vec2::Y);
    assert_eq!(item_count(&app, a, ItemKind::EmpRocket), 0);
    let mut waited = 0;
    while controls(&app, b) == ShipControls::Online {
        app.update();
        waited += 1;
        assert!(waited < 200, "never hit");
    }
    assert_eq!(controls(&app, a), ShipControls::Online, "far enough away");
    let full = app.world().get::<Shield>(b).unwrap().max;
    assert_eq!(app.world().get::<Shield>(b).unwrap().charge, full);

    let drift = Vec2::new(6.0, 0.0);
    app.world_mut().entity_mut(b).insert(LinearVelocity(drift));
    let pilot_input = ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::NEG_X,
        },
        brake: true,
        fire: true,
        aim: Vec2::X,
        ..default()
    };
    let disable_ticks = app.world().resource::<RocketConfig>().emp.disable_ticks;
    for _ in 0..disable_ticks - 10 {
        app.world_mut().entity_mut(b).insert(pilot_input);
        app.update();
    }
    let velocity = app.world().get::<LinearVelocity>(b).unwrap().0;
    assert!(
        velocity.x > 1.0 && velocity.x <= drift.x,
        "drifts on: {velocity}"
    );
    let shots = app
        .world_mut()
        .query::<&Projectile>()
        .iter(app.world())
        .count();
    assert_eq!(shots, 0, "its gun is dead too");

    for _ in 0..64 {
        app.world_mut().entity_mut(b).insert(pilot_input);
        app.update();
    }
    assert_eq!(controls(&app, b), ShipControls::Online);
    let later = app.world().get::<LinearVelocity>(b).unwrap().0;
    assert!(
        later.x < velocity.x - 3.0,
        "flies again: {velocity} -> {later}"
    );
}

/// An EMP mine disables the ships in its radius, wider than an explosive one's, but not one
/// behind a rock or out of reach.
#[test]
fn an_emp_mine_disables_the_ships_in_its_radius_that_no_rock_covers() {
    let mut app = empty_app();
    let config = app.world().resource::<MineConfig>().clone();
    assert!((1.5..=2.0).contains(&(config.emp.radius / config.blast.radius)));
    let near = spawn_test_ship(&mut app, Vec2::new(0.0, 3.0));
    let in_reach = spawn_test_ship(&mut app, Vec2::new(0.0, -10.0));
    let covered = spawn_test_ship(&mut app, Vec2::new(11.0, 0.0));
    let far = spawn_test_ship(&mut app, Vec2::new(-20.0, 0.0));
    spawn_test_asteroid(&mut app, Vec2::new(5.5, 0.0), 2.0);
    app.world_mut().spawn(kyper_sim::mine::mine_bundle(
        &config,
        MineKind::Emp,
        Vec2::ZERO,
    ));
    for _ in 0..config.arm_ticks + 10 {
        app.update();
    }
    let disabled = |ship| matches!(controls(&app, ship), ShipControls::Disabled { .. });
    assert!(disabled(near));
    assert!(disabled(in_reach), "wider than a blast");
    assert!(!disabled(covered), "behind the rock");
    assert!(!disabled(far));
    let shield = app.world().get::<Shield>(near).unwrap();
    assert_eq!(shield.charge, shield.max, "no damage");
}

/// A charging gun hit by an EMP loses its charge instead of firing it.
#[test]
fn an_emp_fizzles_a_charging_shot() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.world_mut()
        .entity_mut(ship)
        .insert(Weapons::new(WeaponKind::ChargeCannon));
    app.update();
    let charging = ShipInput {
        aim: Vec2::Y,
        fire: true,
        ..default()
    };
    for _ in 0..20 {
        app.world_mut().entity_mut(ship).insert(charging);
        app.update();
    }
    let until_tick = app.world().resource::<SimTick>().0 + 30;
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipControls::Disabled { until_tick });
    for _ in 0..10 {
        app.update();
    }
    let shots = app
        .world_mut()
        .query::<&Projectile>()
        .iter(app.world())
        .count();
    assert_eq!(shots, 0);
}

/// A basic probe shot past the rock finds B in its shadow: a ping for A, not sight. The
/// probe came out of A's hold, and launching it exposed A.
#[test]
fn a_basic_probe_pings_a_ship_behind_a_rock() {
    let (mut app, a, b) = probe_scene();
    give_items(&mut app, a, ItemKind::BasicProbe, 2);
    let tick = app.world().resource::<SimTick>().0;
    launch_item(&mut app, a, ItemKind::BasicProbe, Vec2::new(-1.0, 0.7));
    assert_eq!(item_count(&app, a, ItemKind::BasicProbe), 1);
    assert_eq!(probes(&mut app).len(), 1);
    assert!(
        app.world().get::<Exposure>(a).unwrap().until_tick > tick + 2,
        "launching exposes the ship"
    );
    for _ in 0..64 {
        app.update();
    }
    assert!(!sees(&app, a, b), "a ping, not sight");
    let found = contacts(&app, a);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].ship, b);
    assert!(found[0].position.distance(Vec2::new(4.0, 0.0)) < 0.5);
    assert!(contacts(&app, b).is_empty(), "B isn't told");
}

/// A ping tracks the ship: A knows where B is as B flies off, until the track runs out.
/// The basic probe flies on at its launch speed meanwhile.
#[test]
fn a_ping_tracks_the_ship_until_the_track_runs_out() {
    use avian2d::prelude::LinearVelocity;
    let (mut app, a, b) = probe_scene();
    give_items(&mut app, a, ItemKind::BasicProbe, 1);
    launch_item(&mut app, a, ItemKind::BasicProbe, Vec2::new(-1.0, 0.7));
    let [(probe, ..)] = probes(&mut app)[..] else {
        panic!("one probe");
    };
    let launch_speed = app.world().get::<LinearVelocity>(probe).unwrap().length();
    for _ in 0..64 {
        app.update();
    }
    let speed = app.world().get::<LinearVelocity>(probe).unwrap().length();
    assert!(
        (speed - launch_speed).abs() < 0.5,
        "{launch_speed} -> {speed}"
    );
    let tracks = app.world().get::<Sight>(a).unwrap().tracks.clone();
    assert_eq!(tracks.len(), 1, "{tracks:?}");

    // Farther off than A sees, and out of the probe's range.
    let away = Vec2::new(-180.0, -100.0);
    teleport(&mut app, b, away);
    app.update();
    assert!(!sees(&app, a, b));
    let found = contacts(&app, a);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].kind, ContactKind::Tracked);
    assert!(found[0].position.distance(away) < 1.0, "{found:?}");

    // The last ping, before B left, renewed the track for this long.
    let track_ticks = app.world().resource::<ProbeConfig>().track_ticks;
    for _ in 0..track_ticks + 64 {
        app.update();
    }
    assert!(app.world().get::<Sight>(a).unwrap().tracks.is_empty());
    let tick = app.world().resource::<SimTick>().0;
    assert!(
        contacts(&app, a)
            .iter()
            .all(|contact| contact.tick + 32 < tick),
        "no longer followed"
    );
}

/// Without a probe in the hold, the button does nothing; a probe shot straight into the
/// rock breaks on it, having found nothing behind it.
#[test]
fn probes_need_the_item_and_a_clear_line() {
    let (mut app, a, b) = probe_scene();
    launch_item(&mut app, a, ItemKind::BasicProbe, Vec2::new(-1.0, 0.7));
    assert!(probes(&mut app).is_empty());

    give_items(&mut app, a, ItemKind::BasicProbe, 1);
    launch_item(&mut app, a, ItemKind::BasicProbe, Vec2::NEG_X);
    assert_eq!(probes(&mut app).len(), 1);
    for _ in 0..64 {
        app.update();
    }
    assert!(probes(&mut app).is_empty(), "broken on the rock");
    assert!(contacts(&app, a).iter().all(|contact| contact.ship != b));
}

/// A drone probe flies round the rock in its way to its goal, holds there and dies when
/// its battery is flat.
#[test]
fn a_drone_probe_flies_round_a_rock_and_holds_at_its_goal() {
    use avian2d::prelude::LinearVelocity;
    let (mut app, a, _) = probe_scene();
    give_items(&mut app, a, ItemKind::DroneProbe, 1);
    launch_item(&mut app, a, ItemKind::DroneProbe, Vec2::NEG_X);
    let [(drone, probe, _)] = probes(&mut app)[..] else {
        panic!("one drone");
    };
    let ProbeKind::Drone { goal } = probe.kind else {
        panic!("a drone: {probe:?}");
    };
    let config = app.world().resource::<ProbeConfig>().clone();
    assert!(goal.distance(Vec2::new(20.0 - config.drone_range, 0.0)) < 0.1);

    for _ in 0..12 * 64 {
        app.update();
    }
    let [(_, _, at)] = probes(&mut app)[..] else {
        panic!("still flying");
    };
    assert!(at.distance(goal) < 3.0, "at its goal {goal}: {at}");
    let speed = app.world().get::<LinearVelocity>(drone).unwrap().0.length();
    assert!(speed < 1.0, "holding: {speed}");

    for _ in 0..config.drone_battery_ticks {
        app.update();
    }
    assert!(probes(&mut app).is_empty(), "battery flat");
}

// --- Hidden veins and prospectors ------------------------------------------------------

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
    let find = |find: &Find| (find.rock, find.deposit.kind);
    survey.finds.iter().map(find).collect()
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
            survey.finds.push(Find { rock, deposit });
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
    survey.finds.push(Find { rock, deposit });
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

// --- AI --------------------------------------------------------------------------------

/// Substances that make a pilot's hold heavy enough to evacuate (`AiConfig::evacuate_fill`).
fn heavy_load(app: &App, ai: Entity) -> u32 {
    substance_capacity(app, ai) * 2 / 3
}

fn spawn_test_ai(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<ShipConfig>().clone();
    let ship = {
        let mut commands = app.world_mut().commands();
        spawn_ai_ship(&mut commands, &config, position)
    };
    app.world_mut().flush();
    ship
}

/// An AI flies to a rock with substances, beams it, presses drill and drills it.
#[test]
fn ai_drills_a_rock() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 3.0);
    app.update();
    set_deposit(&mut app, rock, DepositKind::Brack);
    run_until(&mut app, 64 * 20, |app| {
        app.world().get::<Hold>(ai).unwrap().substances().units() >= 3
    });
    let goal = app.world().get::<AiPilot>(ai).unwrap().goal;
    assert!(
        app.world().get::<Hold>(ai).unwrap().substances().units() >= 3,
        "AI should drill, goal: {goal:?}, drill: {:?}",
        clamp(&app, ai)
    );
}

#[test]
fn ai_attacks_visible_enemies() {
    let mut app = empty_app();
    // A perfect shot, so the test checks engaging rather than the odds of the aim error.
    app.world_mut().resource_mut::<AiConfig>().aim_error = 0.0;
    spawn_test_ai(&mut app, Vec2::ZERO);
    let enemy = spawn_test_ship(&mut app, Vec2::new(5.0, 18.0));
    for _ in 0..64 * 3 {
        app.update();
    }
    let charge = shield(&app, enemy);
    let destroyed = app.world().get::<ShipInactive>(enemy).is_some();
    assert!(
        destroyed || charge < 100.0,
        "AI should shoot the enemy, shield {charge}"
    );
}

/// An AI whose shield is gone, with no charge to restore it, doesn't take on a shielded
/// enemy: it hides behind the nearest rock, away from the enemy, with its lights off, and
/// drops the smoke it carries.
#[test]
fn ai_flees_an_enemy_it_would_lose_against_and_hides_behind_a_rock() {
    let mut app = empty_app();
    // The star behind the enemy: no shadow on the way to hold still in.
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = -std::f32::consts::FRAC_PI_2;
    let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
    let rock = Vec2::new(0.0, 20.0);
    spawn_test_asteroid(&mut app, rock, 5.0);
    let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, -18.0));
    app.update();
    app.world_mut().get_mut::<Shield>(pilot).unwrap().charge = 0.0;
    give_items(&mut app, pilot, ItemKind::Smoke, 1);
    for _ in 0..64 * 2 {
        app.update();
    }
    let AiGoal::Flee {
        threat, hide_at, ..
    } = app.world().get::<AiPilot>(pilot).unwrap().goal
    else {
        panic!(
            "flees: {:?}",
            app.world().get::<AiPilot>(pilot).unwrap().goal
        );
    };
    assert_eq!(threat, enemy);
    assert!(
        hide_at.y > rock.y + 4.0 && hide_at.distance(rock) < 12.0,
        "behind the rock: {hide_at}"
    );
    let position = app
        .world()
        .get::<avian2d::prelude::Position>(pilot)
        .unwrap()
        .0;
    assert!(position.y > 3.0, "on its way: {position}");
    let input = app.world().get::<ShipInput>(pilot).unwrap();
    assert!(!input.lights && !input.fire, "dark and quiet: {input:?}");
    assert_eq!(item_count(&app, pilot, ItemKind::Smoke), 0, "smoke dropped");
}

/// A pilot that fled a stronger rival at a vein can't tell when that one leaves. It stays away
/// from the vein and the one next to it for a while, rather than come back as soon as it is done
/// hiding, then drills there again.
#[test]
fn ai_keeps_away_for_a_while_from_a_vein_where_it_fled_a_rival() {
    let mut app = empty_app();
    // Well beyond the time it hides.
    let mut config = app.world_mut().resource_mut::<AiConfig>();
    let away_ticks = 2 * config.flee_ticks;
    config.given_up_ticks = away_ticks;
    let veins = [-7.0, 7.0].map(|x| spawn_test_asteroid(&mut app, Vec2::new(x, 0.0), 3.0));
    let rival = spawn_test_ship(&mut app, Vec2::new(0.0, 10.0));
    let start = Vec2::new(0.0, -15.0);
    let pilot = spawn_test_ai(&mut app, start);
    app.update();
    for vein in veins {
        set_deposit(&mut app, vein, DepositKind::Brack);
    }
    app.world_mut().get_mut::<Shield>(pilot).unwrap().charge = 30.0;
    let flees = |app: &mut App| matches!(ai_goal(app, pilot), AiGoal::Flee { .. });
    let mines = |app: &mut App| matches!(ai_goal(app, pilot), AiGoal::Mine { .. });
    run_until(&mut app, 32, flees);
    assert!(flees(&mut app), "{:?}", ai_goal(&app, pilot));

    app.world_mut().despawn(rival);
    for _ in 0..away_ticks - 64 {
        app.update();
        assert!(!mines(&mut app), "back at tick {}", tick(&app));
    }
    teleport(&mut app, pilot, start);
    run_until(&mut app, 64 * 3, mines);
    assert!(mines(&mut app), "{:?}", ai_goal(&app, pilot));
}

/// An AI with an even chance takes the fight.
#[test]
fn ai_fights_an_even_enemy() {
    let mut app = empty_app();
    let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
    spawn_test_ship(&mut app, Vec2::new(0.0, 18.0));
    for _ in 0..64 {
        app.update();
    }
    let goal = app.world().get::<AiPilot>(pilot).unwrap().goal;
    assert!(matches!(goal, AiGoal::Engage { .. }), "{goal:?}");
}

/// Of two enemies in sight, an AI engages the one it breaks soonest, the farther one whose
/// shield is gone, so it finishes the enemy it has worn down.
#[test]
fn ai_engages_the_weakest_enemy() {
    let mut app = empty_app();
    let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
    spawn_test_ship(&mut app, Vec2::new(-4.0, 12.0));
    let weak = spawn_test_ship(&mut app, Vec2::new(4.0, 18.0));
    app.update();
    app.world_mut().get_mut::<Shield>(weak).unwrap().charge = 0.0;
    for _ in 0..64 {
        app.update();
    }
    let goal = app.world().get::<AiPilot>(pilot).unwrap().goal;
    assert!(
        matches!(goal, AiGoal::Engage { enemy, .. } if enemy == weak),
        "{goal:?}"
    );
}

/// An AI fighting with the mining laser burns its target continuously instead of in bursts
/// like its guns.
#[test]
fn ai_burns_an_enemy_with_the_laser_continuously() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<AiConfig>().aim_error = 0.0;
    let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, pilot, WeaponKind::MiningLaser);
    // Armed alike, or the pilot would rather not take it on.
    let enemy = spawn_test_ship(&mut app, Vec2::new(5.0, 18.0));
    fit_weapon(&mut app, enemy, WeaponKind::MiningLaser);
    let config = app.world().resource::<AiConfig>().clone();
    let mut held = 0;
    let mut longest = 0;
    for _ in 0..64 * 3 {
        app.update();
        let fire = app.world().get::<ShipInput>(pilot).unwrap().fire;
        held = if fire { held + 1 } else { 0 };
        longest = longest.max(held);
    }
    assert_eq!(
        app.world().get::<Weapons>(pilot).unwrap().fitted(),
        WeaponKind::MiningLaser
    );
    assert!(
        longest > 2 * config.burst_ticks,
        "the laser held for {longest} ticks in a row, no longer than a burst"
    );
}

/// With the mining laser, too, an AI opens fire only after its reaction time, though its turret
/// is on the enemy before.
#[test]
fn ai_reacts_before_it_burns_an_enemy_with_the_laser() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<AiConfig>().aim_error = 0.0;
    let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, pilot, WeaponKind::MiningLaser);
    let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 12.0));
    fit_weapon(&mut app, enemy, WeaponKind::MiningLaser);
    run_until(&mut app, 32, |app| {
        matches!(ai_goal(app, pilot), AiGoal::Engage { .. })
    });
    let AiGoal::Engage { fire_from_tick, .. } = ai_goal(&app, pilot) else {
        panic!("{:?}", ai_goal(&app, pilot))
    };
    let fires = |app: &mut App| app.world().get::<ShipInput>(pilot).unwrap().fire;
    run_until(&mut app, 64 * 3, fires);
    assert!(fires(&mut app), "it does open fire");
    assert!(
        tick(&app) >= fire_from_tick,
        "fires at tick {}, before {fire_from_tick}",
        tick(&app)
    );
}

/// An AI fights with the best weapon it carries.
#[test]
fn ai_swaps_to_its_best_weapon_to_fight() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, ai, WeaponKind::MiningLaser);
    let config = app.world().resource::<HoldConfig>().clone();
    app.update();
    assert!(
        app.world_mut()
            .get_mut::<Hold>(ai)
            .unwrap()
            .add(Thing::Weapon(WeaponKind::Cannon), &config)
    );
    let fitted = |app: &App| app.world().get::<Weapons>(ai).unwrap().fitted();
    spawn_test_ship(&mut app, Vec2::new(5.0, 18.0));
    run_until(&mut app, 64, |app| fitted(app) == WeaponKind::Cannon);
    assert_eq!(fitted(&app), WeaponKind::Cannon, "the cannon to fight");
}

#[test]
fn ai_ignores_enemies_it_cannot_see() {
    let (mut app, observer, target) = visibility_scene();
    // Replace the observer with an AI pilot at the same spot.
    let ai_position = pos(&app, observer);
    app.world_mut().despawn(observer);
    let ai = spawn_test_ai(&mut app, ai_position);
    for _ in 0..40 {
        app.update();
        let goal = app.world().get::<AiPilot>(ai).unwrap().goal;
        assert!(
            !matches!(goal, AiGoal::Engage { enemy, .. } if enemy == target),
            "target is in shadow"
        );
    }
}

#[test]
fn ai_searches_where_it_lost_an_enemy_and_finds_it() {
    let (mut app, observer, target) = visibility_scene();
    app.world_mut().despawn(observer);
    // 18 m from the shadow: too far to see a ship in it.
    let ai = spawn_test_ai(&mut app, Vec2::new(4.0, 18.0));
    let goal = |app: &mut App| app.world().get::<AiPilot>(ai).unwrap().goal;
    teleport(&mut app, target, Vec2::new(4.0, -8.0));
    run_until(
        &mut app,
        64,
        |app| matches!(goal(app), AiGoal::Engage { enemy, .. } if enemy == target),
    );
    assert!(
        matches!(goal(&mut app), AiGoal::Engage { .. }),
        "lit enemy in range: {:?}",
        goal(&mut app)
    );

    // Into the rock's shadow.
    teleport(&mut app, target, Vec2::new(4.0, 0.0));
    run_until(&mut app, 32, |app| {
        !matches!(goal(app), AiGoal::Engage { .. })
    });
    let AiGoal::Search { point, .. } = goal(&mut app) else {
        panic!("should search: {:?}", goal(&mut app))
    };
    assert!(
        point.distance(Vec2::new(4.0, 0.0)) < 1.0,
        "searches where it lost the enemy: {point}"
    );

    // Its headlight finds the enemy in the shadow.
    run_until(
        &mut app,
        64 * 4,
        |app| matches!(goal(app), AiGoal::Engage { enemy, .. } if enemy == target),
    );
    assert!(
        matches!(goal(&mut app), AiGoal::Engage { .. }),
        "should find it again: {:?}",
        goal(&mut app)
    );
}

/// Star towards +X: with a rock's long shadow beside its way, a pilot flies through it, though
/// that is a little longer. One that doesn't mind the light flies straight on.
#[test]
fn ai_takes_the_dark_way_when_it_is_hardly_longer() {
    use avian2d::prelude::SpatialQueryFilter;
    use bevy::ecs::system::RunSystemOnce;
    use kyper_sim::concealment::Surroundings;
    let ticks_in_shadow = |light_cost: f32| {
        let mut app = empty_app();
        app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
        app.world_mut().resource_mut::<AiConfig>().light_cost = light_cost;
        // Low enough that the rock's shadow lies all along the way, some metres beside it.
        app.world_mut().resource_mut::<LightConfig>().star_elevation = 0.04;
        spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.0), 8.0);
        let ai = spawn_test_ai(&mut app, Vec2::new(-12.0, 0.0));
        app.world_mut().get_mut::<AiPilot>(ai).unwrap().goal = AiGoal::Wander {
            point: Vec2::new(-70.0, 0.0),
        };
        let mut in_shadow = 0;
        for _ in 0..64 * 8 {
            app.update();
            let here = pos(&app, ai);
            let light = app
                .world_mut()
                .run_system_once(move |surroundings: Surroundings| {
                    surroundings.light_at(here, &SpatialQueryFilter::default())
                })
                .unwrap();
            if light < 0.5 {
                in_shadow += 1;
            }
        }
        assert!(pos(&app, ai).x < -40.0, "gets on: {}", pos(&app, ai));
        in_shadow
    };
    // Right behind the rock, at the start.
    let straight_on = ticks_in_shadow(0.0);
    assert!(straight_on < 16, "{straight_on} ticks in the shadow");
    let in_shadow = ticks_in_shadow(AiConfig::default().light_cost);
    assert!(in_shadow > 64, "{in_shadow} ticks in the shadow");
}

/// Lets the shadows fall before a pilot spawned next looks around.
fn settle(app: &mut App) {
    app.update();
    app.update();
}

/// An AI pilot that waits until it sees before it makes up its mind.
fn spawn_waiting_ai(app: &mut App, position: Vec2) -> Entity {
    let pilot = spawn_test_ai(app, position);
    let tick = app.world().resource::<SimTick>().0;
    app.world_mut()
        .get_mut::<AiPilot>(pilot)
        .unwrap()
        .next_think_tick = tick + 4;
    pilot
}

/// Star towards +X: a pilot in the shadow of the rock at (10, 0), and a rival in the light
/// that comes its way.
fn ambush_scene() -> (App, Entity, Entity) {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    app.world_mut().resource_mut::<AiConfig>().aim_error = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    settle(&mut app);
    let pilot = spawn_waiting_ai(&mut app, Vec2::new(3.0, 0.0));
    let rival = spawn_test_ship(&mut app, Vec2::new(3.0, 27.0));
    (app, pilot, rival)
}

/// A pilot in the dark waits, quiet and without lights, for a rival that can't see it, and
/// opens fire as soon as it is close enough, before the rival knows of it.
#[test]
fn ai_ambushes_a_rival_that_cannot_see_it() {
    use avian2d::prelude::LinearVelocity;
    let (mut app, pilot, rival) = ambush_scene();
    let goal = |app: &App| app.world().get::<AiPilot>(pilot).unwrap().goal;
    for _ in 0..64 * 2 {
        app.update();
        let input = app.world().get::<ShipInput>(pilot).unwrap();
        assert!(!input.fire && !input.lights, "dark and quiet: {input:?}");
        assert!(!sees(&app, rival, pilot), "unseen");
    }
    assert!(
        matches!(goal(&app), AiGoal::Ambush { prey, .. } if prey == rival),
        "{:?}",
        goal(&app)
    );

    app.world_mut().get_mut::<LinearVelocity>(rival).unwrap().0 = Vec2::new(0.0, -8.0);
    let mut seen_before_firing = false;
    run_until(&mut app, 64 * 3, |app| {
        let fires = app.world().get::<ShipInput>(pilot).unwrap().fire;
        seen_before_firing |= !fires && sees(app, rival, pilot);
        fires
    });
    assert!(
        app.world().get::<ShipInput>(pilot).unwrap().fire && !seen_before_firing,
        "fires first: {:?}, seen before: {seen_before_firing}, rival at {}",
        goal(&app),
        pos(&app, rival)
    );
}

/// A pilot in a long shadow closes in on a weaker rival that has its lights on at the other end,
/// and fires before the rival sees it.
#[test]
fn ai_closes_in_on_a_rival_through_the_dark() {
    on_several_seeds(|seed| {
        let mut app = empty_app();
        app.insert_resource(SimRng::from_seed(seed));
        app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
        app.world_mut().resource_mut::<LightConfig>().star_elevation = 0.04;
        app.world_mut().resource_mut::<AiConfig>().aim_error = 0.0;
        spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.0), 8.0);
        settle(&mut app);
        let rival = spawn_test_ship(&mut app, Vec2::new(-12.0, 7.0));
        app.world_mut().entity_mut(rival).insert(ShipInput {
            aim: Vec2::X,
            lights: true,
            ..default()
        });
        // An even fight isn't worth going out of its way for.
        app.world_mut().get_mut::<Shield>(rival).unwrap().charge = 30.0;
        let pilot = spawn_waiting_ai(&mut app, Vec2::new(-46.0, 7.0));
        let mut closed_in = false;
        let mut seen_before_firing = false;
        run_until(&mut app, 64 * 10, |app| {
            closed_in |= matches!(
                app.world().get::<AiPilot>(pilot).unwrap().goal,
                AiGoal::Ambush {
                    approach: AmbushApproach::CloseIn,
                    ..
                }
            );
            let fires = app.world().get::<ShipInput>(pilot).unwrap().fire;
            seen_before_firing |= !fires && sees(app, rival, pilot);
            fires
        });
        assert!(closed_in && !seen_before_firing);
        assert!(app.world().get::<ShipInput>(pilot).unwrap().fire, "fires");
        let distance = pos(&app, pilot).distance(pos(&app, rival));
        assert!(distance < 20.0, "from close by: {distance} m");
    });
}

/// Of two rocks as good as each other, a pilot drills the one away from where it heard
/// somebody.
#[test]
fn ai_drills_away_from_an_enemy_it_heard() {
    for side in [1.0, -1.0] {
        let mut app = empty_app();
        app.world_mut()
            .resource_mut::<AiConfig>()
            .noise_search_ticks = 0;
        let rocks = [25.0, -25.0].map(|y| spawn_test_asteroid(&mut app, Vec2::new(0.0, y), 3.0));
        settle(&mut app);
        for rock in rocks {
            set_deposit(&mut app, rock, DepositKind::Brack);
        }
        let pilot = spawn_waiting_ai(&mut app, Vec2::ZERO);
        let stranger = app.world_mut().spawn_empty().id();
        let tick = *app.world().resource::<SimTick>();
        app.world_mut().resource_mut::<Noises>().make(
            NoiseKind::Shot,
            stranger,
            Vec2::new(0.0, side * 40.0),
            tick,
        );
        for _ in 0..64 {
            app.update();
        }
        let goal = app.world().get::<AiPilot>(pilot).unwrap().goal;
        let away = if side > 0.0 { rocks[1] } else { rocks[0] };
        assert!(
            matches!(goal, AiGoal::Mine { asteroid } if asteroid == away),
            "{goal:?}, rocks {rocks:?}, noise at y {}",
            side * 40.0
        );
    }
}

/// A ship that can't be perceived makes no difference to what a pilot does.
#[test]
fn ai_does_not_react_to_a_ship_it_cannot_perceive() {
    let flight = |with_hidden_ship: bool| {
        let mut app = empty_app();
        app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
        spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
        settle(&mut app);
        let pilot = spawn_test_ai(&mut app, Vec2::new(4.0, 22.0));
        app.world_mut().get_mut::<AiPilot>(pilot).unwrap().goal = AiGoal::Wander {
            point: Vec2::new(-60.0, 24.0),
        };
        if with_hidden_ship {
            spawn_test_ship(&mut app, Vec2::new(3.0, 0.0));
        }
        (0..64 * 4)
            .map(|_| {
                app.update();
                pos(&app, pilot)
            })
            .collect::<Vec<_>>()
    };
    assert!(flight(true) == flight(false), "flies the same way");
}

/// A pilot in the dark that would lose the fight holds still while its enemy, which can't
/// see it, is about, instead of running through the light.
#[test]
fn ai_holds_still_in_the_dark_when_hunted() {
    let (mut app, pilot, hunter) = ambush_scene();
    app.update();
    app.world_mut().get_mut::<Shield>(pilot).unwrap().charge = 0.0;
    for _ in 0..64 * 5 {
        app.update();
        assert!(!sees(&app, hunter, pilot), "unseen");
    }
    let goal = app.world().get::<AiPilot>(pilot).unwrap().goal;
    assert!(matches!(goal, AiGoal::Flee { .. }), "{goal:?}");
    let moved = pos(&app, pilot).distance(Vec2::new(3.0, 0.0));
    assert!(moved < 3.0, "{moved} m");
}

/// Star towards +X: a pilot that lost an enemy in one rock's shadow, and doesn't find it
/// there, looks behind the rocks nearby, then gives up.
#[test]
fn ai_searches_the_hiding_places_around_and_gives_up() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    for rock in [Vec2::new(10.0, 0.0), Vec2::new(14.0, -20.0)] {
        spawn_test_asteroid(&mut app, rock, 4.0);
    }
    let ai = spawn_test_ai(&mut app, Vec2::new(4.0, 18.0));
    let enemy = spawn_test_ship(&mut app, Vec2::new(4.0, -8.0));
    let goal = |app: &App| app.world().get::<AiPilot>(ai).unwrap().goal;
    run_until(&mut app, 64, |app| {
        matches!(goal(app), AiGoal::Engage { .. })
    });
    teleport(&mut app, enemy, Vec2::new(4.0, 0.0));
    run_until(&mut app, 32, |app| {
        matches!(goal(app), AiGoal::Search { .. })
    });
    // Gone for good, unseen.
    teleport(&mut app, enemy, Vec2::new(-250.0, -100.0));
    let mut places: Vec<Vec2> = Vec::new();
    let mut searched_ticks = 0;
    while let AiGoal::Search { point, .. } = goal(&app) {
        if places.last() != Some(&point) {
            places.push(point);
        }
        searched_ticks += 1;
        assert!(searched_ticks < 64 * 15, "gives up");
        app.update();
    }
    assert!(places.len() >= 2, "several places: {places:?}");
}

/// A repair kit exposes a ship, so a pilot that just heard somebody near waits with it.
#[test]
fn ai_does_not_give_itself_away_with_an_enemy_about() {
    on_several_seeds(|seed| {
        let mut app = empty_app();
        app.insert_resource(SimRng::from_seed(seed));
        app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
        app.world_mut()
            .resource_mut::<AiConfig>()
            .noise_search_ticks = 0;
        for x in [10.0, 40.0] {
            spawn_test_asteroid(&mut app, Vec2::new(x, 0.0), 4.0);
        }
        let pilot = spawn_test_ai(&mut app, Vec2::new(4.0, 0.0));
        app.world_mut().get_mut::<AiPilot>(pilot).unwrap().goal = AiGoal::Wander {
            point: Vec2::new(-60.0, 0.0),
        };
        let shooter = spawn_test_ship(&mut app, Vec2::new(-24.0, 0.0));
        app.world_mut().entity_mut(shooter).insert(ShipInput {
            aim: Vec2::NEG_X,
            fire: true,
            ..default()
        });
        app.update();
        app.world_mut()
            .entity_mut(shooter)
            .insert(ShipInput::default());
        // Until it has thought about what it heard.
        for _ in 0..20 {
            app.update();
        }
        give_items(&mut app, pilot, ItemKind::RepairKit, 1);
        let max = app.world().get::<Health>(pilot).unwrap().max;
        app.world_mut().get_mut::<Health>(pilot).unwrap().current = max * 0.6;
        // Gone, but the pilot can't know.
        teleport(&mut app, shooter, Vec2::new(-250.0, -100.0));
        let kits = |app: &App| item_count(app, pilot, ItemKind::RepairKit);
        let suspicion_ticks = app.world().resource::<AiConfig>().suspicion_ticks;
        for _ in 0..64 {
            app.update();
        }
        assert_eq!(kits(&app), 1, "keeps it while somebody may be watching");
        run_until(&mut app, suspicion_ticks + 64 * 3, |app| kits(app) == 0);
        assert_eq!(kits(&app), 0, "uses it after a while");
    });
}

/// Star towards +X: a rock at (10, 0) shades a ship at (4, 0) and hides it from an AI pilot
/// on the far side. A single shot from the shadow gives the ship away to the pilot's ears,
/// not its eyes: it searches where it heard the shot.
#[test]
fn ai_investigates_a_shot_fired_from_a_shadow() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    let shooter = spawn_test_ship(&mut app, Vec2::new(4.0, 0.0));
    let ai = spawn_test_ai(&mut app, Vec2::new(24.0, 0.0));
    let goal = |app: &mut App| app.world().get::<AiPilot>(ai).unwrap().goal;
    for _ in 0..32 {
        app.update();
    }
    assert!(
        !matches!(goal(&mut app), AiGoal::Search { .. }),
        "a quiet ship isn't heard: {:?}",
        goal(&mut app)
    );

    // One shot, away from the pilot.
    app.world_mut().entity_mut(shooter).insert(ShipInput {
        aim: Vec2::NEG_X,
        fire: true,
        ..default()
    });
    app.update();
    app.world_mut().entity_mut(shooter).insert(ShipInput {
        aim: Vec2::NEG_X,
        ..default()
    });
    run_until(&mut app, 32, |app| {
        matches!(goal(app), AiGoal::Search { .. })
    });
    let AiGoal::Search { point, .. } = goal(&mut app) else {
        panic!("should search: {:?}", goal(&mut app))
    };
    assert!(
        point.distance(pos(&app, shooter)) < 2.5,
        "searches where it heard the shot: {point}"
    );
    assert!(
        !sees(&app, ai, shooter),
        "the shot is heard, the ship not seen"
    );
}

/// A pilot with room in a canister on its mount stashes its hold there, rather than going
/// for a loose one.
#[test]
fn ai_stashes_in_a_mounted_canister_first() {
    let mut app = small_arena_app();
    let ai = spawn_test_ai(&mut app, Vec2::new(10.0, 0.0));
    spawn_test_transport_in(
        &mut app,
        ai,
        Vec2::new(-20.0, 0.0),
        TransportState::Aborted {
            retry_tick: u64::MAX,
        },
    );
    let loose = spawn_loose_canister(&mut app, Vec2::new(10.0, -12.0), 0);
    app.update();
    mount_canister(&mut app, ai, 0, 0);
    let heavy = heavy_load(&app, ai);
    app.world_mut()
        .get_mut::<Hold>(ai)
        .unwrap()
        .set_substances(brack(heavy));
    let fill_ticks = app.world().resource::<CanisterConfig>().fill_ticks;
    for _ in 0..64 + fill_ticks * 20 {
        app.update();
    }
    let units = mounts(&app, ai).get(0).unwrap().substances.units();
    assert!(units >= 10, "{units} units on the mount");
    assert_eq!(
        app.world()
            .get::<Canister>(loose)
            .unwrap()
            .substances
            .units(),
        0
    );
}

/// With a heavy hold and no transport to be had (the beacon cooling down), a pilot empties
/// its hold into a loose canister, which it reels onto a mount.
#[test]
fn ai_stashes_a_heavy_hold_in_a_canister_and_mounts_it_while_it_cannot_call() {
    let mut app = small_arena_app();
    let ai = spawn_test_ai(&mut app, Vec2::new(10.0, 0.0));
    spawn_test_transport_in(
        &mut app,
        ai,
        Vec2::new(-20.0, 0.0),
        TransportState::Aborted {
            retry_tick: u64::MAX,
        },
    );
    let canister = spawn_loose_canister(&mut app, Vec2::new(10.0, -12.0), 0);
    app.update();
    let heavy = heavy_load(&app, ai);
    app.world_mut()
        .get_mut::<Hold>(ai)
        .unwrap()
        .set_substances(brack(heavy));
    let capacity = app.world().resource::<CanisterConfig>().capacity;
    run_until(&mut app, 64 * 20, |app| {
        app.world().get::<Hold>(ai).unwrap().substances().units() == heavy - capacity
    });
    assert!(
        app.world().get_entity(canister).is_err(),
        "reeled onto a mount"
    );
    let on: Vec<u32> = mounts(&app, ai)
        .mounted()
        .map(|(_, canister)| canister.substances.units())
        .collect();
    assert_eq!(on, [capacity], "filled to the brim");
    assert_eq!(
        app.world().get::<Hold>(ai).unwrap().substances().units(),
        heavy - capacity
    );
}

/// A pilot doesn't stash its hold in a canister that a rock hides from it.
#[test]
fn ai_does_not_stash_in_a_canister_it_cannot_see() {
    for hidden in [false, true] {
        let mut app = small_arena_app();
        let ai = spawn_test_ai(&mut app, Vec2::new(10.0, 0.0));
        spawn_test_transport_in(
            &mut app,
            ai,
            Vec2::new(-20.0, 0.0),
            TransportState::Aborted {
                retry_tick: u64::MAX,
            },
        );
        if hidden {
            spawn_test_asteroid(&mut app, Vec2::new(10.0, -12.0), 5.0);
        }
        let canister = spawn_loose_canister(&mut app, Vec2::new(10.0, -24.0), 0);
        app.update();
        let heavy = heavy_load(&app, ai);
        app.world_mut()
            .get_mut::<Hold>(ai)
            .unwrap()
            .set_substances(brack(heavy));
        run_ticks(&mut app, 20);
        assert_eq!(sees(&app, ai, canister), !hidden);
        assert_eq!(
            matches!(ai_goal(&app, ai), AiGoal::Stash { .. }),
            !hidden,
            "hidden: {hidden}, {:?}",
            ai_goal(&app, ai)
        );
    }
}

/// A rival's loaded transport at the arena centre is near enough to shoot down before it
/// gets out: a pilot raids it, and once it is down, collects the spill.
#[test]
fn ai_raids_a_rival_transport_and_collects_the_spill() {
    let mut app = empty_app();
    let rival = spawn_test_ship(&mut app, Vec2::new(150.0, -150.0));
    let transport = spawn_test_transport(&mut app, rival, Vec2::ZERO);
    stow(&mut app, transport, 20);
    let ai = spawn_test_ai(&mut app, Vec2::new(0.0, -20.0));
    // The mining laser is too weak on a shield to bring a transport down in time.
    fit_weapon(&mut app, ai, WeaponKind::Cannon);
    let goal = |app: &App| app.world().get::<AiPilot>(ai).unwrap().goal;
    run_until(&mut app, 32, |app| goal(app) == AiGoal::Raid { transport });
    assert_eq!(goal(&app), AiGoal::Raid { transport });

    run_until(&mut app, 64 * 40, |app| {
        app.world().get_entity(transport).is_err()
    });
    assert!(app.world().get_entity(transport).is_err(), "shot down");
    assert_eq!(
        app.world()
            .get::<Haul>(rival)
            .unwrap()
            .extracted
            .substances
            .units(),
        0,
        "before it got out"
    );
    run_until(&mut app, 64 * 20, |app| {
        app.world().get::<Hold>(ai).unwrap().substances().units() >= 10
    });
    assert!(
        app.world().get::<Hold>(ai).unwrap().substances().units() >= 10,
        "collects the spill, goal: {:?}",
        goal(&app)
    );
}

/// A loaded rival transport near the edge is gone before a pilot could shoot it down, so the
/// pilot leaves it be.
#[test]
fn ai_leaves_a_transport_it_cannot_shoot_down_in_time() {
    let mut app = empty_app();
    let rival = spawn_test_ship(&mut app, Vec2::new(-150.0, -150.0));
    let state = TransportState::Hauling {
        course: kyper_sim::transport::Course::Holding,
    };
    let transport = spawn_test_transport_in(&mut app, rival, Vec2::new(0.0, 150.0), state);
    stow(&mut app, transport, 20);
    let ai = spawn_test_ai(&mut app, Vec2::new(0.0, 130.0));
    for _ in 0..64 {
        app.update();
        let goal = app.world().get::<AiPilot>(ai).unwrap().goal;
        assert_ne!(goal, AiGoal::Raid { transport });
    }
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

#[test]
fn ai_calls_a_transport_and_docks() {
    let mut app = small_arena_app();
    // Out of the zone (0 to 50 m on both axes): it flies there first.
    spawn_test_zone(&mut app, Vec2::new(10.0, 10.0));
    let ai = spawn_test_ai(&mut app, Vec2::new(-5.0, 10.0));
    app.update();
    let heavy = heavy_load(&app, ai);
    app.world_mut()
        .get_mut::<Hold>(ai)
        .unwrap()
        .set_substances(brack(heavy));
    let mut docking_ticks = 0;
    run_until(&mut app, 64 * 40, |app| {
        docking_ticks += transports(app)
            .iter()
            .filter(|(_, transport)| match transport.state {
                TransportState::Waiting { .. }
                | TransportState::Docking { .. }
                | TransportState::Berthing { .. } => true,
                TransportState::WarpingIn { .. }
                | TransportState::Aborted { .. }
                | TransportState::Departing { .. }
                | TransportState::Hauling { .. }
                | TransportState::LeavingEmpty { .. } => false,
            })
            .count();
        matches!(
            app.world().get::<ShipInactive>(ai),
            Some(ShipInactive::Extracted { .. })
        )
    });
    assert!(matches!(
        app.world().get::<ShipInactive>(ai),
        Some(ShipInactive::Extracted { banked, .. }) if banked.units() == heavy
    ));
    let took = docking_ticks as f32 / 64.0;
    let reckoned = app.world().resource::<AiConfig>().docking_secs;
    assert!(
        (reckoned - 3.0..reckoned + 1.0).contains(&took),
        "docking took {took} s, it reckons {reckoned} s"
    );
}

/// With a full hold, an AI heads for the nearest zone, unless a rival's transport has been
/// called there: then the far one.
#[test]
fn ai_calls_from_the_nearest_zone_without_rivals() {
    let mut app = empty_app();
    let near = spawn_test_zone(&mut app, Vec2::new(50.0, 0.0));
    let far = spawn_test_zone(&mut app, Vec2::new(-90.0, 0.0));
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    app.update();
    let heavy = heavy_load(&app, ai);
    app.world_mut()
        .get_mut::<Hold>(ai)
        .unwrap()
        .set_substances(brack(heavy));
    let goal = |app: &mut App| {
        run_ticks(app, 64);
        app.world().get::<AiPilot>(ai).unwrap().goal
    };
    assert_eq!(goal(&mut app), AiGoal::CallTransport { zone: near });
    assert!(pos(&app, ai).x > 1.0, "it flies towards the zone");

    let rival = spawn_test_ship(&mut app, Vec2::new(100.0, 100.0));
    spawn_test_transport(&mut app, rival, Vec2::new(50.0, 5.0));
    assert_eq!(goal(&mut app), AiGoal::CallTransport { zone: far });
}

#[test]
fn ai_gets_on_with_other_things_after_a_blocked_lane_and_calls_again() {
    use kyper_sim::transport::transport_bundle;
    let mut app = small_arena_app();
    spawn_test_zone(&mut app, Vec2::new(10.0, 10.0));
    let ai = spawn_test_ai(&mut app, Vec2::new(10.0, 10.0));
    app.update();
    let heavy = heavy_load(&app, ai);
    app.world_mut()
        .get_mut::<Hold>(ai)
        .unwrap()
        .set_substances(brack(heavy));
    let config = app.world().resource::<TransportConfig>().clone();
    let retry_tick = tick(&app) + config.abort_cooldown_ticks as u64;
    let state = TransportState::Aborted { retry_tick };
    let aborted = app
        .world_mut()
        .spawn(transport_bundle(
            &config,
            ai,
            Vec2::new(10.0, 10.0),
            Vec2::Y,
            state,
        ))
        .id();

    run_ticks(&mut app, config.abort_cooldown_ticks - 1);
    let goal = app.world().get::<AiPilot>(ai).unwrap().goal;
    assert!(
        !matches!(goal, AiGoal::CallTransport { .. } | AiGoal::Evacuate { .. }),
        "no point in holding the beacon during the cooldown: {goal:?}"
    );
    run_until(&mut app, config.beacon_hold_ticks * 4, |app| {
        transports(app).iter().any(|(entity, transport)| {
            *entity != aborted && matches!(transport.state, TransportState::WarpingIn { .. })
        })
    });
    assert!(app.world().get_entity(aborted).is_err());
    assert!(
        matches!(
            transports(&mut app)[0].1.state,
            TransportState::WarpingIn { .. }
        ),
        "it calls again"
    );
}

/// Sets the match to end `secs` from now.
fn end_match_in(app: &mut App, secs: u64) {
    end_match_in_ticks(app, secs * 64);
}

/// Sets the match's length so that its time is up `ticks` from now.
fn end_match_in_ticks(app: &mut App, ticks: u64) {
    let end_tick = tick(app) + ticks;
    let mut running = app.world_mut().resource_mut::<RunningMatch>();
    running.length_ticks = end_tick - running.start_tick;
}

fn load_substances(app: &mut App, ship: Entity, units: u32) {
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(units));
}

/// A pilot whose hold is half full, less than it would leave with otherwise, works on while
/// there is time, then gets out before the match ends.
#[test]
fn ai_leaves_with_a_half_full_hold_before_time_out() {
    let mut app = empty_app();
    shrink_arena(&mut app, 4);
    spawn_test_zone(&mut app, Vec2::new(70.0, 0.0));
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 3.0);
    app.update();
    set_deposit(&mut app, rock, DepositKind::Brack);
    let half = substance_capacity(&app, ai) / 2;
    load_substances(&mut app, ai, half);
    end_match_in(&mut app, 50);

    run_ticks(&mut app, 32);
    assert_eq!(ai_goal(&app, ai), AiGoal::Mine { asteroid: rock });
    let extracted = |app: &App| {
        matches!(
            app.world().get::<ShipInactive>(ai),
            Some(ShipInactive::Extracted { banked, .. }) if banked.units() >= half
        )
    };
    run_until(&mut app, 64 * 64, |app| extracted(app));
    assert!(extracted(&app), "goal: {:?}", ai_goal(&app, ai));
}

/// Of two rocks as far off, a pilot drills the one that yields more to it: the richer one, or
/// the one without rigs in sight that share it.
#[test]
fn ai_drills_the_rock_that_yields_more() {
    // Towards the pilot, so it sees them all.
    let near_side = [-0.9, 0.0, 0.9].map(|angle| Rot2::radians(angle) * Vec2::NEG_Y);
    for rigs_on_first in [&[][..], &near_side] {
        let mut app = empty_app();
        // Too far off to hear the rigs, or it would go and look.
        let first = spawn_test_asteroid(&mut app, Vec2::new(0.0, 70.0), 4.0);
        let second = spawn_test_asteroid(&mut app, Vec2::new(0.0, -70.0), 4.0);
        app.update();
        set_deposit_feeding(&mut app, first, DepositKind::Brack, 1.0);
        set_deposit_feeding(&mut app, second, DepositKind::Brack, 0.7);
        for &direction in rigs_on_first {
            spawn_rivals_rig(&mut app, first, direction);
        }
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        // One that leaves the rigs alone.
        temper(&mut app, ai, Temperament::Miner);
        run_ticks(&mut app, 32);
        let expected = if rigs_on_first.is_empty() {
            first
        } else {
            second
        };
        assert_eq!(ai_goal(&app, ai), AiGoal::Mine { asteroid: expected });
    }
}

/// With its engine shot off, a pilot takes what it has home while its jets still get it there,
/// instead of filling its hold.
#[test]
fn ai_goes_home_crippled() {
    let mut app = empty_app();
    shrink_arena(&mut app, 4);
    spawn_test_zone(&mut app, Vec2::new(60.0, 0.0));
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 3.0);
    app.update();
    set_deposit(&mut app, rock, DepositKind::Brack);
    let some = substance_capacity(&app, ai) / 5;
    load_substances(&mut app, ai, some);
    run_ticks(&mut app, 32);
    assert_eq!(ai_goal(&app, ai), AiGoal::Mine { asteroid: rock });

    damage_parts(&mut app, ai, 1.0, is_engine);
    run_ticks(&mut app, 32);
    assert!(
        matches!(ai_goal(&app, ai), AiGoal::CallTransport { .. }),
        "goal: {:?}",
        ai_goal(&app, ai)
    );
    let extracted = |app: &App| {
        matches!(
            app.world().get::<ShipInactive>(ai),
            Some(ShipInactive::Extracted { .. })
        )
    };
    run_until(&mut app, 64 * 90, |app| extracted(app));
    assert!(extracted(&app), "goal: {:?}", ai_goal(&app, ai));
}

/// Shortly before the Lockdown, a pilot with cargo worth it leaves; one with next to nothing
/// goes on drilling.
#[test]
fn ai_leaves_before_the_lockdown_unless_its_hold_is_nearly_empty() {
    for (units, leaves) in [(70, true), (5, false)] {
        let mut app = empty_app();
        spawn_test_zone(&mut app, Vec2::new(150.0, 0.0));
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 3.0);
        app.update();
        set_deposit(&mut app, rock, DepositKind::Brack);
        load_substances(&mut app, ai, units);
        // 20 s before the Lockdown, with minutes left after it.
        let now = tick(&app);
        let length_ticks = 64 * 200;
        app.world_mut().resource_mut::<GuardConfig>().lockdown_from =
            (64 * 20) as f32 / length_ticks as f32;
        let mut running = app.world_mut().resource_mut::<RunningMatch>();
        running.guards = GuardSchedule::Clock;
        running.start_tick = now;
        running.length_ticks = length_ticks;
        run_ticks(&mut app, 32);
        let goal = ai_goal(&app, ai);
        assert_eq!(
            matches!(goal, AiGoal::CallTransport { .. }),
            leaves,
            "{units} units: {goal:?}"
        );
    }
}

/// The goal of a pilot at the origin between a wreck to one side and a rock with `kind` to
/// the other, so far away.
fn wreck_or_rock(seed: u64, wreck: f32, kind: DepositKind, rock: f32) -> (AiGoal, Entity, Entity) {
    let mut app = empty_app();
    app.insert_resource(SimRng::from_seed(seed));
    let wreck = spawn_test_derelict(
        &mut app,
        DerelictKind::Wreck,
        Vec2::new(-wreck, 0.0),
        kyper_sim::salvage::Loot::Nothing,
    );
    let rock = spawn_test_asteroid(&mut app, Vec2::new(rock, 0.0), 3.0);
    app.update();
    // Before the pilot first thinks, or it sets out for the wreck and sticks to that.
    set_deposit(&mut app, rock, kind);
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    run_ticks(&mut app, 32);
    (ai_goal(&app, ai), wreck, rock)
}

/// A pilot goes for what pays best for the time it takes. It doesn't know the wreck is
/// empty.
#[test]
fn ai_weighs_a_wreck_against_a_rock() {
    on_several_seeds(|seed| {
        let (goal, wreck, _) = wreck_or_rock(seed, 20.0, DepositKind::Brack, 80.0);
        assert_eq!(goal, AiGoal::Salvage { body: wreck }, "a far, poor rock");
    });
}

/// A few loose substances far off pay less than a rock to drill, a pile of them more.
#[test]
fn ai_weighs_loose_substances_against_a_rock() {
    for (units, collects) in [(2, false), (30, true)] {
        let mut app = empty_app();
        let kind = DepositKind::Brack;
        let loose = Pickup::Substances {
            kind: kind.substance(),
            units,
        };
        let pickup = spawn_test_pickup(&mut app, Vec2::new(-35.0, 0.0), loose);
        let rock = spawn_test_asteroid(&mut app, Vec2::new(15.0, 0.0), 3.0);
        app.update();
        set_deposit(&mut app, rock, kind);
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        run_ticks(&mut app, 32);
        let expected = if collects {
            AiGoal::Collect { pickup }
        } else {
            AiGoal::Mine { asteroid: rock }
        };
        assert_eq!(ai_goal(&app, ai), expected, "{units} loose units");
    }
}

/// A pilot leaves loot next to an enemy it remembers, and takes the same loot otherwise.
#[test]
fn ai_skips_loot_next_to_a_known_enemy() {
    use kyper_sim::light::Contact;
    for enemy_known in [false, true] {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        let loot = Vec2::new(35.0, 0.0);
        let pickup = spawn_test_pickup(&mut app, loot, Pickup::Item(ItemKind::RepairKit));
        // Out of sight by now; the pilot goes by where it last saw it.
        let enemy = spawn_test_ship(&mut app, Vec2::new(-150.0, -150.0));
        app.update();
        load_substances(&mut app, ai, 30);
        if enemy_known {
            let contact = Contact {
                ship: enemy,
                position: loot + Vec2::X * 8.0,
                velocity: Vec2::ZERO,
                tick: tick(&app),
                kind: ContactKind::LostSight,
            };
            app.world_mut()
                .get_mut::<Sight>(ai)
                .unwrap()
                .remember(contact);
        }
        run_ticks(&mut app, 32);
        assert_eq!(
            ai_goal(&app, ai) == AiGoal::Collect { pickup },
            !enemy_known,
            "enemy known: {enemy_known}, goal: {:?}",
            ai_goal(&app, ai)
        );
    }
}

/// Between two equally good rocks, a pilot picks one and stays with it.
#[test]
fn ai_does_not_dither_between_equal_goals() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let rocks = [-25.0, 25.0].map(|x| spawn_test_asteroid(&mut app, Vec2::new(x, 0.0), 3.0));
    app.update();
    for rock in rocks {
        set_deposit(&mut app, rock, DepositKind::Brack);
    }
    run_ticks(&mut app, 32);
    let chosen = ai_goal(&app, ai);
    assert!(matches!(chosen, AiGoal::Mine { .. }), "{chosen:?}");
    for _ in 0..64 * 12 {
        app.update();
        assert_eq!(ai_goal(&app, ai), chosen);
    }
}

/// Full field, AI only, three simulated minutes. Run with `--ignored --nocapture` to see
/// what the AI got up to and how long a tick takes; `KYPER_SEED=<n>` plays another world.
#[test]
#[ignore]
fn soak_ai_match() {
    soak(GuardSchedule::Clock);
}

/// The same soak without the Guards, to compare.
#[test]
#[ignore]
fn soak_ai_match_without_guards() {
    soak(GuardSchedule::Absent);
}

/// 4 AI ships for the 3 simulated minutes of a match just longer than that, so the
/// Guards' alert runs its whole course; prints what they did.
fn soak(guards: GuardSchedule) {
    let seed = std::env::var("KYPER_SEED")
        .ok()
        .and_then(|seed| seed.parse().ok())
        .unwrap_or(0x6b_7970_6572);
    let mut app = match_app(MatchSettings {
        ai_count: 4,
        duration: Duration::from_secs(181),
        seed: Some(seed),
        ..default()
    });
    app.world_mut().resource_mut::<GuardConfig>().schedule = guards;
    let started = std::time::Instant::now();
    let ticks = 64 * 180;
    let mut played = 0;
    let mut goals: std::collections::HashMap<&'static str, u32> = Default::default();
    let mut guards_in = std::collections::HashSet::new();
    let mut guards_lost = std::collections::HashSet::new();
    let mut probes_dropped = std::collections::HashSet::new();
    // Ticks a ship was known to the Guards, by how they last learned of it.
    let mut intel: std::collections::HashMap<&'static str, u32> = Default::default();
    let mut scouts = std::collections::HashMap::new();
    let mut scouts_in = 0;
    let mut scouts_lost = 0;
    let mut signals_done = 0;
    let mut signals_stopped = 0;
    for _ in 0..ticks {
        app.update();
        if match_state(&app) != MatchState::Running {
            break;
        }
        played += 1;
        // Only ships still in play: a destroyed or extracted pilot keeps its last goal.
        let mut q = app
            .world_mut()
            .query_filtered::<&AiPilot, Without<ShipInactive>>();
        for pilot in q.iter(app.world()) {
            *goals.entry(goal_name(pilot.goal)).or_default() += 1;
        }
        let mut q = app
            .world_mut()
            .query_filtered::<(Entity, Has<ShipInactive>), With<GuardShip>>();
        for (guard, wrecked) in q.iter(app.world()) {
            guards_in.insert(guard);
            if wrecked {
                guards_lost.insert(guard);
            }
        }
        let mut q = app.world_mut().query_filtered::<Entity, With<GuardProbe>>();
        probes_dropped.extend(q.iter(app.world()));
        for contact in app.world().resource::<GuardIntel>().contacts() {
            let source = match contact.source {
                IntelSource::Sighted { .. } => "sighted",
                IntelSource::Heard { .. } => "heard",
                IntelSource::Probed { .. } => "probed",
                IntelSource::Scouted { .. } => "scouted",
            };
            *intel.entry(source).or_default() += 1;
        }
        // Each scout's state last tick: one gone is shot down (they only leave that way),
        // one that went from signalling to shadowing finished its signal.
        let mut q = app.world_mut().query::<(Entity, &GuardScout)>();
        let now: std::collections::HashMap<Entity, GuardScout> =
            q.iter(app.world()).map(|(e, scout)| (e, *scout)).collect();
        for (scout, before) in &scouts {
            match (before, now.get(scout)) {
                (_, None) => scouts_lost += 1,
                (GuardScout::Signalling { .. }, Some(GuardScout::Shadowing { .. })) => {
                    signals_done += 1
                }
                _ => {}
            }
            if matches!(before, GuardScout::Signalling { .. })
                && !matches!(
                    now.get(scout),
                    Some(GuardScout::Signalling { .. } | GuardScout::Shadowing { .. })
                )
            {
                signals_stopped += 1;
            }
        }
        scouts_in += now.keys().filter(|e| !scouts.contains_key(e)).count();
        scouts = now;
    }
    let elapsed = started.elapsed();
    println!(
        "{played} ticks in {elapsed:?} ({:?}/tick)",
        elapsed / played.max(1)
    );
    println!("goal ticks: {goals:?}");
    println!(
        "guards: {} came in, {} destroyed",
        guards_in.len(),
        guards_lost.len()
    );
    println!(
        "guard probes: {} dropped, {} left; intel ticks: {intel:?}",
        probes_dropped.len(),
        guard_probes(&mut app).len()
    );
    println!(
        "scouts: {scouts_in} came in, {scouts_lost} shot down; \
         {signals_done} signals finished, {signals_stopped} stopped"
    );
    // Ended early (every AI ship out): what it left.
    if let Some(results) = app.world().get_resource::<MatchResults>() {
        for ship in &results.ships {
            println!(
                "{} banked {} {:?}",
                ship.name,
                ship.haul.extracted.substances.units(),
                ship.fate
            );
        }
    }
    let mut q = app
        .world_mut()
        .query_filtered::<(&Hold, &Haul, &Health, Option<&ShipInactive>), With<AiPilot>>();
    let mut banked = 0;
    for (hold, haul, health, inactive) in q.iter(app.world()) {
        banked += haul.extracted.substances.units();
        let gear = hold.gear();
        println!(
            "substances {} banked {} health {:.0} inactive {:?} items {} spare weapons {:?}",
            hold.substances().units(),
            haul.extracted.substances.units(),
            health.current,
            inactive,
            gear.items.len(),
            gear.weapons
        );
    }
    println!("banked in all: {banked}");
    println!("loose substances: {}", loose_units(&mut app));
    let loose_gear = app
        .world_mut()
        .query::<&Pickup>()
        .iter(app.world())
        .filter(|pickup| !matches!(pickup, Pickup::Substances { .. }))
        .count();
    let canister_units: u32 = canisters(&mut app)
        .iter()
        .map(|(_, canister)| canister.substances.units())
        .sum();
    println!("loose gear: {loose_gear}, units in canisters: {canister_units}");
}

fn is_out(app: &App, ship: Entity) -> bool {
    app.world().get::<ShipInactive>(ship).is_some()
}

/// A field for a fight: a few rocks between and around two ships 24 m apart, laid out by
/// `seed`, which also seeds the pilots' choices.
fn duel_app(seed: u64) -> App {
    use rand::{RngExt, SeedableRng};
    let mut app = empty_app();
    app.insert_resource(SimRng::from_seed(seed));
    let mut layout = rand::rngs::StdRng::seed_from_u64(seed);
    let mut rocks: Vec<Vec2> = Vec::new();
    while rocks.len() < 8 {
        let spot = Vec2::from_angle(layout.random_range(0.0..std::f32::consts::TAU))
            * layout.random_range(8.0..60.0);
        let clear = rocks.iter().all(|rock| rock.distance(spot) > 14.0)
            && [-12.0, 12.0]
                .iter()
                .all(|&x| spot.distance(Vec2::new(x, 0.0)) > 9.0);
        if clear {
            spawn_test_asteroid(&mut app, spot, layout.random_range(3.0..5.0));
            rocks.push(spot);
        }
    }
    app
}

#[derive(Debug, Default, Clone, Copy)]
struct DuelTally {
    won: u32,
    lost: u32,
    undecided: u32,
    /// Of those won and lost, how many destroyed a ship that had lost a part before.
    broke_first: u32,
}

/// Duels between a pilot with `weapon` and a [`StationaryFighter`] with `enemy_weapon`, a
/// shield charge each, from both sides on each of `seeds`, 60 s at most. Won and lost by
/// the first.
fn duel_over_seeds(
    seeds: std::ops::Range<u64>,
    weapon: WeaponKind,
    enemy_weapon: WeaponKind,
) -> DuelTally {
    let duels: Vec<(u64, f32)> = seeds
        .flat_map(|seed| [(seed, -12.0), (seed, 12.0)])
        .collect();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let tally = std::sync::Mutex::new(DuelTally::default());
    let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    std::thread::scope(|scope| {
        for _ in 0..threads.min(duels.len()) {
            scope.spawn(|| {
                while let Some(&(seed, x)) =
                    duels.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let mut app = duel_app(seed);
                    // The left one goes first in every system, so they swap that too.
                    let left = spawn_test_ai(&mut app, Vec2::new(-12.0, 0.0));
                    let right = spawn_test_ai(&mut app, Vec2::new(12.0, 0.0));
                    let (pilot, enemy) = if x < 0.0 {
                        (left, right)
                    } else {
                        (right, left)
                    };
                    app.world_mut().entity_mut(enemy).insert(StationaryFighter);
                    fit_weapon(&mut app, pilot, weapon);
                    fit_weapon(&mut app, enemy, enemy_weapon);
                    app.update();
                    give_items(&mut app, pilot, ItemKind::ShieldCharge, 1);
                    give_items(&mut app, enemy, ItemKind::ShieldCharge, 1);
                    let is_over = |app: &mut App| is_out(app, pilot) || is_out(app, enemy);
                    if !happens_within(&mut app, 64 * 60, is_over) {
                        tally.lock().unwrap().undecided += 1;
                        continue;
                    }
                    let broke_first = [pilot, enemy].into_iter().any(|ship| {
                        is_out(&app, ship)
                            && part_conditions(&app, ship, |_| true)
                                .iter()
                                .any(Health::is_gone)
                    });
                    let mut tally = tally.lock().unwrap();
                    tally.broke_first += u32::from(broke_first);
                    match (is_out(&app, pilot), is_out(&app, enemy)) {
                        (false, true) => tally.won += 1,
                        (true, false) => tally.lost += 1,
                        (true, true) | (false, false) => tally.undecided += 1,
                    }
                }
            });
        }
    });
    tally.into_inner().unwrap()
}

/// How pilots do against the stationary ones they used to be, for pairs of weapons that take
/// each other on (a laser flees a gun). Run with `--ignored --nocapture`.
#[test]
#[ignore]
fn ai_duels() {
    use WeaponKind::{Cannon, ChargeCannon, GrenadeLauncher, MiningLaser};
    for (weapon, enemy_weapon) in [
        (Cannon, Cannon),
        (ChargeCannon, ChargeCannon),
        (ChargeCannon, Cannon),
        (Cannon, ChargeCannon),
        (GrenadeLauncher, GrenadeLauncher),
        (Cannon, GrenadeLauncher),
        (GrenadeLauncher, Cannon),
        (MiningLaser, MiningLaser),
    ] {
        let tally = duel_over_seeds(0..24, weapon, enemy_weapon);
        println!("{weapon:?} against a stationary {enemy_weapon:?}: {tally:?}");
    }
}

/// With the same weapon, aim and reaction time, a pilot that moves in a fight beats one that
/// stays put clearly more often than not. Many duels stay undecided, as the loser gets away
/// behind the rocks. The ship that loses mostly loses an engine, jets or a pod first (about
/// three in four over many duels; the bar is lower, as only some ten of these are decided).
/// It wins about three in ten, so with fewer seeds chance alone would miss the bar too often.
/// A measurement: anything that shifts a random draw rolls it anew. Run with `--ignored`.
#[test]
#[ignore]
fn ai_beats_a_stationary_fighter() {
    let tally = duel_over_seeds(0..16, WeaponKind::Cannon, WeaponKind::Cannon);
    assert!(
        tally.won >= 4 && tally.won >= 2 * tally.lost,
        "a clear lead: {tally:?}"
    );
    assert!(
        3 * tally.broke_first >= tally.won + tally.lost,
        "a part often breaks before the ship does: {tally:?}"
    );
}

/// How a test shooter aims at a moving ship.
#[derive(Debug, Clone, Copy)]
enum ShooterAim {
    /// Right at it.
    Straight,
    /// Where it will be if it flies on as it does.
    Led,
}

/// The share of its damage a still shooter with `weapon` lands on a pilot fighting it, over
/// 20 s on each of 6 seeds, never misjudging. Neither wears down.
fn damage_share_landed(weapon: WeaponKind, aim: ShooterAim, stationary: bool) -> f32 {
    use avian2d::prelude::{LinearVelocity, Position};
    let seeds: Vec<u64> = (0..6).collect();
    let shares: Vec<f32> = std::thread::scope(|scope| {
        let runs: Vec<_> = seeds
            .iter()
            .map(|&seed| {
                scope.spawn(move || {
                    let mut app = duel_app(seed);
                    // It stands its ground against any weapon.
                    app.world_mut().resource_mut::<AiConfig>().flee_odds = 0.0;
                    let shooter = spawn_test_ship(&mut app, Vec2::new(-12.0, 0.0));
                    let pilot = spawn_test_ai(&mut app, Vec2::new(12.0, 0.0));
                    fit_weapon(&mut app, shooter, weapon);
                    if stationary {
                        app.world_mut().entity_mut(pilot).insert(StationaryFighter);
                    }
                    let muzzle_speed = match weapon {
                        WeaponKind::MiningLaser => f32::INFINITY,
                        WeaponKind::Cannon => app.world().resource::<CannonConfig>().muzzle_speed,
                        WeaponKind::ChargeCannon => {
                            app.world().resource::<ChargeCannonConfig>().muzzle_speed
                        }
                        WeaponKind::GrenadeLauncher => {
                            app.world().resource::<GrenadeLauncherConfig>().muzzle_speed
                        }
                        WeaponKind::IonCannon => {
                            app.world().resource::<IonCannonConfig>().muzzle_speed
                        }
                    };
                    // Slow enough not to overheat, or long enough for a full charge.
                    let (period, held) = match weapon {
                        WeaponKind::MiningLaser => (1, 1),
                        WeaponKind::Cannon => (32, 1),
                        WeaponKind::ChargeCannon => (132, 98),
                        WeaponKind::GrenadeLauncher => (100, 1),
                        WeaponKind::IonCannon => (50, 1),
                    };
                    let mut fired = std::collections::HashMap::new();
                    let mut landed = 0.0;
                    for tick in 0..64 * 20 {
                        let (here, velocity) = (
                            app.world().get::<Position>(shooter).unwrap().0,
                            app.world().get::<LinearVelocity>(shooter).unwrap().0,
                        );
                        let (target, target_velocity) = (
                            app.world().get::<Position>(pilot).unwrap().0,
                            app.world().get::<LinearVelocity>(pilot).unwrap().0,
                        );
                        let offset = target - here;
                        let lead = match aim {
                            ShooterAim::Straight => Vec2::ZERO,
                            ShooterAim::Led => {
                                (target_velocity - velocity) * (offset.length() / muzzle_speed)
                            }
                        };
                        app.world_mut().entity_mut(shooter).insert(ShipInput {
                            aim: offset + lead,
                            fire: tick % period < held,
                            brake: true,
                            ..default()
                        });
                        app.update();
                        for ship in [shooter, pilot] {
                            let mut shield = app.world_mut().get_mut::<Shield>(ship).unwrap();
                            if ship == pilot {
                                landed += shield.max - shield.charge;
                            }
                            shield.charge = shield.max;
                        }
                        let mut shots = app.world_mut().query::<&Projectile>();
                        for shot in shots.iter(app.world()).filter(|p| p.shooter == shooter) {
                            fired.insert(
                                shot.fired_tick,
                                match shot.payload {
                                    Payload::Impact { damage, .. } => damage,
                                    Payload::Ion { shield_damage, .. } => shield_damage,
                                    Payload::Burst(Burst::Blast(blast)) => blast.damage,
                                    Payload::Burst(Burst::Emp(_)) => 0.0,
                                },
                            );
                        }
                    }
                    landed / fired.values().sum::<f32>()
                })
            })
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    shares.iter().sum::<f32>() / shares.len() as f32
}

/// How much harder pilots are to hit than the stationary ones they used to be. Run with
/// `--ignored --nocapture`.
#[test]
#[ignore]
fn ai_hit_chances() {
    use WeaponKind::{Cannon, ChargeCannon, GrenadeLauncher};
    for weapon in [Cannon, ChargeCannon, GrenadeLauncher] {
        for aim in [ShooterAim::Straight, ShooterAim::Led] {
            println!(
                "{weapon:?} aimed {aim:?}: {:.0} % of its damage lands on a moving pilot, {:.0} % on a stationary one",
                100.0 * damage_share_landed(weapon, aim, false),
                100.0 * damage_share_landed(weapon, aim, true),
            );
        }
    }
}

/// The damage per second a pilot with `weapon` fires in a fight and lands on a ship that
/// strafes back and forth, over 30 s on each of 6 seeds. Neither wears down.
fn damage_rates_in_a_fight(weapon: WeaponKind) -> (f32, f32) {
    const SECS: u32 = 30;
    let seeds: Vec<u64> = (0..6).collect();
    let totals: Vec<(f32, f32)> = std::thread::scope(|scope| {
        let runs: Vec<_> = seeds
            .iter()
            .map(|&seed| {
                scope.spawn(move || {
                    let mut app = duel_app(seed);
                    // It stands its ground against any weapon.
                    app.world_mut().resource_mut::<AiConfig>().flee_odds = 0.0;
                    let pilot = spawn_test_ai(&mut app, Vec2::new(-12.0, 0.0));
                    let target = spawn_test_ship(&mut app, Vec2::new(12.0, 0.0));
                    fit_weapon(&mut app, pilot, weapon);
                    let mut fired = std::collections::HashMap::new();
                    let mut landed = 0.0;
                    for tick in 0..64 * SECS {
                        let way = if tick / 64 % 2 == 0 { 1.0 } else { -1.0 };
                        app.world_mut().entity_mut(target).insert(ShipInput {
                            steering: Steering::Absolute {
                                thrust: Vec2::Y * way,
                            },
                            ..default()
                        });
                        app.update();
                        for ship in [pilot, target] {
                            let mut shield = app.world_mut().get_mut::<Shield>(ship).unwrap();
                            if ship == target {
                                landed += shield.max - shield.charge;
                            }
                            shield.charge = shield.max;
                        }
                        let mut shots = app.world_mut().query::<&Projectile>();
                        for shot in shots.iter(app.world()).filter(|p| p.shooter == pilot) {
                            let damage = match shot.payload {
                                Payload::Impact { damage, .. } => damage,
                                Payload::Ion { shield_damage, .. } => shield_damage,
                                Payload::Burst(Burst::Blast(blast)) => blast.damage,
                                Payload::Burst(Burst::Emp(_)) => 0.0,
                            };
                            fired.insert(shot.fired_tick, damage);
                        }
                    }
                    (fired.values().sum::<f32>(), landed)
                })
            })
            .collect();
        runs.into_iter().map(|run| run.join().unwrap()).collect()
    });
    let secs = (SECS as usize * totals.len()) as f32;
    let (fired, landed) = totals
        .iter()
        .fold((0.0, 0.0), |sum, run| (sum.0 + run.0, sum.1 + run.1));
    (fired / secs, landed / secs)
}

/// What pilots fire and land in a fight, against the sustained rate they reckon with when
/// they weigh one. Run with `--ignored --nocapture`.
#[test]
#[ignore]
fn ai_damage_rates() {
    use WeaponKind::{Cannon, ChargeCannon, GrenadeLauncher};
    for weapon in [Cannon, ChargeCannon, GrenadeLauncher] {
        let (fired, landed) = damage_rates_in_a_fight(weapon);
        println!("{weapon:?}: fires {fired:.1} damage a second, lands {landed:.1}");
    }
}

/// A pilot in a fight is harder to hit than one that stays put, but not out of a player's
/// reach: shots aimed right at it hit now and then, well led ones often. A measurement: anything
/// that shifts a random draw rolls it anew. Run with `--ignored`.
#[test]
#[ignore]
fn ai_in_a_fight_is_harder_to_hit_but_not_untouchable() {
    let straight = damage_share_landed(WeaponKind::Cannon, ShooterAim::Straight, false);
    let stationary = damage_share_landed(WeaponKind::Cannon, ShooterAim::Straight, true);
    let led = damage_share_landed(WeaponKind::Cannon, ShooterAim::Led, false);
    assert!(
        (0.2..stationary * 0.75).contains(&straight) && led > 0.5,
        "{straight} of the damage aimed straight and {led} of the led damage lands on a moving \
         pilot, {stationary} aimed straight on a stationary one"
    );
}

/// A pilot doesn't stop to shoot: it is on the move across its enemy's aim when it fires.
#[test]
fn ai_moves_while_it_fires() {
    let mut app = empty_app();
    let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
    let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 18.0));
    fit_weapon(&mut app, pilot, WeaponKind::Cannon);
    // Sideways speed at each shot, by the tick it was fired.
    let mut shots = std::collections::BTreeMap::new();
    for _ in 0..64 * 6 {
        app.update();
        app.world_mut().get_mut::<Shield>(enemy).unwrap().charge = 100.0;
        let to_enemy = (pos(&app, enemy) - pos(&app, pilot)).normalize();
        let sideways = velocity(&app, pilot).perp_dot(to_enemy).abs();
        let mut projectiles = app.world_mut().query::<&Projectile>();
        for shot in projectiles.iter(app.world()) {
            if shot.shooter == pilot {
                shots.entry(shot.fired_tick).or_insert(sideways);
            }
        }
    }
    let on_the_move = shots.values().filter(|&&sideways| sideways > 2.0).count();
    assert!(
        shots.len() >= 5 && 3 * on_the_move >= 2 * shots.len(),
        "sideways speed at each shot: {shots:?}"
    );
}

/// The pilot circles its enemy both ways, turning round at irregular times, at about its
/// medium distance, and never hits the rocks beside it.
#[test]
fn ai_circles_and_weaves_clear_of_rocks() {
    use avian2d::prelude::{LinearVelocity, Position};
    let turns = on_several_seeds(|seed| {
        let mut app = empty_app();
        app.insert_resource(SimRng::from_seed(seed));
        let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
        let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 18.0));
        // Hits would push it away.
        app.world_mut().entity_mut(enemy).insert(ShipInput {
            brake: true,
            ..default()
        });
        for x in [-18.0, 18.0] {
            spawn_test_asteroid(&mut app, Vec2::new(x, 0.0), 4.0);
        }
        log_impacts(&mut app);
        let mut turns = Vec::new();
        let mut way = 0.0;
        let mut distances = Vec::new();
        for tick in 0..64 * 15 {
            app.update();
            app.world_mut().get_mut::<Shield>(enemy).unwrap().charge = 100.0;
            let offset = app.world().get::<Position>(enemy).unwrap().0
                - app.world().get::<Position>(pilot).unwrap().0;
            let velocity = app.world().get::<LinearVelocity>(pilot).unwrap().0
                - app.world().get::<LinearVelocity>(enemy).unwrap().0;
            distances.push(offset.length());
            let sideways = velocity.dot(offset.normalize().perp());
            if sideways.abs() > 2.0 && sideways.signum() != way {
                way = sideways.signum();
                turns.push(tick);
            }
        }
        let mean = distances.iter().sum::<f32>() / distances.len() as f32;
        assert!((14.0..22.0).contains(&mean), "at a medium distance: {mean}");
        assert!(impacts_on(&app, pilot).is_empty(), "never into a rock");
        turns
    });
    // Several short legs one way may add up to a long one, so not on every seed.
    let count: usize = turns.iter().map(Vec::len).sum();
    assert!(
        count >= 4 * turns.len(),
        "turns round again and again: {turns:?}"
    );
    let between: std::collections::BTreeSet<i32> = turns
        .iter()
        .flat_map(|turns| turns.windows(2))
        .map(|pair| (pair[1] - pair[0]) / 8)
        .collect();
    assert!(between.len() >= 6, "at irregular times: {turns:?}");
}

/// The mean distance a pilot with `weapon` keeps from an enemy with `enemy_weapon`, whose
/// shield stays at `enemy_shield`.
fn distance_kept(weapon: WeaponKind, enemy_weapon: WeaponKind, enemy_shield: f32) -> f32 {
    let mut app = empty_app();
    let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
    let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 20.0));
    fit_weapon(&mut app, pilot, weapon);
    fit_weapon(&mut app, enemy, enemy_weapon);
    // Hits would push it away, as if it ran.
    app.world_mut().entity_mut(enemy).insert(ShipInput {
        brake: true,
        ..default()
    });
    let mut total = 0.0;
    for tick in 0..64 * 10 {
        app.update();
        app.world_mut().get_mut::<Shield>(enemy).unwrap().charge = enemy_shield;
        let mut health = app.world_mut().get_mut::<Health>(enemy).unwrap();
        health.current = health.max;
        if tick >= 64 * 5 {
            total += pos(&app, pilot).distance(pos(&app, enemy));
        }
    }
    total / (64.0 * 5.0)
}

/// How far a pilot stays from its enemy depends on both weapons, and on whether the enemy can
/// answer.
#[test]
fn ai_keeps_its_distance_by_matchup() {
    use WeaponKind::{Cannon, MiningLaser};
    let even = distance_kept(Cannon, Cannon, 100.0);
    let with_laser = distance_kept(MiningLaser, MiningLaser, 100.0);
    let against_laser = distance_kept(Cannon, MiningLaser, 100.0);
    let pressing = distance_kept(Cannon, Cannon, 0.0);
    assert!(with_laser < 12.0, "the laser closes in: {with_laser}");
    assert!(
        against_laser > even + 1.5,
        "out of a laser's strong range: {against_laser} against {even}"
    );
    assert!(
        pressing < even - 4.0,
        "presses a broken shield: {pressing} against {even}"
    );
}

/// With its shield broken in a fight and charges to use, a pilot slips behind a rock beside
/// it, uses them there and comes back for the enemy.
#[test]
fn ai_restores_its_shield_behind_a_rock_and_comes_back() {
    on_several_seeds(|seed| {
        let mut app = empty_app();
        app.insert_resource(SimRng::from_seed(seed));
        let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
        // Room to get behind either from any side before both charges are used, whichever way the
        // pilot was weaving.
        for x in [-12.0, 12.0] {
            spawn_test_asteroid(&mut app, Vec2::new(x, 0.0), 4.0);
        }
        let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 18.0));
        app.update();
        give_items(&mut app, pilot, ItemKind::ShieldCharge, 2);
        let hold_enemy = |app: &mut App| {
            app.world_mut().get_mut::<Shield>(enemy).unwrap().charge = 40.0;
        };
        let goal = |app: &App| app.world().get::<AiPilot>(pilot).unwrap().goal;
        run_until(&mut app, 64, |app| {
            hold_enemy(app);
            matches!(goal(app), AiGoal::Engage { .. })
        });
        app.world_mut().get_mut::<Shield>(pilot).unwrap().charge = 0.0;
        run_until(&mut app, 32, |app| {
            hold_enemy(app);
            matches!(goal(app), AiGoal::TakeCover { .. })
        });
        assert!(
            matches!(goal(&app), AiGoal::TakeCover { .. }),
            "takes cover: {:?}",
            goal(&app)
        );
        let mut hidden = false;
        run_until(&mut app, 64 * 5, |app| {
            hold_enemy(app);
            hidden |= !app
                .world()
                .get::<Sight>(enemy)
                .unwrap()
                .visible
                .contains(&pilot);
            !matches!(goal(app), AiGoal::TakeCover { .. })
        });
        assert!(hidden, "out of the enemy's sight");
        assert_eq!(item_count(&app, pilot, ItemKind::ShieldCharge), 0);
        assert!(shield(&app, pilot) > 90.0, "{}", shield(&app, pilot));
        run_until(&mut app, 64 * 5, |app| {
            hold_enemy(app);
            matches!(goal(app), AiGoal::Engage { .. })
        });
        assert!(
            matches!(goal(&app), AiGoal::Engage { .. }),
            "comes back: {:?}",
            goal(&app)
        );
    });
}

/// A fleeing pilot turns round once the enemy it fled is the weaker one.
#[test]
fn ai_stops_fleeing_once_the_odds_have_turned() {
    let mut app = empty_app();
    let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
    let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 15.0));
    app.update();
    app.world_mut().get_mut::<Shield>(pilot).unwrap().charge = 30.0;
    let goal = |app: &App| app.world().get::<AiPilot>(pilot).unwrap().goal;
    run_until(&mut app, 32, |app| matches!(goal(app), AiGoal::Flee { .. }));
    assert!(
        matches!(goal(&app), AiGoal::Flee { .. }),
        "{:?}",
        goal(&app)
    );
    app.world_mut().get_mut::<Shield>(enemy).unwrap().charge = 0.0;
    run_until(&mut app, 32, |app| {
        matches!(goal(app), AiGoal::Engage { .. })
    });
    assert!(
        matches!(goal(&app), AiGoal::Engage { .. }),
        "{:?}",
        goal(&app)
    );
}

/// A pilot with a full hold breaks off a fight that leads nowhere; one with an empty hold
/// fights on.
#[test]
fn ai_breaks_off_a_fight_that_drags_on_with_a_full_hold() {
    for loaded in [true, false] {
        let mut app = empty_app();
        app.world_mut().resource_mut::<AiConfig>().stalemate_ticks = 64 * 3;
        let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
        let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 18.0));
        app.update();
        if loaded {
            let load = heavy_load(&app, pilot);
            let config = app.world().resource::<HoldConfig>().clone();
            app.world_mut()
                .get_mut::<Hold>(pilot)
                .unwrap()
                .add_substances(brack(load), &config);
        }
        let mut broke_off = false;
        for _ in 0..64 * 6 {
            app.world_mut().get_mut::<Shield>(enemy).unwrap().charge = 20.0;
            app.update();
            broke_off |= matches!(
                app.world().get::<AiPilot>(pilot).unwrap().goal,
                AiGoal::Flee {
                    reason: FleeReason::Stalemate,
                    ..
                }
            );
        }
        assert_eq!(broke_off, loaded);
    }
}

fn temper(app: &mut App, ai: Entity, temperament: Temperament) {
    app.world_mut().get_mut::<AiPilot>(ai).unwrap().temperament = temperament;
}

/// Between a rival's loaded transport and a rock with substances, a hunter raids and a miner mines.
#[test]
fn ai_hunter_raids_where_a_miner_mines() {
    for temperament in [Temperament::Hunter, Temperament::Miner] {
        let mut app = empty_app();
        let rival = spawn_test_ship(&mut app, Vec2::new(150.0, -150.0));
        let transport = spawn_test_transport(&mut app, rival, Vec2::ZERO);
        stow(&mut app, transport, 20);
        let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, -45.0), 3.0);
        let ai = spawn_test_ai(&mut app, Vec2::new(0.0, -20.0));
        fit_weapon(&mut app, ai, WeaponKind::Cannon);
        temper(&mut app, ai, temperament);
        app.update();
        set_deposit(&mut app, rock, DepositKind::Brack);
        run_ticks(&mut app, 32);
        let expected = match temperament {
            Temperament::Hunter => AiGoal::Raid { transport },
            _ => AiGoal::Mine { asteroid: rock },
        };
        assert_eq!(ai_goal(&app, ai), expected, "{temperament:?}");
    }
}

/// An even fight a hunter takes, and a scavenger runs from.
#[test]
fn ai_hunter_fights_where_a_scavenger_flees() {
    for temperament in [Temperament::Hunter, Temperament::Scavenger] {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        temper(&mut app, ai, temperament);
        spawn_test_ship(&mut app, Vec2::new(0.0, 20.0));
        run_ticks(&mut app, 32);
        let goal = ai_goal(&app, ai);
        match temperament {
            Temperament::Hunter => assert!(matches!(goal, AiGoal::Engage { .. }), "{goal:?}"),
            _ => assert!(matches!(goal, AiGoal::Flee { .. }), "{goal:?}"),
        }
    }
}

/// The same seed gives the same pilots with the same gear, no two alike among four.
#[test]
fn ai_temperaments_and_gear_come_from_the_match_seed() {
    let pilots = |seed| {
        let mut app = match_app(scored_match_settings(seed));
        app.update();
        let mut q = app.world_mut().query::<(&Name, &AiPilot, &Loadout)>();
        let mut pilots: Vec<_> = q
            .iter(app.world())
            .map(|(name, pilot, loadout)| (name.to_string(), pilot.temperament, loadout.clone()))
            .collect();
        pilots.sort_by(|a, b| a.0.cmp(&b.0));
        pilots
    };
    let first = pilots(1);
    assert_eq!(first.len(), 4);
    assert_eq!(first, pilots(1));
    let temperaments: std::collections::BTreeSet<_> = first.iter().map(|pilot| pilot.1).collect();
    assert_eq!(temperaments.len(), 4, "{temperaments:?}");
    assert_ne!(first, pilots(2));
}

fn goal_name(goal: AiGoal) -> &'static str {
    match goal {
        AiGoal::Idle => "idle",
        AiGoal::ShootSeeker { .. } => "shoot seeker",
        AiGoal::ShootScout { .. } => "shoot scout",
        AiGoal::ShootDrone { .. } => "shoot drone",
        AiGoal::Flee { .. } => "flee",
        AiGoal::Engage { .. } => "engage",
        AiGoal::TakeCover { .. } => "take cover",
        AiGoal::Ambush { .. } => "ambush",
        AiGoal::Search { .. } => "search",
        AiGoal::CallTransport { .. } => "call transport",
        AiGoal::Evacuate { .. } => "evacuate",
        AiGoal::Stash { .. } => "stash",
        AiGoal::SetMachine { .. } => "set machine",
        AiGoal::TendRig { .. } => "tend rig",
        AiGoal::PackMachine { .. } => "pack machine",
        AiGoal::StealMachine { .. } => "steal machine",
        AiGoal::TakeCanister { .. } => "take canister",
        AiGoal::Guard { .. } => "guard",
        AiGoal::Raid { .. } => "raid",
        AiGoal::Collect { .. } => "collect",
        AiGoal::Salvage { .. } => "salvage",
        AiGoal::Mine { .. } => "mine",
        AiGoal::Wander { .. } => "wander",
    }
}

/// How the AI pilots do, over many seeds, to tell whether a change to them made them
/// better: a single match diverges too much from the next to judge by. Plays a real match
/// (4 AI ships, the default length and megastructure, the Guards on the clock) for each of
/// the seeds 1 to `KYPER_SCORECARD_SEEDS` (16), as many at once as the machine has cores,
/// and prints the mean, spread and range of each measure over the seeds.
/// `KYPER_SCORECARD_DETAIL=1` also prints each seed's numbers, to see which seeds a change
/// moved; `KYPER_SCORECARD_RIG_CHANCE` sets the odds of a starting rig.
/// `KYPER_SCORECARD_GUARDS=absent` leaves the Guards out (or names a stage, as in
/// `GuardSchedule::parse`). `KYPER_SCORECARD_PLAYER=1` replaces one AI ship with a stand-in
/// for a player, on the free loadout ([`spawn_stand_in_player`]).
/// Each pilot flies one run, so its fate is that run's; `KYPER_SCORECARD_NEXT_RUNS=1` lets
/// them fly on (`AiConfig::next_run`), to see how many are in play late in a match: then a
/// fate is the last run's.
/// Run with `--release -- --ignored --nocapture`.
#[test]
#[ignore]
fn ai_scorecard() {
    let seed_count: u64 = std::env::var("KYPER_SCORECARD_SEEDS")
        .ok()
        .and_then(|count| count.parse().ok())
        .unwrap_or(16);
    let seeds: Vec<u64> = (1..=seed_count).collect();
    let threads = std::thread::available_parallelism()
        .map_or(1, std::num::NonZero::get)
        .min(seeds.len());
    let started = std::time::Instant::now();
    let next_seed = std::sync::atomic::AtomicUsize::new(0);
    let scores = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                while let Some(&seed) =
                    seeds.get(next_seed.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    let score = play_scored_match(seed);
                    scores.lock().unwrap().push(score);
                }
            });
        }
    });
    let mut scores = scores.into_inner().unwrap();
    scores.sort_by_key(|score| score.seed);
    let settings = scored_match_settings(0);
    let ticks: u32 = scores.iter().map(|score| score.ticks).sum();
    let ticking: Duration = scores.iter().map(|score| score.elapsed).sum();
    println!(
        "AI scorecard: seeds 1–{seed_count}, {} AI ships, {} s matches, Guards {:?}; \
         {:.1} s on {threads} threads, {:?}/tick",
        settings.ai_count,
        settings.duration.as_secs(),
        scored_guard_schedule(),
        started.elapsed().as_secs_f32(),
        ticking / ticks.max(1)
    );
    if std::env::var_os("KYPER_SCORECARD_DETAIL").is_some() {
        for score in &scores {
            println!("  {score:?}");
        }
    }

    println!("{:<28}{:>8}{:>8}{:>8}{:>8}", "", "mean", "sd", "min", "max");
    let row = |label: &str, values: Vec<f64>, unit: &str| {
        let count = values.len().max(1) as f64;
        let mean = values.iter().sum::<f64>() / count;
        let variance =
            values.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / (count - 1.0).max(1.0);
        let min = values.iter().copied().fold(f64::INFINITY, f64::min);
        let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let cell = |value: f64| format!("{value:.1}{unit}");
        println!(
            "{label:<28}{:>8}{:>8}{:>8}{:>8}",
            cell(mean),
            cell(variance.sqrt()),
            cell(min),
            cell(max)
        );
    };
    let per_pilot = |count: fn(&MatchScore) -> u32| {
        scores
            .iter()
            .map(|score| count(score) as f64 / score.pilots.max(1) as f64)
            .collect::<Vec<_>>()
    };
    let share = |count: fn(&MatchScore) -> u32| {
        per_pilot(count)
            .into_iter()
            .map(|share| share * 100.0)
            .collect::<Vec<_>>()
    };
    row("credits banked per pilot", per_pilot(|s| s.credits), "");
    row("pilots out", share(|s| s.out), "%");
    row("destroyed by the Guards", share(|s| s.by_guards), "%");
    row("destroyed by rivals", share(|s| s.by_rivals), "%");
    row("destroyed by the arena", share(|s| s.by_arena), "%");
    row("stranded at time-out", share(|s| s.stranded), "%");
    row(
        "destroyed on the way out",
        share(|s| s.trouble.deaths_on_way_out),
        "%",
    );
    let count = |count: fn(&MatchScore) -> u32| {
        scores
            .iter()
            .map(|score| count(score) as f64)
            .collect::<Vec<_>>()
    };
    row("rivals destroyed by AI", count(|s| s.by_rivals), "");
    row(
        "Guards destroyed by AI",
        count(|s| s.kills - s.by_rivals),
        "",
    );
    row("rigs set by AI", count(|s| s.rigs.len() as u32), "");
    let rigs = || scores.iter().flat_map(|score| &score.rigs);
    let per_rig = |label: &str, value: fn(&RigRecord) -> u32| {
        row(label, rigs().map(|rig| value(rig) as f64).collect(), "");
    };
    per_rig("canisters out per rig", |rig| rig.canisters_out);
    per_rig("  fetched by its pilot", |rig| rig.fetched);
    per_rig("  fetched by others", |rig| rig.fetched_by_others);
    per_rig("credits fetched per rig", |rig| rig.credits_fetched);
    row(
        "mining operations",
        count(|s| s.operations.seen_by.len() as u32),
        "",
    );
    row(
        "  pilots who saw another's",
        share(|s| s.operations.pilots_who_saw_one()),
        "%",
    );
    row("  machines stolen", count(|s| s.operations.stolen), "");
    row("match length (s)", count(|s| s.ticks / 64), "");
    row("in play at 1/4", count(|s| s.in_play[0]), "");
    row("in play at 1/2", count(|s| s.in_play[1]), "");
    row("in play at 3/4", count(|s| s.in_play[2]), "");
    let per_pilot_minute = |events: &dyn Fn(&MatchScore) -> u32| {
        scores
            .iter()
            .map(|score| {
                let pilot_ticks: u32 = score.goal_ticks.values().sum();
                events(score) as f64 * 64.0 * 60.0 / pilot_ticks.max(1) as f64
            })
            .collect::<Vec<_>>()
    };
    // Each per pilot and minute in play, so living longer doesn't look like flying worse.
    row(
        "rock hits /min",
        per_pilot_minute(&|s| s.trouble.hits_by(HitCause::Rock)),
        "",
    );
    row(
        "rock bumps /min",
        per_pilot_minute(&|s| s.trouble.bumps.values().sum()),
        "",
    );
    row(
        "seconds stalled /min",
        per_pilot_minute(&|s| s.trouble.stalled_ticks.values().sum())
            .into_iter()
            .map(|ticks| ticks / 64.0)
            .collect(),
        "",
    );
    row(
        "seconds grappled /min",
        per_pilot_minute(&|s| s.trouble.grappled_ticks)
            .into_iter()
            .map(|ticks| ticks / 64.0)
            .collect(),
        "",
    );
    let goals: std::collections::BTreeSet<&str> = scores
        .iter()
        .flat_map(|score| score.goal_ticks.keys().copied())
        .collect();
    for goal in goals {
        let shares = scores
            .iter()
            .map(|score| {
                let pilot_ticks: u32 = score.goal_ticks.values().sum();
                let ticks = score.goal_ticks.get(goal).copied().unwrap_or(0);
                ticks as f64 * 100.0 / pilot_ticks.max(1) as f64
            })
            .collect();
        row(&format!("time on {goal}"), shares, "%");
    }

    print_scores_by_temperament(&scores);

    let mut trouble = PilotTrouble::default();
    for score in &scores {
        trouble.add(&score.trouble);
    }
    println!("all seeds together, in ticks or times, by the goal the pilot was on:");
    println!("  hits: {:?}", trouble.hits);
    println!("  destroyed: {:?}", trouble.deaths);
    println!("  destroyed while grappled: {}", trouble.deaths_grappled);
    println!(
        "  destroyed by other pilots: {} blown up, {} left derelict",
        trouble.blown_up_by_pilots, trouble.left_derelict_by_pilots
    );
    println!("  bumps into rocks: {:?}", trouble.bumps);
    println!("  stalled ticks: {:?}", trouble.stalled_ticks);
    let guard_minutes = trouble.guard_ticks as f32 / (64.0 * 60.0);
    println!(
        "  Guards: {:.2} rock hits and {:.2} bumps per ship and minute, over {guard_minutes:.0} minutes",
        trouble.guard_rock_hits as f32 / guard_minutes,
        trouble.guard_bumps as f32 / guard_minutes
    );
}

/// One column per temperament, over all pilots of it in all matches. Every match has one of
/// each, so they are compared under the same conditions.
fn print_scores_by_temperament(scores: &[MatchScore]) {
    let mut pilots: std::collections::BTreeMap<Temperament, Vec<&PilotScore>> = Default::default();
    for pilot in scores.iter().flat_map(|score| &score.by_pilot) {
        pilots.entry(pilot.temperament).or_default().push(pilot);
    }
    let row = |label: &str, cell: &dyn Fn(&[&PilotScore]) -> String| {
        print!("{label:<28}");
        for pilots in pilots.values() {
            print!("{:>14}", cell(pilots));
        }
        println!();
    };
    println!("by temperament (± one standard error):");
    row("", &|pilots| format!("{:?}", pilots[0].temperament));
    let mean = |pilots: &[&PilotScore], value: fn(&PilotScore) -> f64| {
        let count = pilots.len() as f64;
        let mean = pilots.iter().map(|p| value(p)).sum::<f64>() / count;
        let squares: f64 = pilots.iter().map(|p| (value(p) - mean).powi(2)).sum();
        let error = (squares / (count - 1.0).max(1.0) / count).sqrt();
        format!("{mean:.1} ± {error:.1}")
    };
    row("credits banked", &|pilots| {
        mean(pilots, |p| p.credits as f64)
    });
    row("worth taken in", &|pilots| {
        mean(pilots, |p| p.taken_in as f64)
    });
    row("worth brought out", &|pilots| {
        mean(pilots, |p| p.brought_out as f64)
    });
    row("worth gained", &|pilots| {
        mean(pilots, |p| p.brought_out as f64 - p.taken_in as f64)
    });
    let share = |pilots: &[&PilotScore], counts: &dyn Fn(&ShipFate) -> bool| {
        let share = pilots.iter().filter(|p| counts(&p.fate)).count() as f64 / pilots.len() as f64;
        let error = (share * (1.0 - share) / pilots.len() as f64).sqrt();
        format!("{:.1} ± {:.1}%", share * 100.0, error * 100.0)
    };
    row("out", &|pilots| {
        share(pilots, &|fate| *fate == ShipFate::Extracted)
    });
    row("destroyed by the Guards", &|pilots| {
        share(pilots, &|fate| {
            matches!(
                fate,
                ShipFate::Destroyed {
                    by: Some(Killer::Guards)
                }
            )
        })
    });
    row("destroyed by rivals", &|pilots| {
        share(pilots, &|fate| {
            matches!(
                fate,
                ShipFate::Destroyed {
                    by: Some(Killer::Ship(_))
                }
            )
        })
    });
    row("ships destroyed", &|pilots| {
        let kills: u32 = pilots.iter().map(|p| p.kills).sum();
        format!("{:.2}", kills as f64 / pilots.len() as f64)
    });
    row("seconds in play", &|pilots| {
        let ticks: u32 = pilots.iter().flat_map(|p| p.goal_ticks.values()).sum();
        format!("{:.0}", ticks as f64 / 64.0 / pilots.len() as f64)
    });
    for (label, at_drill) in [("hidden under way", false), ("hidden at the drill", true)] {
        row(label, &|pilots| {
            let looks = pilots
                .iter()
                .flat_map(|pilot| &pilot.looks)
                .filter(|look| look.at_drill == at_drill);
            let all = looks.clone().count();
            let hidden = looks.filter(|look| look.hidden).count();
            format!("{:.1}%", hidden as f64 * 100.0 / all.max(1) as f64)
        });
    }
    let goals: std::collections::BTreeSet<&str> = scores
        .iter()
        .flat_map(|score| score.goal_ticks.keys().copied())
        .collect();
    for goal in goals {
        row(&format!("time on {goal}"), &|pilots| {
            let all: u32 = pilots.iter().flat_map(|p| p.goal_ticks.values()).sum();
            let ticks: u32 = pilots.iter().filter_map(|p| p.goal_ticks.get(goal)).sum();
            format!("{:.1}%", ticks as f64 * 100.0 / all.max(1) as f64)
        });
    }
}

/// What all of `gear` sells for.
fn gear_worth(gear: &kyper_sim::loadout::Gear) -> u64 {
    gear.entries()
        .map(|(thing, count)| kyper_sim::price::sell_price(thing) * u64::from(count))
        .sum()
}

/// How one pilot did in a scored match.
#[derive(Debug)]
struct PilotScore {
    temperament: Temperament,
    credits: u32,
    /// What everything it took in and brought out sells for, substances included. The difference
    /// is what the run gained or lost it, as `kyper_profile::MatchBalance` tells a player.
    taken_in: u64,
    brought_out: u64,
    fate: ShipFate,
    kills: u32,
    goal_ticks: std::collections::BTreeMap<&'static str, u32>,
    /// Twice a second.
    looks: Vec<PilotLook>,
}

/// What a look at a pilot in play shows.
#[derive(Debug, Clone, Copy)]
struct PilotLook {
    at_drill: bool,
    /// Whether it is where pilots reckon a quiet ship is hidden: in a shadow or thick fog.
    hidden: bool,
}

/// What the AI ships did in one scored match.
#[derive(Debug)]
struct MatchScore {
    seed: u64,
    ticks: u32,
    pilots: u32,
    /// Credits of the substances banked, all pilots together.
    credits: u32,
    /// The pilots' fates: extracted, destroyed by whom, still in the arena at time-out.
    out: u32,
    by_guards: u32,
    by_rivals: u32,
    by_arena: u32,
    stranded: u32,
    /// Ships the AI ships destroyed: each other and Guards.
    kills: u32,
    /// The mining rigs the AI ships set, and what became of their canisters.
    rigs: Vec<RigRecord>,
    operations: OperationLog,
    /// Pilots in play a quarter, half and three quarters of the way into the match's length.
    in_play: [u32; 3],
    /// Ticks each pilot in play spent on each goal, all pilots together.
    goal_ticks: std::collections::BTreeMap<&'static str, u32>,
    by_pilot: Vec<PilotScore>,
    trouble: PilotTrouble,
    elapsed: Duration,
}

/// The mining operations of a scored match: whose machines stood together, two or more with a
/// rig among them, and which other ships came across them.
#[derive(Debug, Default)]
struct OperationLog {
    /// By owner, which others had a machine of it in sight while it ran.
    seen_by: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// Machines packed up by someone else.
    stolen: u32,
}

impl OperationLog {
    fn count_thefts(&mut self, app: &App) {
        self.stolen += app
            .world()
            .resource::<Messages<MachineAlarm>>()
            .iter_current_update_messages()
            .filter(|alarm| alarm.trouble == MachineTrouble::Stolen)
            .count() as u32;
    }

    fn look(&mut self, app: &mut App) {
        let mut machines: std::collections::BTreeMap<String, Vec<(Entity, MachineKind)>> =
            Default::default();
        let mut q = app.world_mut().query::<(Entity, &Machine)>();
        for (entity, machine) in q.iter(app.world()) {
            if let Some(owner) = machine.owner.ship().filter(|_| machine.is_working()) {
                let of_owner = machines.entry(owner.to_string()).or_default();
                of_owner.push((entity, machine.kind));
            }
        }
        machines.retain(|_, of_owner| {
            of_owner.len() >= 2
                && of_owner
                    .iter()
                    .any(|(_, kind)| matches!(kind, MachineKind::Rig(_)))
        });
        let mut q = app
            .world_mut()
            .query_filtered::<(&Name, &Sight), (With<AiPilot>, Without<ShipInactive>)>();
        for (owner, of_owner) in machines {
            let seen_by = self.seen_by.entry(owner.clone()).or_default();
            seen_by.extend(
                q.iter(app.world())
                    .filter(|(name, _)| name.as_str() != owner)
                    .filter(|(_, sight)| {
                        of_owner
                            .iter()
                            .any(|(machine, _)| sight.visible.contains(machine))
                    })
                    .map(|(name, _)| name.to_string()),
            );
        }
    }

    /// How many pilots of the match came across an operation that wasn't their own.
    fn pilots_who_saw_one(&self) -> u32 {
        self.seen_by
            .values()
            .flatten()
            .collect::<std::collections::BTreeSet<_>>()
            .len() as u32
    }
}

/// What hit a pilot's ship.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum HitCause {
    Rock,
    Megastructure,
    Mine,
    Seeker,
    Sentry,
    /// Another ship's shot or ram, the Guards' included.
    Ship,
    Itself,
    /// Everything else: transports and their warp, drones, wrecks.
    Other,
}

/// The trouble pilots flew into, by the goal they were on: all pilots of a match together.
#[derive(Resource, Debug, Default, Clone)]
struct PilotTrouble {
    /// Damaging hits.
    hits: std::collections::BTreeMap<(HitCause, &'static str), u32>,
    /// Ships destroyed, by what dealt the last hit.
    deaths: std::collections::BTreeMap<(HitCause, &'static str), u32>,
    /// Of those, how many a grappler held in the 3 s before.
    deaths_grappled: u32,
    /// And how many were on their way to a transport ([`heads_out`]).
    deaths_on_way_out: u32,
    /// How the ships ended that other pilots destroyed: blown up, and left derelict.
    blown_up_by_pilots: u32,
    left_derelict_by_pilots: u32,
    /// Times a pilot not at its drill ran into a rock, however softly.
    bumps: std::collections::BTreeMap<&'static str, u32>,
    /// Ticks at which a pilot had thrust for `STALL_TICKS` and got less than `STALL_DISTANCE`
    /// from where it was then, not at its drill.
    stalled_ticks: std::collections::BTreeMap<&'static str, u32>,
    grappled_ticks: u32,
    /// The same of the Guards' ships: damaging hits on rocks, bumps, and ticks in play.
    guard_rock_hits: u32,
    guard_bumps: u32,
    guard_ticks: u32,
}

const STALL_TICKS: usize = 64 * 3;
const STALL_DISTANCE: f32 = 3.0;

impl PilotTrouble {
    fn hits_by(&self, cause: HitCause) -> u32 {
        self.hits
            .iter()
            .filter(|((by, _), _)| *by == cause)
            .map(|(_, count)| count)
            .sum()
    }

    fn add(&mut self, other: &PilotTrouble) {
        for (&key, count) in &other.hits {
            *self.hits.entry(key).or_default() += count;
        }
        for (&key, count) in &other.deaths {
            *self.deaths.entry(key).or_default() += count;
        }
        for (&key, count) in &other.bumps {
            *self.bumps.entry(key).or_default() += count;
        }
        for (&key, count) in &other.stalled_ticks {
            *self.stalled_ticks.entry(key).or_default() += count;
        }
        self.deaths_grappled += other.deaths_grappled;
        self.deaths_on_way_out += other.deaths_on_way_out;
        self.blown_up_by_pilots += other.blown_up_by_pilots;
        self.left_derelict_by_pilots += other.left_derelict_by_pilots;
        self.grappled_ticks += other.grappled_ticks;
        self.guard_rock_hits += other.guard_rock_hits;
        self.guard_bumps += other.guard_bumps;
        self.guard_ticks += other.guard_ticks;
    }
}

/// What the trouble log remembers of a pilot between ticks.
#[derive(Default)]
struct TroubleMemory {
    goal: &'static str,
    on_way_out: bool,
    last_hit: Option<HitCause>,
    grappled_at: Option<u64>,
    touched_rock_at: Option<u64>,
    /// Where it was over the last `STALL_TICKS` ticks it thrust in without a break.
    thrusting_from: std::collections::VecDeque<Vec2>,
}

/// Whether a pilot with `goal` is on its way out of the arena, `before` if it was so far: a
/// fight or a flight on the way there is part of it, a job isn't.
fn heads_out(goal: AiGoal, before: bool) -> bool {
    match goal {
        AiGoal::CallTransport { .. } | AiGoal::Evacuate { .. } => true,
        AiGoal::ShootSeeker { .. }
        | AiGoal::ShootScout { .. }
        | AiGoal::ShootDrone { .. }
        | AiGoal::Flee { .. }
        | AiGoal::Engage { .. }
        | AiGoal::TakeCover { .. }
        | AiGoal::Ambush { .. }
        | AiGoal::Search { .. } => before,
        AiGoal::Idle
        | AiGoal::Stash { .. }
        | AiGoal::SetMachine { .. }
        | AiGoal::TendRig { .. }
        | AiGoal::PackMachine { .. }
        | AiGoal::StealMachine { .. }
        | AiGoal::TakeCanister { .. }
        | AiGoal::Guard { .. }
        | AiGoal::Raid { .. }
        | AiGoal::Collect { .. }
        | AiGoal::Salvage { .. }
        | AiGoal::Mine { .. }
        | AiGoal::Wander { .. } => false,
    }
}

fn log_pilot_trouble(app: &mut App) {
    use avian2d::prelude::{Collisions, PhysicsSystems, Position};
    use kyper_sim::health::{Damage, Destroyed};
    app.init_resource::<PilotTrouble>().add_systems(
        FixedPostUpdate,
        (|tick: Res<SimTick>,
          mut damage: MessageReader<Damage>,
          mut destroyed: MessageReader<Destroyed>,
          collisions: Collisions,
          mine_config: Res<MineConfig>,
          pilots: Query<
            (Entity, &AiPilot, &Position, &ShipInput, &Clamp),
            Without<ShipInactive>,
        >,
          kinds: Query<(
            Has<Asteroid>,
            Has<MegastructureSegment>,
            Has<Sentry>,
            Has<Ship>,
            Option<&Explosion>,
        )>,
          grapplers: Query<&Grappler>,
          guards: Query<Entity, (With<GuardShip>, Without<ShipInactive>)>,
          (all_pilots, inactive): (Query<(), With<AiPilot>>, Query<&ShipInactive>),
          mut guards_touched_at: Local<std::collections::HashMap<Entity, u64>>,
          mut memories: Local<std::collections::HashMap<Entity, TroubleMemory>>,
          mut trouble: ResMut<PilotTrouble>| {
            let trouble = &mut *trouble;
            let touches_rock = |ship| {
                collisions
                    .collisions_with(ship)
                    .filter(|contact| contact.is_touching())
                    .flat_map(|contact| [contact.body1, contact.body2])
                    .flatten()
                    .any(|body| kinds.get(body).is_ok_and(|(rock, ..)| rock))
            };
            // Within half a second it is still the same bump.
            let is_new_bump = |last: Option<u64>| last.is_none_or(|at| tick.0 > at + 32);
            for guard in &guards {
                trouble.guard_ticks += 1;
                if touches_rock(guard) && is_new_bump(guards_touched_at.insert(guard, tick.0)) {
                    trouble.guard_bumps += 1;
                }
            }
            for hit in damage.read() {
                if guards.contains(hit.target)
                    && hit
                        .source
                        .and_then(|source| kinds.get(source).ok())
                        .is_some_and(|(rock, ..)| rock)
                {
                    trouble.guard_rock_hits += 1;
                }
                let Ok((_, pilot, ..)) = pilots.get(hit.target) else {
                    continue;
                };
                let cause = match hit.source {
                    Some(source) if source == hit.target => HitCause::Itself,
                    source => match source.and_then(|source| kinds.get(source).ok()) {
                        Some((true, ..)) => HitCause::Rock,
                        Some((_, true, ..)) => HitCause::Megastructure,
                        Some((_, _, true, ..)) => HitCause::Sentry,
                        Some((_, _, _, true, _)) => HitCause::Ship,
                        Some((.., Some(explosion)))
                            if explosion.burst == Burst::Blast(mine_config.blast) =>
                        {
                            HitCause::Mine
                        }
                        Some((.., Some(_))) => HitCause::Seeker,
                        Some(_) | None => HitCause::Other,
                    },
                };
                memories.entry(hit.target).or_default().last_hit = Some(cause);
                *trouble
                    .hits
                    .entry((cause, goal_name(pilot.goal)))
                    .or_default() += 1;
            }
            for (ship, pilot, position, input, clamp) in &pilots {
                let goal = goal_name(pilot.goal);
                let memory = memories.entry(ship).or_default();
                memory.goal = goal;
                memory.on_way_out = heads_out(pilot.goal, memory.on_way_out);
                if grapplers.iter().any(
                    |grappler| matches!(grappler, Grappler::Reeling { target } if *target == ship),
                ) {
                    memory.grappled_at = Some(tick.0);
                    trouble.grappled_ticks += 1;
                }
                if *clamp != Clamp::Open {
                    memory.thrusting_from.clear();
                    continue;
                }
                if touches_rock(ship) && is_new_bump(memory.touched_rock_at.replace(tick.0)) {
                    *trouble.bumps.entry(goal).or_default() += 1;
                }
                let thrusts = matches!(
                    input.steering,
                    Steering::Absolute { thrust } if thrust.length() > 0.3
                );
                if !thrusts {
                    memory.thrusting_from.clear();
                    continue;
                }
                memory.thrusting_from.push_back(position.0);
                if memory.thrusting_from.len() > STALL_TICKS {
                    let from = memory.thrusting_from.pop_front().unwrap();
                    if from.distance(position.0) < STALL_DISTANCE {
                        *trouble.stalled_ticks.entry(goal).or_default() += 1;
                    }
                }
            }
            for event in destroyed.read() {
                let Some(memory) = memories.remove(&event.entity) else {
                    continue;
                };
                let cause = memory.last_hit.unwrap_or(HitCause::Other);
                *trouble.deaths.entry((cause, memory.goal)).or_default() += 1;
                if event
                    .source
                    .is_some_and(|source| all_pilots.contains(source))
                    && let Ok(ShipInactive::Destroyed { end, .. }) = inactive.get(event.entity)
                {
                    match end {
                        ShipEnd::Explosion => trouble.blown_up_by_pilots += 1,
                        ShipEnd::Derelict => trouble.left_derelict_by_pilots += 1,
                    }
                }
                if memory.grappled_at.is_some_and(|at| tick.0 < at + 64 * 3) {
                    trouble.deaths_grappled += 1;
                }
                if memory.on_way_out {
                    trouble.deaths_on_way_out += 1;
                }
            }
        })
        .after(PhysicsSystems::Last),
    );
}

/// What became of a mining rig an AI ship set.
#[derive(Debug)]
struct RigRecord {
    rig: Entity,
    pilot: Entity,
    #[expect(dead_code, reason = "printed with KYPER_SCORECARD_DETAIL")]
    kind: DepositKind,
    set_secs: u32,
    /// How long (s) the rig stood, and its pilot stayed in play after setting it.
    rig_secs: u32,
    pilot_secs: u32,
    canisters_out: u32,
    /// Canisters its pilot took onto a mount or emptied, and what they held (credits).
    fetched: u32,
    credits_fetched: u32,
    /// Canisters that went to anyone else: rivals, scavengers, transports.
    fetched_by_others: u32,
    /// What its pilot did since, in order, each with how long (s).
    pilot_goals: Vec<(&'static str, f32)>,
}

/// Follows the rigs of a scored match and the canisters they push out.
#[derive(Default)]
struct RigLog {
    records: Vec<RigRecord>,
    seen_canisters: std::collections::HashSet<Entity>,
    /// Full canisters out of a rig: its record, their substances (credits) and the ship whose
    /// beam held them last tick.
    out: std::collections::HashMap<Entity, (usize, u32, Option<Entity>)>,
}

impl RigLog {
    fn update(&mut self, app: &mut App, tick: u32) {
        let secs = tick / 64;
        let mut q = app
            .world_mut()
            .query::<(Entity, &Machine, &avian2d::prelude::Position)>();
        let rigs: Vec<_> = q
            .iter(app.world())
            .filter_map(
                |(rig, machine, position)| match (machine.kind, machine.state) {
                    (MachineKind::Rig(_), MachineState::OnRock { weld, .. }) => {
                        Some((rig, machine.owner.ship()?.clone(), weld.base, position.0))
                    }
                    _ => None,
                },
            )
            .collect();
        let mut q = app
            .world_mut()
            .query_filtered::<(Entity, &Name, &AiPilot), Without<ShipInactive>>();
        let pilots: Vec<_> = q
            .iter(app.world())
            .map(|(ship, name, pilot)| (ship, name.clone(), goal_name(pilot.goal)))
            .collect();
        for &(rig, ref owner, rock, _) in &rigs {
            if let Some(record) = self.records.iter_mut().find(|record| record.rig == rig) {
                record.rig_secs = secs - record.set_secs;
            } else if let Some(&(pilot, ..)) = pilots.iter().find(|(_, name, _)| name == owner) {
                self.records.push(RigRecord {
                    rig,
                    pilot,
                    kind: app.world().get::<SubstanceDeposit>(rock).unwrap().kind,
                    set_secs: secs,
                    rig_secs: 0,
                    pilot_secs: 0,
                    canisters_out: 0,
                    fetched: 0,
                    credits_fetched: 0,
                    fetched_by_others: 0,
                    pilot_goals: Vec::new(),
                });
            }
        }
        for record in &mut self.records {
            let Some(&(_, _, goal)) = pilots.iter().find(|(ship, ..)| *ship == record.pilot) else {
                continue;
            };
            record.pilot_secs = secs - record.set_secs;
            match record.pilot_goals.last_mut() {
                Some((last, secs)) if *last == goal => *secs += 1.0 / 64.0,
                Some(_) | None => record.pilot_goals.push((goal, 1.0 / 64.0)),
            }
        }

        let mut q = app.world_mut().query::<(Entity, &TractorBeam)>();
        let beams: Vec<_> = q
            .iter(app.world())
            .filter_map(|(holder, beam)| Some((holder, beam.target()?)))
            .collect();
        let mut q = app
            .world_mut()
            .query::<(Entity, &Canister, &avian2d::prelude::Position)>();
        let canisters: std::collections::HashMap<_, _> = q
            .iter(app.world())
            .map(|(entity, canister, position)| {
                (entity, (canister.substances.credits(), position.0))
            })
            .collect();
        for (&canister, &(credits, position)) in &canisters {
            if !self.seen_canisters.insert(canister) || credits == 0 {
                continue;
            }
            let rig = rigs.iter().find(|(.., rig)| rig.distance(position) < 3.0);
            if let Some(index) =
                rig.and_then(|&(rig, ..)| self.records.iter().position(|record| record.rig == rig))
            {
                self.records[index].canisters_out += 1;
                self.out.insert(canister, (index, credits, None));
            }
        }
        let records = &mut self.records;
        self.out.retain(|canister, (index, credits, holder)| {
            if canisters.get(canister).is_some_and(|(left, _)| *left > 0) {
                *holder = beams
                    .iter()
                    .find(|(_, target)| target == canister)
                    .map(|(holder, _)| *holder);
                return true;
            }
            let record = &mut records[*index];
            match *holder {
                Some(holder) if holder == record.pilot => {
                    record.fetched += 1;
                    record.credits_fetched += *credits;
                }
                Some(_) => record.fetched_by_others += 1,
                None => {}
            }
            false
        });
    }
}

fn scored_match_settings(seed: u64) -> MatchSettings {
    MatchSettings {
        ai_count: if stand_in_plays() { 3 } else { 4 },
        seed: Some(seed),
        ..default()
    }
}

fn scored_guard_schedule() -> GuardSchedule {
    std::env::var("KYPER_SCORECARD_GUARDS").map_or(GuardSchedule::Clock, |name| {
        GuardSchedule::parse(&name).expect("KYPER_SCORECARD_GUARDS names a schedule")
    })
}

fn stand_in_plays() -> bool {
    std::env::var_os("KYPER_SCORECARD_PLAYER").is_some()
}

/// A ship on the free loadout at the first player's spawn, flown by a pilot
/// without a temperament ([`Temperament::Balanced`], its column in the scorecard). It has the
/// AI's handicaps, so a player who aims better should do better than it.
fn spawn_stand_in_player(app: &mut App) {
    let config = app.world().resource::<ShipConfig>().clone();
    let ship = spawn_ship(&mut app.world_mut().commands(), &config, PLAYER_SPAWNS[0]);
    app.world_mut()
        .commands()
        .entity(ship)
        .insert((Name::new("Player"), AiPilot::default()));
    app.world_mut().flush();
}

fn look_at_pilots(app: &mut App) -> Vec<(String, PilotLook)> {
    /// As `DARK` in `ai/hiding.rs`.
    const HIDDEN: f32 = 0.7;
    use avian2d::prelude::{Position, SpatialQueryFilter};
    use bevy::ecs::system::RunSystemOnce;
    use kyper_sim::concealment::Surroundings;
    app.world_mut()
        .run_system_once(
            |surroundings: Surroundings,
             pilots: Query<(&Name, &Position, &Clamp), (With<AiPilot>, Without<ShipInactive>)>| {
                pilots
                    .iter()
                    .map(|(name, position, clamp)| {
                        let cover =
                            surroundings.cover(position.0, false, &SpatialQueryFilter::default());
                        let look = PilotLook {
                            at_drill: *clamp != Clamp::Open,
                            hidden: surroundings.config.concealment(&cover, 0.0) >= HIDDEN,
                        };
                        (name.to_string(), look)
                    })
                    .collect::<Vec<_>>()
            },
        )
        .unwrap()
}

fn play_scored_match(seed: u64) -> MatchScore {
    let settings = scored_match_settings(seed);
    let length_secs = settings.duration.as_secs_f64();
    let most_ticks = (length_secs + kyper_sim::match_loop::OUT_LINGER_SECS + 1.0) * 64.0;
    let mut app = match_app(settings);
    app.insert_resource(MegastructureConfig::default());
    app.world_mut().resource_mut::<GuardConfig>().schedule = scored_guard_schedule();
    if stand_in_plays() {
        spawn_stand_in_player(&mut app);
    }
    log_pilot_trouble(&mut app);
    if std::env::var_os("KYPER_SCORECARD_NEXT_RUNS").is_none() {
        app.world_mut().resource_mut::<AiConfig>().next_run = None;
    }
    if let Ok(chance) = std::env::var("KYPER_SCORECARD_RIG_CHANCE") {
        app.world_mut()
            .resource_mut::<AiConfig>()
            .starting_gear
            .mining_rig_chance = chance.parse().unwrap();
    }
    let started = std::time::Instant::now();
    let mut ticks = 0;
    let mut goal_ticks = std::collections::BTreeMap::new();
    let mut goal_ticks_by_pilot: std::collections::HashMap<
        String,
        (Temperament, std::collections::BTreeMap<_, u32>),
    > = Default::default();
    let mut looks_by_pilot: std::collections::HashMap<String, Vec<PilotLook>> = Default::default();
    let mut rigs = RigLog::default();
    let mut operations = OperationLog::default();
    let mut in_play = [0; 3];
    let quarter = (length_secs * 64.0 / 4.0) as u32;
    for _ in 0..most_ticks as u32 {
        app.update();
        if match_state(&app) != MatchState::Running {
            break;
        }
        ticks += 1;
        if let Some(index) = (1..=3).position(|quarters| ticks == quarter * quarters) {
            let mut q = app
                .world_mut()
                .query_filtered::<(), (With<AiPilot>, Without<ShipInactive>)>();
            in_play[index] = q.iter(app.world()).count() as u32;
        }
        let mut q = app
            .world_mut()
            .query_filtered::<(&Name, &AiPilot), Without<ShipInactive>>();
        for (name, pilot) in q.iter(app.world()) {
            let goal = goal_name(pilot.goal);
            *goal_ticks.entry(goal).or_default() += 1;
            let (_, ticks) = goal_ticks_by_pilot
                .entry(name.to_string())
                .or_insert_with(|| (pilot.temperament, Default::default()));
            *ticks.entry(goal).or_default() += 1;
        }
        rigs.update(&mut app, ticks);
        operations.count_thefts(&app);
        if ticks % 32 == 0 {
            operations.look(&mut app);
            for (name, look) in look_at_pilots(&mut app) {
                looks_by_pilot.entry(name).or_default().push(look);
            }
        }
    }
    let elapsed = started.elapsed();
    let results = app
        .world()
        .get_resource::<MatchResults>()
        .expect("the match ended");
    let mut score = MatchScore {
        seed,
        ticks,
        pilots: results.ships.len() as u32,
        credits: 0,
        out: 0,
        by_guards: 0,
        by_rivals: 0,
        by_arena: 0,
        stranded: 0,
        kills: 0,
        rigs: rigs.records,
        operations,
        in_play,
        goal_ticks,
        by_pilot: Vec::new(),
        trouble: app.world().resource::<PilotTrouble>().clone(),
        elapsed,
    };
    for ship in &results.ships {
        score.credits += ship.haul.extracted.substances.credits();
        score.kills += ship.kills;
        let (temperament, goal_ticks) = goal_ticks_by_pilot
            .remove(&ship.name)
            .expect("every pilot was in play");
        score.by_pilot.push(PilotScore {
            temperament,
            credits: ship.haul.extracted.substances.credits(),
            taken_in: gear_worth(&ship.taken_in),
            brought_out: gear_worth(&ship.haul.extracted),
            fate: ship.fate.clone(),
            kills: ship.kills,
            goal_ticks,
            looks: looks_by_pilot.remove(&ship.name).unwrap_or_default(),
        });
        match &ship.fate {
            ShipFate::Extracted => score.out += 1,
            ShipFate::Destroyed {
                by: Some(Killer::Guards),
            } => score.by_guards += 1,
            ShipFate::Destroyed {
                by: Some(Killer::Ship(_)),
            } => score.by_rivals += 1,
            ShipFate::Destroyed { by: None } => score.by_arena += 1,
            ShipFate::Stranded => score.stranded += 1,
            ShipFate::Unknown => unreachable!("a match of only AI ships goes on until all are out"),
        }
    }
    score
}

/// How the Guards' alert stages change extraction: for each stage (and without Guards),
/// over a few seeds, 4 AI ships play 40 s while the Guards build up, then get a hold full
/// of substances, which sends them to evacuate, and play 60 s more. Prints how many substances
/// were banked and how many ships got out. Run with `--ignored --nocapture`, in release.
#[test]
#[ignore]
fn soak_extraction_under_guards() {
    let stages = [
        GuardSchedule::Absent,
        GuardSchedule::Fixed(GuardAlert::Patrol),
        GuardSchedule::Fixed(GuardAlert::Search),
        GuardSchedule::Fixed(GuardAlert::Lockdown),
    ];
    let seeds = [0x6b_7970_6572, 1, 2, 3];
    for schedule in stages {
        let (mut loaded, mut banked, mut out, mut lost, mut shot_down) = (0, 0, 0, 0, 0);
        let mut ticks_spent = Duration::ZERO;
        let mut played = 0u32;
        let mut deaths: std::collections::BTreeMap<(&'static str, bool), u32> = Default::default();
        for seed in seeds {
            let mut app = match_app(MatchSettings {
                ai_count: 4,
                duration: Duration::from_secs(181),
                seed: Some(seed),
                ..default()
            });
            app.world_mut().resource_mut::<GuardConfig>().schedule = schedule;
            log_ai_deaths(&mut app);
            let started = std::time::Instant::now();
            let mut fates: std::collections::HashMap<Entity, Option<u32>> = Default::default();
            // Each transport's last state and position, to tell shot down from warped out.
            let mut transports_seen: std::collections::HashMap<Entity, (TransportState, Vec2)> =
                Default::default();
            let arena = app.world().resource::<ArenaConfig>().clone();
            for tick in 0..64 * 100 {
                if tick == 64 * 40 {
                    let hold_config = app.world().resource::<HoldConfig>().clone();
                    let mut q = app
                        .world_mut()
                        .query_filtered::<&mut Hold, (With<AiPilot>, Without<ShipInactive>)>();
                    for mut hold in q.iter_mut(app.world_mut()) {
                        let room = hold.room_for_substances(&hold_config);
                        loaded += hold.add_substances(brack(room), &hold_config).units();
                    }
                }
                app.update();
                if match_state(&app) != MatchState::Running {
                    break;
                }
                played += 1;
                let mut q = app
                    .world_mut()
                    .query_filtered::<(Entity, &ShipInactive), With<AiPilot>>();
                for (ship, inactive) in q.iter(app.world()) {
                    fates.entry(ship).or_insert(match inactive {
                        ShipInactive::Extracted { banked, .. } => Some(banked.units()),
                        ShipInactive::Destroyed { .. } | ShipInactive::Aboard => None,
                    });
                    if let ShipInactive::Extracted { banked, .. } = inactive {
                        fates.insert(ship, Some(banked.units()));
                    }
                }
                let mut q = app
                    .world_mut()
                    .query::<(Entity, &Transport, &avian2d::prelude::Position)>();
                let now: std::collections::HashMap<Entity, (TransportState, Vec2)> = q
                    .iter(app.world())
                    .map(|(entity, transport, position)| (entity, (transport.state, position.0)))
                    .collect();
                shot_down += transports_seen
                    .iter()
                    .filter(|(entity, (state, position))| {
                        !now.contains_key(entity)
                            && state.is_materialised()
                            && arena.is_inside(ArenaPart::Whole, *position, 2.0)
                    })
                    .count();
                transports_seen = now;
            }
            ticks_spent += started.elapsed();
            for &death in &app.world().resource::<AiDeathLog>().0 {
                *deaths.entry(death).or_default() += 1;
            }
            for fate in fates.values() {
                match fate {
                    Some(units) => {
                        banked += units;
                        out += 1;
                    }
                    None => lost += 1,
                }
            }
        }
        println!(
            "{schedule:?}: {banked} of {loaded} substances banked, {out} ships out, {lost} lost; \
             {shot_down} transports shot down; {:?}/tick",
            ticks_spent / played.max(1)
        );
        println!("  AI ships destroyed (by, transport out): {deaths:?}");
    }
}

/// Who destroyed each AI ship (a Guard, another AI ship, or something else: hazards,
/// impacts, the warp-in), and whether its transport was out then.
#[derive(Resource, Default)]
struct AiDeathLog(Vec<(&'static str, bool)>);

fn log_ai_deaths(app: &mut App) {
    app.init_resource::<AiDeathLog>().add_systems(
        FixedPostUpdate,
        |mut destroyed: MessageReader<kyper_sim::health::Destroyed>,
         ai: Query<(), With<AiPilot>>,
         guards: Query<(), With<GuardShip>>,
         projectiles: Query<&Projectile>,
         transports: Query<&Transport>,
         mut log: ResMut<AiDeathLog>| {
            for event in destroyed.read().filter(|event| ai.contains(event.entity)) {
                let shooter = event
                    .source
                    .map(|source| projectiles.get(source).map_or(source, |p| p.shooter));
                let by = match shooter {
                    Some(shooter) if guards.contains(shooter) => "guard",
                    Some(shooter) if ai.contains(shooter) => "ai",
                    _ => "other",
                };
                let transport_out = transports
                    .iter()
                    .any(|transport| transport.caller == event.entity);
                log.0.push((by, transport_out));
            }
        },
    );
}

// --- Impacts ---------------------------------------------------------------------------

/// `Damage` messages from impacts, collected right after the physics step.
#[derive(Resource, Default)]
struct ImpactLog(Vec<kyper_sim::health::Damage>);

fn log_impacts(app: &mut App) {
    use avian2d::prelude::PhysicsSystems;
    app.init_resource::<ImpactLog>().add_systems(
        FixedPostUpdate,
        (|mut hits: MessageReader<kyper_sim::health::Damage>, mut log: ResMut<ImpactLog>| {
            log.0.extend(hits.read().copied());
        })
        .after(PhysicsSystems::Last),
    );
}

fn impacts_on(app: &App, target: Entity) -> Vec<kyper_sim::health::Damage> {
    app.world()
        .resource::<ImpactLog>()
        .0
        .iter()
        .filter(|hit| hit.target == target)
        .copied()
        .collect()
}

fn mass(app: &App, entity: Entity) -> f32 {
    app.world()
        .get::<avian2d::prelude::ComputedMass>(entity)
        .unwrap()
        .value()
}

fn set_velocity(app: &mut App, entity: Entity, velocity: Vec2) {
    app.world_mut()
        .entity_mut(entity)
        .insert(avian2d::prelude::LinearVelocity(velocity));
}

/// Shield a still ship loses to a rock of `radius` thrown at it at `speed`.
fn shield_lost_to_rock(radius: f32, speed: f32) -> f32 {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, radius + 4.0), radius);
    app.update();
    set_velocity(&mut app, rock, Vec2::new(0.0, -speed));
    for _ in 0..96 {
        app.update();
    }
    100.0 - shield(&app, ship)
}

/// The same closing speed hurts more from a heavier body, by the square root of its mass.
#[test]
fn heavier_bodies_hit_harder() {
    let config = ImpactConfig::default();
    let (small, big) = (
        shield_lost_to_rock(1.0, 14.0),
        shield_lost_to_rock(2.0, 14.0),
    );
    assert!(small > 0.0, "a small rock at 14 m/s hurts");
    let mut app = empty_app();
    let small_rock = spawn_test_asteroid(&mut app, Vec2::ZERO, 1.0);
    let big_rock = spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 2.0);
    app.update();
    let expected = (mass(&app, big_rock) / mass(&app, small_rock)).sqrt();
    assert!(
        (big / small - expected).abs() < 0.1 * expected,
        "ratio {} should be about {expected}",
        big / small
    );
    assert!(small <= config.damage(14.0, mass(&app, small_rock)) + 1e-3);
}

/// Flying into a still rock hurts exactly as much as being hit by it at the same speed.
#[test]
fn flying_into_a_rock_equals_being_hit_by_it() {
    let shield_after = |ship_moves: bool| {
        let mut app = empty_app();
        // Without drag, so the ship flying in still closes at the full 14 m/s.
        app.world_mut().resource_mut::<ShipConfig>().linear_damping = 0.0;
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 6.0), 2.0);
        app.update();
        if ship_moves {
            set_velocity(&mut app, ship, Vec2::new(0.0, 14.0));
        } else {
            set_velocity(&mut app, rock, Vec2::new(0.0, -14.0));
        }
        for _ in 0..96 {
            app.update();
        }
        shield(&app, ship)
    };
    let (flying, hit) = (shield_after(true), shield_after(false));
    assert!(flying < 100.0, "the hit should hurt");
    assert!(
        (flying - hit).abs() < 0.5,
        "flying in: {flying}, being hit: {hit}"
    );
}

/// Slow contact and the drifting field deal nothing.
#[test]
fn slow_contact_and_the_drifting_field_are_harmless() {
    assert_eq!(
        shield_lost_to_rock(4.0, 9.0),
        0.0,
        "9 m/s is below the threshold"
    );

    let mut app = headless_app();
    log_impacts(&mut app);
    for _ in 0..64 * 8 {
        app.update();
    }
    let log = &app.world().resource::<ImpactLog>().0;
    assert!(
        log.is_empty(),
        "drifting rocks shouldn't chip each other: {log:?}"
    );
}

/// A thrown rock sets off a mine and splits an asteroid through the point of impact.
#[test]
fn thrown_rocks_set_off_mines_and_split_asteroids() {
    let mut app = empty_app();
    log_impacts(&mut app);
    let mine = spawn_test_mine(&mut app, Vec2::new(-20.0, 0.0));
    let mine_rock = spawn_test_asteroid(&mut app, Vec2::new(-20.0, -4.0), 1.0);
    let target = spawn_test_asteroid(&mut app, Vec2::new(20.0, 0.0), 1.5);
    let thrown = spawn_test_asteroid(&mut app, Vec2::new(20.0, -6.0), 2.5);
    app.update();
    set_velocity(&mut app, mine_rock, Vec2::new(0.0, 12.0));
    set_velocity(&mut app, thrown, Vec2::new(0.0, 14.0));
    run_until(&mut app, 64, |app| {
        app.world().get_entity(mine).is_err() && app.world().get_entity(target).is_err()
    });
    assert!(
        app.world().get_entity(mine).is_err(),
        "the mine should have gone off"
    );
    assert!(
        app.world().get_entity(target).is_err(),
        "the asteroid should have split"
    );

    let hit = impacts_on(&app, target)[0];
    assert!(
        hit.point.y < 0.0 && hit.point.x.abs() > 19.0,
        "hit on the near side: {:?}",
        hit.point
    );
    assert!(
        hit.direction.y > 0.9,
        "pushed along the throw: {:?}",
        hit.direction
    );
    assert_eq!(hit.source, Some(thrown));
}

/// The medium stock fitting with `bow`.
fn medium_with(bow: Bow) -> Fitting {
    Fitting::new(Spine {
        bow,
        ..Fitting::default().spine().clone()
    })
    .unwrap()
}

/// What a ship with `bow`, facing `+Y`, takes and deals when it flies at `velocity` into
/// what `spawn_target` puts in its way: the first impact damage on each, and both masses.
struct RamTest {
    ship_damage: f32,
    target_damage: f32,
    ship_mass: f32,
}

fn ram_test(bow: Bow, velocity: Vec2, spawn_target: impl FnOnce(&mut App) -> Entity) -> RamTest {
    let mut app = empty_app();
    log_impacts(&mut app);
    app.world_mut().resource_mut::<ShipConfig>().linear_damping = 0.0;
    let ship = spawn_test_ship_of(&mut app, medium_with(bow), Vec2::ZERO);
    let target = spawn_target(&mut app);
    app.update();
    set_velocity(&mut app, ship, velocity);
    run_until(&mut app, 96, |app| {
        !impacts_on(app, ship).is_empty() && !impacts_on(app, target).is_empty()
    });
    let first = |entity| {
        impacts_on(&app, entity)
            .first()
            .map_or(0.0, |hit| hit.amount)
    };
    RamTest {
        ship_damage: first(ship),
        target_damage: first(target),
        ship_mass: mass(&app, ship),
    }
}

fn assert_near(actual: f32, expected: f32, what: &str) {
    assert!(
        (actual - expected).abs() < 0.05 * expected,
        "{what}: {actual}, expected about {expected}"
    );
}

/// A ram bow flown head on into a ship or a rock takes a quarter of what a basic bow does,
/// and deals twice as much (and a bit more, from its weight).
#[test]
fn a_ram_bow_takes_less_and_deals_more_head_on() {
    let config = ImpactConfig::default();
    let targets: [(&str, fn(&mut App) -> Entity); 2] = [
        ("ship", |app| spawn_test_ship(app, Vec2::new(0.0, 6.0))),
        ("rock", |app| {
            spawn_test_asteroid(app, Vec2::new(0.0, 5.0), 2.0)
        }),
    ];
    for (what, spawn_target) in targets {
        let velocity = Vec2::new(0.0, 20.0);
        let basic = ram_test(Bow::Basic, velocity, spawn_target);
        let ram = ram_test(Bow::Ram, velocity, spawn_target);
        assert!(
            basic.ship_damage > 0.0 && basic.target_damage > 0.0,
            "{what}"
        );
        assert_near(
            ram.ship_damage,
            basic.ship_damage * config.ram_bow.taken,
            &format!("{what}: the ram ship's damage"),
        );
        let heavier = (ram.ship_mass / basic.ship_mass).sqrt();
        assert_near(
            ram.target_damage,
            basic.target_damage * config.ram_bow.dealt * heavier,
            &format!("{what}: the {what}'s damage"),
        );
    }
}

/// Rammed at cruise speed, a ship loses its full shield but keeps its hull (the breaking
/// hit doesn't carry over); with its shield down, the same ram destroys it.
#[test]
fn a_ram_at_cruise_speed_breaks_a_shield_and_kills_without_one() {
    for shield_up in [true, false] {
        let mut app = empty_app();
        log_impacts(&mut app);
        app.world_mut().resource_mut::<ShipConfig>().linear_damping = 0.0;
        let rammer = spawn_test_ship_of(&mut app, medium_with(Bow::Ram), Vec2::ZERO);
        let rammed = spawn_test_ship(&mut app, Vec2::new(0.0, 6.0));
        app.update();
        if !shield_up {
            app.world_mut().get_mut::<Shield>(rammed).unwrap().charge = 0.0;
        }
        let max_shield = shield(&app, rammer);
        let whole = health(&app, rammed);
        set_velocity(&mut app, rammer, Vec2::new(0.0, 20.0));
        run_until(&mut app, 96, |app| !impacts_on(app, rammed).is_empty());
        app.update(); // damage is applied the tick after the impact

        let destroyed = app.world().get::<ShipInactive>(rammed).is_some();
        assert_eq!(shield(&app, rammed), 0.0, "shield up: {shield_up}");
        assert_eq!(destroyed, !shield_up, "shield up: {shield_up}");
        if shield_up {
            assert_eq!(health(&app, rammed), whole, "the hull is unhurt");
        }
        let left = shield(&app, rammer);
        assert!(left > 0.75 * max_shield, "costs the rammer little: {left}");
    }
}

/// A hit on a ram ship's side counts as on any other ship's.
#[test]
fn a_hit_on_a_ram_ships_side_is_plain() {
    // The still ship is the one with the bow under test; a basic one flies into its side.
    let side_hit = |bow: Bow| {
        let mut app = empty_app();
        log_impacts(&mut app);
        app.world_mut().resource_mut::<ShipConfig>().linear_damping = 0.0;
        let still = spawn_test_ship_of(&mut app, medium_with(bow), Vec2::ZERO);
        let flying = spawn_test_ship(&mut app, Vec2::new(-5.0, 0.0));
        app.update();
        set_velocity(&mut app, flying, Vec2::new(20.0, 0.0));
        run_until(&mut app, 96, |app| !impacts_on(app, still).is_empty());
        impacts_on(&app, still)[0].amount
    };
    let (basic, ram) = (side_hit(Bow::Basic), side_hit(Bow::Ram));
    assert!(basic > 0.0);
    assert_near(ram, basic, "the side hit on the ram ship");
}

/// Hits by a towed rock, and by one released a moment ago, are credited to the ship that
/// threw it; the record expires a few seconds after release.
#[test]
fn hurled_rocks_are_credited_to_the_thrower() {
    let mut app = empty_app();
    log_impacts(&mut app);
    let thrower = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 5.0), 1.0);
    let victim = spawn_test_ship(&mut app, Vec2::new(0.0, 25.0));
    app.update();
    app.world_mut().entity_mut(thrower).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        ..default()
    });
    app.update();
    app.update();
    app.world_mut()
        .entity_mut(thrower)
        .insert(ShipInput::default());
    app.update();
    assert!(
        matches!(
            app.world().get::<TractorBeam>(thrower),
            Some(TractorBeam::Idle)
        ),
        "released"
    );
    assert_eq!(
        app.world()
            .get::<ThrownBy>(rock)
            .map(|thrown| thrown.holder),
        Some(thrower)
    );

    set_velocity(&mut app, rock, Vec2::new(0.0, 15.0));
    run_until(&mut app, 128, |app| !impacts_on(app, victim).is_empty());
    let hits = impacts_on(&app, victim);
    assert!(!hits.is_empty(), "the rock should hit the victim");
    assert_eq!(hits[0].source, Some(thrower), "credit goes to the thrower");

    let credit_ticks = app.world().resource::<BeamConfig>().throw_credit_ticks;
    for _ in 0..credit_ticks {
        app.update();
    }
    assert!(
        app.world().get::<ThrownBy>(rock).is_none(),
        "the record expires"
    );
}

// --- Hazards -----------------------------------------------------------------------------

fn spawn_test_mine(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<MineConfig>().clone();
    app.world_mut()
        .spawn(kyper_sim::mine::mine_bundle(
            &config,
            MineKind::Field,
            position,
        ))
        .id()
}

fn health(app: &App, entity: Entity) -> f32 {
    app.world().get::<Health>(entity).unwrap().current
}

/// A ship flying at a mine arms it and is caught in the blast. Of two ships parked just
/// outside the trigger radius, the one in the open is hurt and pushed away, the one
/// behind a rock isn't; the rock takes the hit instead.
#[test]
fn mine_hits_the_ship_flying_in_and_rocks_give_cover() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let mine = spawn_test_mine(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(3.5, 0.0), 1.8);
    let careless = spawn_test_ship(&mut app, Vec2::new(-8.0, 0.0));
    let open = spawn_test_ship(&mut app, Vec2::new(0.0, -6.0));
    let covered = spawn_test_ship(&mut app, Vec2::new(6.5, 0.0));
    app.update();
    let rock_health = health(&app, rock);
    app.world_mut()
        .entity_mut(careless)
        .insert(LinearVelocity(Vec2::new(4.0, 0.0)));

    run_until(&mut app, 128, |app| app.world().get_entity(mine).is_err());
    assert!(
        app.world().get_entity(mine).is_err(),
        "the mine should have gone off"
    );
    let open_velocity = app.world().get::<LinearVelocity>(open).unwrap().0;
    app.update(); // damage is applied the tick after the blast
    assert!(
        shield(&app, careless) < 60.0,
        "the ship flying in should be badly hurt: {}",
        shield(&app, careless)
    );
    assert!(
        shield(&app, open) < 100.0,
        "the ship in the open should be hurt"
    );
    assert!(
        open_velocity.y < -0.5,
        "the ship in the open should be pushed away: {open_velocity}"
    );
    assert_eq!(
        shield(&app, covered),
        100.0,
        "the ship behind the rock should be unharmed"
    );
    let rock_now = app.world().get::<Health>(rock).map_or(0.0, |h| h.current);
    assert!(rock_now < rock_health, "the rock should take the hit");
}

/// In a rock's shadow, a mine is hidden while it settles; once live, its warning light
/// gives it away.
#[test]
fn a_live_mine_shows_in_the_dark() {
    let (mut app, observer, ship) = visibility_scene();
    app.world_mut().despawn(ship);
    let mine = spawn_test_mine(&mut app, Vec2::new(4.0, 0.0));
    let live_tick = app.world().resource::<SimTick>().0 + 10;
    app.world_mut()
        .entity_mut(mine)
        .insert(Mine::Settling { live_tick });
    app.update();
    app.update();
    assert!(!sees(&app, observer, mine), "it has no light yet");
    run_until(&mut app, 32, |app| sees(app, observer, mine));
    assert!(sees(&app, observer, mine), "its light gives it away");
}

/// A mine takes its full delay to go off, and a fast ship gets clear in time.
#[test]
fn fast_ship_outruns_a_mine() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    let mine = spawn_test_mine(&mut app, Vec2::new(0.0, 2.5));
    let ship = spawn_test_ship(&mut app, Vec2::new(-6.0, 0.0));
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(LinearVelocity(Vec2::new(25.0, 0.0)));
    let armed = |app: &mut App| matches!(app.world().get::<Mine>(mine), Some(Mine::Armed { .. }));
    run_until(&mut app, 32, armed);
    assert!(armed(&mut app), "the pass should arm the mine");
    run_until(&mut app, 128, |app| app.world().get_entity(mine).is_err());
    app.update();
    assert_eq!(
        shield(&app, ship),
        100.0,
        "the fast ship should be out of reach"
    );
}

/// Shooting a mine sets it off, and its blast sets off the next one.
#[test]
fn shot_mine_sets_off_its_neighbour() {
    let mut app = empty_app();
    let shot = spawn_test_mine(&mut app, Vec2::new(0.0, 15.0));
    let neighbour = spawn_test_mine(&mut app, Vec2::new(4.5, 15.0));
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        ..default()
    });
    run_until(&mut app, 64, |app| app.world().get_entity(shot).is_err());
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    assert!(
        app.world().get_entity(shot).is_err(),
        "the shot mine should go off"
    );
    assert_eq!(
        app.world().get::<Mine>(neighbour),
        Some(&Mine::Idle),
        "nothing armed the neighbour"
    );
    for _ in 0..4 {
        app.update();
    }
    assert!(
        app.world().get_entity(neighbour).is_err(),
        "the blast should set off the neighbour"
    );
    assert_eq!(shield(&app, ship), 100.0, "the shooter is out of reach");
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

fn spawn_test_seeker(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<SeekerConfig>().clone();
    app.world_mut()
        .spawn(kyper_sim::seeker::seeker_bundle(&config, position))
        .id()
}

/// Star towards +X, a rock at (10, 0) shades a dark ship at (4, 0) (as in
/// `visibility_scene`). The seeker sees the lit ship in the open, though it is further
/// away, hunts it down and blows up on it.
#[test]
fn seeker_hunts_a_lit_ship_and_ignores_a_dark_one_in_shadow() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    let dark = spawn_test_ship(&mut app, Vec2::new(4.0, 0.0));
    let lit = spawn_test_ship(&mut app, Vec2::new(-16.0, 16.0));
    let seeker = spawn_test_seeker(&mut app, Vec2::new(4.0, 16.0));
    for _ in 0..3 {
        app.update();
    }
    assert!(
        !sees(&app, seeker, dark),
        "the dark ship hides in the shadow"
    );
    assert!(
        matches!(app.world().get::<Seeker>(seeker), Some(Seeker::Hunting { target, .. }) if *target == lit),
        "the seeker should hunt the lit ship: {:?}",
        app.world().get::<Seeker>(seeker)
    );
    run_until(&mut app, 256, |app| app.world().get_entity(seeker).is_err());
    assert!(
        app.world().get_entity(seeker).is_err(),
        "the seeker should reach the lit ship and explode"
    );
    app.update(); // damage is applied the tick after the blast
    assert!(
        shield(&app, lit) < 70.0,
        "the lit ship should be hit: {}",
        shield(&app, lit)
    );
    assert_eq!(
        shield(&app, dark),
        100.0,
        "the dark ship should be untouched"
    );
}

/// A drifting seeker can't see a ship behind a rock, but hears it thrust hard and searches
/// where it heard it. Easing along makes no noise.
#[test]
fn seeker_searches_where_it_hears_a_ship_it_cannot_see() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    let ship = spawn_test_ship(&mut app, Vec2::new(4.0, 0.0));
    let seeker = spawn_test_seeker(&mut app, Vec2::new(24.0, 0.0));
    let state = |app: &App| *app.world().get::<Seeker>(seeker).unwrap();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::NEG_X * 0.5,
        },
        ..default()
    });
    for _ in 0..16 {
        app.update();
    }
    assert!(
        matches!(state(&app), Seeker::Drifting { .. }),
        "easing along is quiet: {:?}",
        state(&app)
    );

    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::NEG_X,
        },
        ..default()
    });
    run_until(&mut app, 8, |app| {
        matches!(state(app), Seeker::Searching { .. })
    });
    let Seeker::Searching { point, .. } = state(&app) else {
        panic!("should search: {:?}", state(&app))
    };
    assert!(
        point.distance(pos(&app, ship)) < 2.0,
        "searches where it heard the ship: {point}"
    );
    assert!(!sees(&app, seeker, ship), "the ship is heard, not seen");
}

/// Once its fuel is gone, a seeker stops thrusting and stays a dud.
#[test]
fn seeker_gives_up_when_out_of_fuel() {
    use avian2d::prelude::LinearVelocity;
    let mut app = empty_app();
    app.world_mut().resource_mut::<SeekerConfig>().fuel_ticks = 32;
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let seeker = spawn_test_seeker(&mut app, Vec2::new(0.0, 28.0));
    app.update();
    // Flying away, faster than the seeker gets on 0.5 s of fuel.
    app.world_mut()
        .entity_mut(ship)
        .insert(LinearVelocity(Vec2::new(0.0, -10.0)));
    let spent = |app: &mut App| app.world().get::<Seeker>(seeker) == Some(&Seeker::Spent);
    run_until(&mut app, 64, spent);
    assert!(
        spent(&mut app),
        "the seeker should run out of fuel: {:?}",
        app.world().get::<Seeker>(seeker)
    );
    let velocity = app.world().get::<LinearVelocity>(seeker).unwrap().0;
    assert!(
        velocity.y < -3.0,
        "the seeker should have chased the ship: {velocity}"
    );
    for _ in 0..64 {
        app.update();
    }
    assert!(spent(&mut app), "a spent seeker should stay spent");
    let drift = app.world().get::<LinearVelocity>(seeker).unwrap().0;
    assert!(
        drift.distance(velocity) < 0.01,
        "a spent seeker should not thrust: {velocity} -> {drift}"
    );
    assert_eq!(shield(&app, ship), 100.0, "the ship should get away");
}

/// A hunting seeker keeps a target that gets beyond its acquire range for as long as it
/// sees it, out to its sight range; farther away, it loses it and searches.
#[test]
fn a_hunting_seeker_keeps_its_target_out_to_its_sight_range() {
    let mut app = empty_app();
    let config = app.world().resource::<SeekerConfig>().clone();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -20.0));
    let seeker = spawn_test_seeker(&mut app, Vec2::ZERO);
    let state = |app: &App| *app.world().get::<Seeker>(seeker).unwrap();
    for _ in 0..3 {
        app.update();
    }
    assert!(
        matches!(state(&app), Seeker::Hunting { target, .. } if target == ship),
        "{:?}",
        state(&app)
    );

    let keep = (config.acquire_range + config.sight_range) * 0.5;
    let to = pos(&app, seeker) + Vec2::NEG_Y * keep;
    teleport(&mut app, ship, to);
    assert!(
        matches!(state(&app), Seeker::Hunting { target, .. } if target == ship),
        "kept: {:?}",
        state(&app)
    );

    let to = pos(&app, seeker) + Vec2::NEG_Y * (config.sight_range + 5.0);
    teleport(&mut app, ship, to);
    assert!(!sees(&app, seeker, ship), "beyond its sight range");
    assert!(
        matches!(state(&app), Seeker::Searching { .. }),
        "lost: {:?}",
        state(&app)
    );
}

/// Hiding in a rock's shadow makes a hunting seeker search where it lost the ship; slipping
/// away from there shakes it off.
#[test]
fn hiding_and_slipping_away_shakes_off_a_seeker() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    let ship = spawn_test_ship(&mut app, Vec2::new(4.0, -8.0));
    let seeker = spawn_test_seeker(&mut app, Vec2::new(4.0, 18.0));
    for _ in 0..3 {
        app.update();
    }
    assert!(matches!(
        app.world().get::<Seeker>(seeker),
        Some(Seeker::Hunting { .. })
    ));
    teleport(&mut app, ship, Vec2::new(4.0, 0.0));
    let state = |app: &App| *app.world().get::<Seeker>(seeker).unwrap();
    let Seeker::Searching { point, .. } = state(&app) else {
        panic!(
            "the seeker should search where it lost the ship: {:?}",
            state(&app)
        )
    };
    assert!(point.distance(Vec2::new(4.0, 0.0)) < 1.0, "{point}");

    // Well out of its range by the time it gets there.
    teleport(&mut app, ship, Vec2::new(4.0, -60.0));
    run_until(&mut app, 256, |app| {
        !matches!(state(app), Seeker::Searching { .. })
    });
    assert!(
        matches!(state(&app), Seeker::Drifting { .. }),
        "the seeker should give up: {:?}",
        state(&app)
    );
    assert_eq!(shield(&app, ship), 100.0);
}

/// A seeker that hunts a ship behind a rock flies into the rock and explodes there; the
/// rock takes the blast.
#[test]
fn seeker_explodes_on_a_rock_in_its_way() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(4.0, 0.0), 1.5);
    // Within sensor range, so it sees the ship through the rock.
    let seeker = spawn_test_seeker(&mut app, Vec2::new(7.5, 0.0));
    app.update();
    let rock_health = health(&app, rock);
    run_until(&mut app, 128, |app| app.world().get_entity(seeker).is_err());
    assert!(
        app.world().get_entity(seeker).is_err(),
        "the seeker should hit the rock"
    );
    app.update();
    let rock_now = app.world().get::<Health>(rock).map_or(0.0, |h| h.current);
    assert!(rock_now < rock_health, "the rock should take the blast");
    assert_eq!(shield(&app, ship), 100.0, "the rock should shield the ship");
}

fn spawn_test_grappler(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<GrapplerConfig>().clone();
    app.world_mut()
        .spawn(kyper_sim::grappler::grappler_bundle(&config, position))
        .id()
}

fn grappler(app: &App, drone: Entity) -> Grappler {
    *app.world().get::<Grappler>(drone).unwrap()
}

/// A grappler latches its beam onto a ship it sees. A rock pushed into the line of sight
/// breaks the beam, and the drone backs off, then comes back for another go.
#[test]
fn grappler_latches_onto_a_seen_ship_and_a_rock_breaks_the_beam() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let drone = spawn_test_grappler(&mut app, Vec2::new(0.0, 12.0));
    let reeling = |app: &mut App| grappler(app, drone) == Grappler::Reeling { target: ship };
    run_until(&mut app, 32, reeling);
    assert!(
        reeling(&mut app),
        "the grappler should latch on: {:?}",
        grappler(&app, drone)
    );
    assert!(
        matches!(app.world().get::<TractorBeam>(drone), Some(TractorBeam::Attached { target, .. }) if *target == ship),
        "its beam should hold the ship: {:?}",
        app.world().get::<TractorBeam>(drone)
    );

    let between = (pos(&app, ship) + pos(&app, drone)) / 2.0;
    spawn_test_asteroid(&mut app, between, 0.6);
    let retreating = |app: &mut App| matches!(grappler(app, drone), Grappler::Retreating { target, .. } if target == ship);
    run_until(&mut app, 8, retreating);
    assert!(
        retreating(&mut app),
        "the rock should break the beam: {:?}",
        grappler(&app, drone)
    );
    assert!(!matches!(
        app.world().get::<TractorBeam>(drone),
        Some(TractorBeam::Attached { .. })
    ));

    let retreat_ticks = app.world().resource::<GrapplerConfig>().retreat_ticks;
    run_until(&mut app, retreat_ticks + 8, |app| !retreating(app));
    assert!(
        matches!(
            grappler(&app, drone),
            Grappler::Drifting | Grappler::Approaching { .. }
        ),
        "the grappler should look for a ship again: {:?}",
        grappler(&app, drone)
    );
}

/// A grappler that loses its target in a rock's shadow flies to where it lost it, and
/// finds it there by its sensor.
#[test]
fn grappler_searches_where_it_lost_a_ship() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
    let ship = spawn_test_ship(&mut app, Vec2::new(4.0, -8.0));
    let drone = spawn_test_grappler(&mut app, Vec2::new(4.0, 18.0));
    app.update();
    app.update();
    assert_eq!(
        grappler(&app, drone),
        Grappler::Approaching { target: ship }
    );
    teleport(&mut app, ship, Vec2::new(4.0, 0.0));
    let Grappler::Searching { point, .. } = grappler(&app, drone) else {
        panic!("the grappler should search: {:?}", grappler(&app, drone))
    };
    assert!(point.distance(Vec2::new(4.0, 0.0)) < 1.0, "{point}");
    run_until(&mut app, 64 * 4, |app| {
        grappler(app, drone) == Grappler::Approaching { target: ship }
    });
    assert_eq!(
        grappler(&app, drone),
        Grappler::Approaching { target: ship },
        "it should find the ship again"
    );
}

/// Once latched on, a grappler drags a ship that doesn't fight back into the nearest rock.
/// The drone stops short of the rock, so it survives.
#[test]
fn grappler_drags_a_ship_towards_the_nearest_rock() {
    let mut app = empty_app();
    let rock_at = Vec2::new(-20.0, 0.0);
    spawn_test_asteroid(&mut app, rock_at, 2.0);
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let drone = spawn_test_grappler(&mut app, Vec2::new(0.0, 12.0));
    run_until(&mut app, 256, |app| pos(app, ship).distance(rock_at) < 5.0);
    let distance = pos(&app, ship).distance(rock_at);
    assert!(
        distance < 5.0,
        "the ship should be dragged to the rock: {distance}, {:?}",
        grappler(&app, drone)
    );
    for _ in 0..64 {
        app.update();
    }
    assert!(
        app.world().get_entity(drone).is_ok(),
        "the grappler should not wreck itself on the rock"
    );
}

/// Two cannon shots bring a grappler down.
#[test]
fn two_shots_destroy_a_grappler() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let drone = spawn_test_grappler(&mut app, Vec2::new(0.0, 25.0));
    fit_weapon(&mut app, ship, WeaponKind::Cannon);
    app.update();
    let shoot = |app: &mut App| {
        app.world_mut().entity_mut(ship).insert(ShipInput {
            fire: true,
            ..default()
        });
        app.update();
        app.world_mut()
            .entity_mut(ship)
            .insert(ShipInput::default());
    };
    let whole = health(&app, drone);
    shoot(&mut app);
    run_until(&mut app, 64, |app| health(app, drone) < whole);
    // Nothing else of the first shot hits it.
    run_ticks(&mut app, 16);
    assert!(app.world().get_entity(drone).is_ok(), "one isn't enough");
    shoot(&mut app);
    run_until(&mut app, 64, |app| app.world().get_entity(drone).is_err());
}

/// The break-ups there are, oldest first.
fn breakups(app: &mut App) -> Vec<(Breakup, Vec2)> {
    let world = app.world_mut();
    let mut found: Vec<_> = world
        .query::<(Entity, &Breakup, &avian2d::prelude::Position)>()
        .iter(world)
        .map(|(entity, breakup, position)| (entity, *breakup, position.0))
        .collect();
    found.sort_by_key(|(entity, ..)| *entity);
    found
        .into_iter()
        .map(|(_, breakup, at)| (breakup, at))
        .collect()
}

/// The one entity there is with `C`.
fn only<C: Component>(app: &mut App) -> Entity {
    let world = app.world_mut();
    world
        .query_filtered::<Entity, With<C>>()
        .single(world)
        .expect("one of them")
}

/// A drone shot down leaves one break-up where it was, with its motion and size, and that is
/// gone again soon.
#[test]
fn a_drone_shot_down_breaks_up_once() {
    let mut app = empty_app();
    let at = Vec2::new(0.0, 25.0);
    let velocity = Vec2::new(3.0, -1.0);
    let drone = spawn_test_grappler(&mut app, at);
    app.world_mut()
        .entity_mut(drone)
        .insert(avian2d::prelude::LinearVelocity(velocity));
    app.update();
    assert!(breakups(&mut app).is_empty(), "nothing broke yet");
    // Two killing hits at once break it once.
    hit(&mut app, drone, 1000.0);
    hit(&mut app, drone, 1000.0);
    app.update();
    assert!(app.world().get_entity(drone).is_err());
    let broken = breakups(&mut app);
    assert_eq!(broken.len(), 1);
    let (breakup, spot) = broken[0];
    assert_eq!(breakup.of, Breakable::Grappler);
    assert!(spot.distance(at) < 0.2, "{spot}");
    assert!(breakup.velocity.distance(velocity) < 0.1, "{breakup:?}");
    let radius = app.world().resource::<GrapplerConfig>().radius;
    assert!((breakup.radius - radius).abs() < 0.01, "{breakup:?}");

    for _ in 0..=kyper_sim::breakup::BREAKUP_TICKS {
        app.update();
    }
    assert!(breakups(&mut app).is_empty());
}

/// Each kind breaks up as what it is; what explodes doesn't get a break-up on top.
#[test]
fn everything_small_breaks_up_as_what_it_is_unless_it_explodes() {
    use kyper_sim::mine::mine_bundle;
    use kyper_sim::seeker::seeker_bundle;
    let mut app = empty_app();
    let owner = spawn_test_ship(&mut app, Vec2::new(0.0, -60.0));
    let (nest, scavenger) = spawn_test_nest(&mut app, Vec2::new(0.0, 30.0));
    let guards = app.world().resource::<GuardConfig>().clone();
    let scout = app
        .world_mut()
        .spawn(guard_scout_bundle(
            &guards,
            Vec2::new(40.0, 0.0),
            Dir2::X,
            Vec2::new(60.0, 0.0),
        ))
        .id();
    let guard_probe = spawn_guard_probe(
        &mut app.world_mut().commands(),
        &guards,
        Vec2::new(-40.0, 0.0),
        0,
    );
    app.world_mut().flush();
    give_items(&mut app, owner, ItemKind::Decoy, 1);
    give_items(&mut app, owner, ItemKind::BasicProbe, 1);
    launch_item(&mut app, owner, ItemKind::Decoy, Vec2::NEG_X);
    launch_item(&mut app, owner, ItemKind::BasicProbe, Vec2::X);
    let decoy = only::<Decoy>(&mut app);
    let probe = only::<Probe>(&mut app);
    let rigs = app.world().resource::<RigConfig>().clone();
    let rig = app
        .world_mut()
        .spawn((
            Rig::default(),
            Breakable::Rig(RigKind::Mining),
            Machine {
                kind: MachineKind::Rig(RigKind::Mining),
                owner: Owner::Ship(Name::new("Ship")),
                state: MachineState::Loose,
            },
            kyper_sim::machine::machine_physics(&rigs.mining.body),
            Health::new(rigs.mining.body.max_health),
            avian2d::prelude::Position(Vec2::new(-20.0, 20.0)),
        ))
        .id();
    app.update();
    for (target, kind) in [
        (nest, Breakable::Nest),
        (scavenger, Breakable::Scavenger),
        (scout, Breakable::GuardScout),
        (guard_probe, Breakable::GuardProbe),
        (decoy, Breakable::Decoy),
        (probe, Breakable::Probe),
        (rig, Breakable::Rig(RigKind::Mining)),
    ] {
        let before = breakups(&mut app).len();
        hit(&mut app, target, 1000.0);
        app.update();
        let broken = breakups(&mut app);
        assert_eq!(broken.len(), before + 1, "{kind:?}");
        assert!(broken.iter().any(|(breakup, _)| breakup.of == kind));
    }
    let before = breakups(&mut app).len();
    let mines = app.world().resource::<MineConfig>().clone();
    let seekers = app.world().resource::<SeekerConfig>().clone();
    let mine = app
        .world_mut()
        .spawn(mine_bundle(&mines, MineKind::Field, Vec2::new(-20.0, 40.0)))
        .id();
    let seeker = app
        .world_mut()
        .spawn(seeker_bundle(&seekers, Vec2::new(20.0, 40.0)))
        .id();
    app.update();
    hit(&mut app, mine, 1000.0);
    hit(&mut app, seeker, 1000.0);
    app.update();
    assert!(app.world().get_entity(mine).is_err());
    assert!(app.world().get_entity(seeker).is_err());
    assert!(breakups(&mut app).len() <= before);
}

/// What goes without being destroyed leaves no break-up: a flat battery, or the match's end.
#[test]
fn nothing_breaks_up_by_just_going() {
    let mut app = empty_app();
    let owner = spawn_test_ship(&mut app, Vec2::ZERO);
    spawn_test_grappler(&mut app, Vec2::new(0.0, 80.0));
    app.world_mut().resource_mut::<DecoyConfig>().battery_ticks = 10;
    give_items(&mut app, owner, ItemKind::Decoy, 1);
    launch_item(&mut app, owner, ItemKind::Decoy, Vec2::NEG_X);
    let decoy = only::<Decoy>(&mut app);
    for _ in 0..12 {
        app.update();
        assert!(breakups(&mut app).is_empty());
    }
    assert!(
        app.world().get_entity(decoy).is_err(),
        "its battery is flat"
    );

    app.world_mut()
        .resource_mut::<NextState<MatchState>>()
        .set(MatchState::Idle);
    for _ in 0..3 {
        app.update();
        assert!(breakups(&mut app).is_empty());
    }
}

fn spawn_test_nest(app: &mut App, position: Vec2) -> (Entity, Entity) {
    use kyper_sim::{scavenger::nest_bundle, tug::tug_bundle};
    let tug_config = app.world().resource::<TugConfig>().clone();
    let config = app.world().resource::<ScavengerConfig>().clone();
    let nest = app.world_mut().spawn(nest_bundle(&config, position)).id();
    let drone = app
        .world_mut()
        .spawn(tug_bundle(
            &tug_config,
            TugKind::Scavenger,
            nest,
            position + Vec2::new(0.0, 4.0),
        ))
        .id();
    (nest, drone)
}

fn task(app: &App, drone: Entity) -> TugTask {
    app.world().get::<Tug>(drone).unwrap().task
}

fn nest_units(app: &App, nest: Entity) -> u32 {
    app.world().get::<Nest>(nest).unwrap().substances.units()
}

/// A scavenger tows a canister left alone home, where its substances go into the nest's
/// store.
#[test]
fn scavenger_brings_an_unattended_canister_to_its_nest() {
    let mut app = empty_app();
    let (nest, drone) = spawn_test_nest(&mut app, Vec2::ZERO);
    spawn_test_ship(&mut app, Vec2::new(0.0, -70.0));
    let canister = spawn_loose_canister(&mut app, Vec2::new(-25.0, 4.0), 6);
    let start_units = nest_units(&app, nest);

    run_until(&mut app, 64 * 15, |app| {
        app.world().get_entity(canister).is_err()
    });
    assert!(
        app.world().get_entity(canister).is_err(),
        "the canister should be delivered: {:?} at {}",
        task(&app, drone),
        pos(&app, canister),
    );
    assert_eq!(nest_units(&app, nest), start_units + 6);
    assert_eq!(task(&app, drone), TugTask::Waiting);
}

/// A ship that beams a scavenger's load makes it let go and keeps the load.
#[test]
fn a_ship_beams_the_load_away_from_a_scavenger() {
    let mut app = empty_app();
    let (_, drone) = spawn_test_nest(&mut app, Vec2::ZERO);
    let canister = {
        use kyper_sim::canister::canister_physics;
        let config = app.world().resource::<CanisterConfig>().clone();
        let position = Vec2::new(20.0, 0.0);
        app.world_mut()
            .spawn((
                Canister::unowned(brack(4)),
                canister_physics(&config),
                Health::new(config.max_health),
                avian2d::prelude::Position(position),
                Transform::from_translation(position.extend(0.0)),
            ))
            .id()
    };
    let towing = |app: &mut App| task(app, drone).load() == Some(canister);
    run_until(&mut app, 64 * 4, towing);
    assert!(
        towing(&mut app),
        "the drone should latch on: {:?}",
        task(&app, drone)
    );

    let ship_at = pos(&app, canister) + Vec2::new(0.0, -10.0);
    let ship = spawn_test_ship(&mut app, ship_at);
    let aim = pos(&app, canister) - ship_at;
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim,
        ..default()
    });
    let let_go = |app: &mut App| task(app, drone).load() != Some(canister);
    run_until(&mut app, 16, let_go);
    assert!(
        matches!(app.world().get::<TractorBeam>(ship), Some(TractorBeam::Attached { target, .. }) if *target == canister),
        "the ship should hold the canister: {:?}",
        app.world().get::<TractorBeam>(ship)
    );
    for _ in 0..32 {
        app.update();
    }
    assert_eq!(
        task(&app, drone),
        TugTask::Waiting,
        "the drone should let go and leave the canister alone"
    );
    assert!(!matches!(
        app.world().get::<TractorBeam>(drone),
        Some(TractorBeam::Attached { .. })
    ));
}

/// Shooting a nest open spills its store as pickups.
#[test]
fn destroying_a_nest_spills_its_store() {
    let mut app = empty_app();
    let (nest, _) = spawn_test_nest(&mut app, Vec2::new(0.0, 30.0));
    app.world_mut().get_mut::<Nest>(nest).unwrap().substances = brack(17);
    app.update();
    hit(&mut app, nest, 1000.0);
    for _ in 0..2 {
        app.update();
    }
    assert!(
        app.world().get_entity(nest).is_err(),
        "the nest should be destroyed"
    );
    assert_eq!(loose_units(&mut app), 17);
}

// --- Items -----------------------------------------------------------------------------

fn give_items(app: &mut App, ship: Entity, kind: ItemKind, count: u32) {
    let config = app.world().resource::<HoldConfig>().clone();
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    for _ in 0..count {
        assert!(hold.add(Thing::Item(kind), &config));
    }
}

fn item_count(app: &App, ship: Entity, kind: ItemKind) -> u32 {
    app.world().get::<Hold>(ship).unwrap().count(kind)
}

fn item_use(app: &App, ship: Entity) -> ItemUse {
    *app.world().get::<ItemUse>(ship).unwrap()
}

fn press_use(app: &mut App, ship: Entity, kind: ItemKind) {
    app.world_mut().entity_mut(ship).insert(ShipInput {
        use_item: Some(kind),
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
}

fn use_ticks(app: &App) -> u32 {
    app.world().resource::<ItemConfig>().use_ticks
}

#[test]
fn shield_charge_refills_a_broken_shield_after_a_second() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::ShieldCharge, 1);
    hit(&mut app, ship, 1000.0);
    app.update();
    assert_eq!(shield(&app, ship), 0.0, "the shield should be broken");
    // Let the break's exposure run out, so only the item use exposes the ship.
    for _ in 0..app.world().resource::<LightConfig>().exposure_ticks {
        app.update();
    }

    press_use(&mut app, ship, ItemKind::ShieldCharge);
    for _ in 0..use_ticks(&app) / 2 {
        app.update();
    }
    assert!(matches!(
        item_use(&app, ship),
        ItemUse::Using {
            kind: ItemKind::ShieldCharge,
            ..
        }
    ));
    let tick = app.world().resource::<SimTick>().0;
    assert!(
        app.world().get::<Exposure>(ship).unwrap().until_tick > tick,
        "using an item should expose the ship"
    );
    // Damage doesn't interrupt the use.
    hit(&mut app, ship, 5.0);
    app.update();
    assert!(matches!(item_use(&app, ship), ItemUse::Using { .. }));
    assert_eq!(shield(&app, ship), 0.0);
    assert_eq!(
        item_count(&app, ship, ItemKind::ShieldCharge),
        1,
        "used up only once done"
    );

    for _ in 0..use_ticks(&app) / 2 {
        app.update();
    }
    assert_eq!(item_use(&app, ship), ItemUse::Idle);
    assert_eq!(
        shield(&app, ship),
        app.world().resource::<ItemConfig>().shield_charge_amount
    );
    assert_eq!(item_count(&app, ship, ItemKind::ShieldCharge), 0);
}

#[test]
fn repair_kit_mends_the_main_parts() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::RepairKit, 1);
    hit(&mut app, ship, 1000.0);
    app.update();
    hit(&mut app, ship, 20.0);
    app.update();
    let max = main_strength(&app, ship);
    assert_eq!(health(&app, ship), max - 20.0);

    press_use(&mut app, ship, ItemKind::RepairKit);
    for _ in 0..use_ticks(&app) {
        app.update();
    }
    assert_eq!(health(&app, ship), max);
    assert_eq!(shield(&app, ship), 0.0, "a kit mends the parts only");
    assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 0);
}

fn warp_beacon_ticks(app: &App) -> u32 {
    app.world().resource::<ItemConfig>().warp_beacon_ticks
}

/// A warp beacon takes the ship out where it is, hits or not, with what a transport would have
/// taken out. An AI pilot comes back with the free loadout.
#[test]
fn a_warp_beacon_takes_the_ship_out_on_the_spot() {
    let mut app = empty_app();
    let ship = spawn_outfitted_ship(&mut app, Vec2::new(3.0, -5.0));
    give_items(&mut app, ship, ItemKind::WarpBeacon, 1);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(7));

    press_use(&mut app, ship, ItemKind::WarpBeacon);
    for _ in 0..warp_beacon_ticks(&app) / 2 {
        app.update();
    }
    let now = *app.world().resource::<SimTick>();
    let ears = pos(&app, ship) + Vec2::X * 75.0;
    let listener = app.world_mut().spawn_empty().id();
    let heard = app.world().resource::<Noises>().heard_last_tick(
        listener,
        ears,
        &Sight::default(),
        SimTick(now.0 + 1),
    );
    assert_eq!(heard.map(|noise| noise.source), Some(ship), "heard afar");
    assert!(app.world().get::<Exposure>(ship).unwrap().until_tick > now.0);
    hit(&mut app, ship, 5.0);
    for _ in 0..warp_beacon_ticks(&app) / 2 - 2 {
        app.update();
    }
    assert!(app.world().get::<ShipInactive>(ship).is_none(), "not yet");
    let spot = pos(&app, ship);
    hand_to_pilot(&mut app, ship);
    run_until(&mut app, 4, |app| {
        app.world().get::<ShipInactive>(ship).is_some()
    });

    assert!(matches!(
        app.world().get::<ShipInactive>(ship),
        Some(ShipInactive::Extracted { banked }) if banked.units() == 7
    ));
    let warp_out = app.world_mut().query::<&WarpOut>().single(app.world());
    assert_eq!(warp_out.unwrap().traveller, WarpOutTraveller::Ship);
    assert!(warp_outs(&mut app)[0].distance(spot) < 0.5);
    let extracted = Gear {
        substances: brack(7),
        ..test_loadout().gear()
    };
    assert_eq!(app.world().get::<Haul>(ship).unwrap().extracted, extracted);

    run_until_next_run(&mut app, ship);
    app.update();
    assert!(is_free(&app, ship), "it comes back with the free loadout");
    assert_eq!(item_use(&app, ship), ItemUse::Idle);
    assert_eq!(app.world().get::<Haul>(ship).unwrap().extracted, extracted);
}

#[test]
fn a_warp_beacon_banks_the_canisters_on_the_ships_mounts() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::WarpBeacon, 1);
    load_substances(&mut app, ship, 5);
    mount_canister(&mut app, ship, 0, 40);
    press_use(&mut app, ship, ItemKind::WarpBeacon);
    let ticks = warp_beacon_ticks(&app);
    run_until(&mut app, ticks + 4, |app| {
        app.world().get::<ShipInactive>(ship).is_some()
    });
    let haul = app.world().get::<Haul>(ship).unwrap();
    assert_eq!(haul.extracted.substances.units(), 45);
    assert_eq!(mounts(&app, ship).mounted().count(), 0);
}

#[test]
fn a_ship_destroyed_while_space_gathers_stays_and_drops_its_warp_beacon() {
    let mut app = empty_app();
    spawn_bystander(&mut app);
    let ship = spawn_outfitted_ship(&mut app, Vec2::ZERO);
    spare_what_is_aboard(&mut app);
    give_items(&mut app, ship, ItemKind::WarpBeacon, 1);
    press_use(&mut app, ship, ItemKind::WarpBeacon);
    for _ in 0..warp_beacon_ticks(&app) / 2 {
        app.update();
    }
    destroy_ship(&mut app, ship);
    let dropped = app
        .world_mut()
        .query::<&Pickup>()
        .iter(app.world())
        .filter(|pickup| **pickup == Pickup::Item(ItemKind::WarpBeacon))
        .count();
    assert_eq!(dropped, 1, "for the hunter");
    for _ in 0..warp_beacon_ticks(&app) {
        app.update();
        assert!(warp_outs(&mut app).is_empty());
    }
    assert_eq!(app.world().get::<Haul>(ship), Some(&Haul::default()));
}

/// It ends the run, and the results tell of an extraction.
#[test]
fn a_warp_beacon_ends_the_run() {
    let mut app = empty_app();
    let ship = spawn_outfitted_ship(&mut app, Vec2::ZERO);
    give_items(&mut app, ship, ItemKind::WarpBeacon, 2);
    press_use(&mut app, ship, ItemKind::WarpBeacon);
    let ticks = warp_beacon_ticks(&app);
    run_until(&mut app, ticks + 4, |app| {
        app.world().get::<ShipInactive>(ship).is_some()
    });
    assert!(matches!(
        app.world().get::<ShipInactive>(ship),
        Some(ShipInactive::Extracted { .. })
    ));
    run_until(&mut app, 64 * 4, |app| {
        app.world().contains_resource::<MatchResults>()
    });
    let result = &app.world().resource::<MatchResults>().ships[0];
    assert_eq!(result.fate, ShipFate::Extracted);
    assert_eq!(
        result.haul.extracted.count(ItemKind::WarpBeacon),
        1,
        "the used one is gone, the spare comes out"
    );
}

/// A pilot that would lose a fight leaves with its warp beacon; one with an even chance keeps it.
#[test]
fn ai_leaves_with_a_warp_beacon_when_it_is_outmatched() {
    for (charge, leaves) in [(30.0, true), (100.0, false)] {
        let mut app = empty_app();
        let pilot = spawn_test_ai(&mut app, Vec2::ZERO);
        spawn_test_ship(&mut app, Vec2::new(0.0, 18.0));
        app.update();
        app.world_mut().get_mut::<Shield>(pilot).unwrap().charge = charge;
        give_items(&mut app, pilot, ItemKind::WarpBeacon, 1);
        let uses_it = happens_within(&mut app, 64 * 2, |app| {
            item_use(app, pilot) != ItemUse::Idle
        });
        assert_eq!(uses_it, leaves, "{charge}");
        if leaves {
            let ticks = warp_beacon_ticks(&app);
            run_until(&mut app, ticks + 4, |app| {
                app.world().get::<ShipInactive>(pilot).is_some()
            });
            assert!(matches!(
                app.world().get::<ShipInactive>(pilot),
                Some(ShipInactive::Extracted { .. })
            ));
        }
    }
}

#[test]
fn using_an_item_that_cannot_help_costs_nothing() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::ShieldCharge, 1);
    give_items(&mut app, ship, ItemKind::RepairKit, 1);
    let used = [ItemKind::ShieldCharge, ItemKind::RepairKit];
    for kind in used {
        press_use(&mut app, ship, kind);
        assert_eq!(item_use(&app, ship), ItemUse::Idle);
    }
    for _ in 0..use_ticks(&app) {
        app.update();
    }
    for kind in used {
        assert_eq!(item_count(&app, ship, kind), 1);
    }
}

/// Items don't go into the hold on contact: a press takes the one on the beam, and only if it
/// fits.
#[test]
fn taking_is_deliberate_and_needs_room() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    // Room for one item, not two.
    let config = app.world().resource::<HoldConfig>().clone();
    let item_units = config.shield_charge_grams.div_ceil(config.substance_grams);
    let capacity = substance_capacity(&app, ship);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(capacity - item_units));
    let pickups = [(ItemKind::ShieldCharge, 1.0), (ItemKind::RepairKit, -1.0)]
        .map(|(kind, x)| spawn_test_pickup(&mut app, Vec2::new(x, 0.0), Pickup::Item(kind)));
    for _ in 0..32 {
        app.update();
    }
    assert!(
        pickups
            .iter()
            .all(|&pickup| app.world().get_entity(pickup).is_ok()),
        "touching the ship takes nothing"
    );
    for pickup in pickups {
        beam_pickup(&mut app, ship, pickup);
        press_inventory(&mut app, ship, InventoryAction::Take(pickup));
    }
    let left = pickups
        .iter()
        .filter(|&&pickup| app.world().get_entity(pickup).is_ok())
        .count();
    assert_eq!(left, 1, "no room for the second: it should stay");
    let carried = item_count(&app, ship, ItemKind::ShieldCharge)
        + item_count(&app, ship, ItemKind::RepairKit);
    assert_eq!(carried, 1);
}

/// The ship's beam lets go, latches onto `pickup` once the turret points at it, and stays on.
fn beam_pickup(app: &mut App, ship: Entity, pickup: Entity) {
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    // It may drift.
    for _ in 0..64 {
        if beam_target(app, ship) == Some(pickup) {
            return;
        }
        let aim = pos(app, pickup) - pos(app, ship);
        app.world_mut().entity_mut(ship).insert(ShipInput {
            beam: true,
            aim,
            ..default()
        });
        app.update();
    }
    panic!("the beam holds {:?}", beam_target(app, ship));
}

fn beam_target(app: &App, ship: Entity) -> Option<Entity> {
    app.world().get::<TractorBeam>(ship).unwrap().target()
}

/// Taps Take and lets go of everything, the beam button too, right after.
fn tap_take(app: &mut App, ship: Entity, pickup: Entity) {
    let held = *app.world().get::<ShipInput>(ship).unwrap();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        inventory: Some(InventoryAction::Take(pickup)),
        ..held
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
}

fn relative_speed(app: &App, body: Entity, ship: Entity) -> f32 {
    use avian2d::prelude::LinearVelocity;
    let velocity = |entity| app.world().get::<LinearVelocity>(entity).unwrap().0;
    velocity(body).distance(velocity(ship))
}

/// A pickup on the beam flies to the ship after a tap, closing in all the way, and goes into
/// the hold at the hull, without touching the ship.
#[test]
fn a_beamed_pickup_flies_to_the_ship_before_it_is_in_the_hold() {
    for (distance, max_ticks) in [(8.0, 32), (20.0, 40), (38.0, 56)] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let kit = spawn_test_pickup(
            &mut app,
            Vec2::new(0.0, distance),
            Pickup::Item(ItemKind::RepairKit),
        );
        app.update();
        beam_pickup(&mut app, ship, kit);
        tap_take(&mut app, ship, kit);
        assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 0);
        let mut ticks = 0;
        let mut last_distance = distance;
        while app.world().get_entity(kit).is_ok() {
            assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 0);
            app.update();
            ticks += 1;
            assert!(ticks <= max_ticks, "{distance} m takes too long");
            if app.world().get_entity(kit).is_ok() {
                let now = pos(&app, kit).distance(pos(&app, ship));
                assert!(now < last_distance + 0.01, "{last_distance} -> {now}");
                last_distance = now;
            }
        }
        assert!(ticks > 8, "{distance} m: no flight, {ticks} ticks");
        assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 1);
        assert!(speed(&app, ship) < 0.1, "shoved: {}", speed(&app, ship));
        app.update();
        assert_eq!(
            app.world().get::<TractorBeam>(ship),
            Some(&TractorBeam::Idle)
        );
    }
}

/// A rock in the way or the ship's death ends the flight: the pickup stays in the world, no
/// longer fast. Letting go of the beam doesn't (see above).
#[test]
fn a_pickup_being_taken_in_is_dropped_when_cut_off() {
    #[derive(Clone, Copy, Debug)]
    enum Interruption {
        Rock,
        Death,
    }
    for interruption in [Interruption::Rock, Interruption::Death] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let kit = spawn_test_pickup(
            &mut app,
            Vec2::new(0.0, 30.0),
            Pickup::Item(ItemKind::RepairKit),
        );
        app.update();
        beam_pickup(&mut app, ship, kit);
        tap_take(&mut app, ship, kit);
        for _ in 0..20 {
            app.update();
        }
        assert!(relative_speed(&app, kit, ship) > 30.0);
        match interruption {
            Interruption::Rock => {
                spawn_test_asteroid(&mut app, Vec2::new(0.0, 8.0), 2.0);
            }
            Interruption::Death => destroy_ship(&mut app, ship),
        }
        for _ in 0..3 {
            app.update();
        }
        assert!(app.world().get_entity(kit).is_ok(), "{interruption:?}");
        assert_eq!(beam_target(&app, ship), None, "{interruption:?}");
        assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 0);
        let max = app.world().resource::<BeamConfig>().reel_speed;
        assert!(speed(&app, kit) <= max + 0.1, "{interruption:?}");
    }
}

/// Two beams on one pickup: the first press gets it, the other's beam breaks. A ship right
/// beside it that doesn't beam it gets nothing.
#[test]
fn a_contested_pickup_ends_up_in_one_hold() {
    let mut app = empty_app();
    let [first, second] = [-20.0, 20.0].map(|y| spawn_test_ship(&mut app, Vec2::new(0.0, y)));
    let kit = spawn_test_pickup(&mut app, Vec2::ZERO, Pickup::Item(ItemKind::RepairKit));
    app.update();
    beam_pickup(&mut app, first, kit);
    beam_pickup(&mut app, second, kit);
    tap_take(&mut app, first, kit);
    press_inventory(&mut app, second, InventoryAction::Take(kit));
    for _ in 0..64 {
        app.update();
    }
    let kits = |app: &App, ships: [Entity; 2]| {
        ships.map(|ship| item_count(app, ship, ItemKind::RepairKit))
    };
    assert_eq!(kits(&app, [first, second]), [1, 0]);
    assert_eq!(beam_target(&app, second), None);

    let kit = spawn_test_pickup(&mut app, Vec2::ZERO, Pickup::Item(ItemKind::RepairKit));
    let bystander = spawn_test_ship(&mut app, Vec2::new(3.0, 0.0));
    app.update();
    beam_pickup(&mut app, first, kit);
    tap_take(&mut app, first, kit);
    tap_take(&mut app, bystander, kit);
    for _ in 0..64 {
        app.update();
    }
    assert_eq!(kits(&app, [first, bystander]), [2, 0]);
    assert!(app.world().get_entity(kit).is_err());
}

/// If the hold fills up during the flight, the pickup stays beside the ship.
#[test]
fn a_pickup_without_room_on_arrival_stays_beside_the_ship() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let kit = spawn_test_pickup(
        &mut app,
        Vec2::new(0.0, 20.0),
        Pickup::Item(ItemKind::RepairKit),
    );
    app.update();
    beam_pickup(&mut app, ship, kit);
    tap_take(&mut app, ship, kit);
    let capacity = substance_capacity(&app, ship);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(capacity));
    for _ in 0..64 {
        app.update();
    }
    assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 0);
    assert_eq!(beam_target(&app, ship), None);
    assert!(relative_speed(&app, kit, ship) < 0.1);
    assert!(pos(&app, kit).distance(pos(&app, ship)) < 5.0);
}

#[test]
fn ship_death_drops_items() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::ShieldCharge, 2);
    give_items(&mut app, ship, ItemKind::RepairKit, 1);
    destroy_ship(&mut app, ship);
    for kind in ItemKind::ALL {
        assert_eq!(item_count(&app, ship, kind), 0);
    }
    let mut dropped: Vec<ItemKind> = app
        .world_mut()
        .query::<&Pickup>()
        .iter(app.world())
        .filter_map(|pickup| match pickup {
            Pickup::Item(kind) => Some(*kind),
            Pickup::Substances { .. }
            | Pickup::Weapon(_)
            | Pickup::Module(_)
            | Pickup::DamagedPart(_)
            | Pickup::Valuable(_)
            | Pickup::Material(_) => None,
        })
        .collect();
    dropped.sort_by_key(|kind| *kind as u8);
    assert_eq!(
        dropped,
        [
            ItemKind::ShieldCharge,
            ItemKind::ShieldCharge,
            ItemKind::RepairKit
        ]
    );
}

fn active_weapon(app: &App, ship: Entity) -> WeaponKind {
    app.world().get::<Weapons>(ship).unwrap().active().kind()
}

fn spare_weapons(app: &App, ship: Entity) -> Vec<WeaponKind> {
    app.world().get::<Hold>(ship).unwrap().weapons().to_vec()
}

/// Presses the inventory `action` once, holding the rest of the ship's input: held for a
/// few ticks, then let go.
fn press_inventory(app: &mut App, ship: Entity, action: InventoryAction) {
    let held = *app.world().get::<ShipInput>(ship).unwrap();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        inventory: Some(action),
        ..held
    });
    for _ in 0..3 {
        app.update();
    }
    app.world_mut().entity_mut(ship).insert(ShipInput {
        inventory: None,
        ..held
    });
    app.update();
}

/// A found charge cannon is taken into the hold, equipping fits it, and a destroyed ship
/// drops it for the next ship to take.
#[test]
fn a_found_weapon_goes_into_the_hold_swaps_in_and_drops_on_death() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rival = spawn_test_ship(&mut app, Vec2::new(40.0, 0.0));
    app.update();
    assert_eq!(active_weapon(&app, ship), Loadout::FREE_WEAPON);
    let pickup = spawn_test_pickup(
        &mut app,
        Vec2::new(1.0, 0.0),
        Pickup::Weapon(WeaponKind::ChargeCannon),
    );
    beam_pickup(&mut app, ship, pickup);
    press_inventory(&mut app, ship, InventoryAction::Take(pickup));
    assert!(app.world().get_entity(pickup).is_err(), "the ship takes it");
    assert_eq!(active_weapon(&app, ship), Loadout::FREE_WEAPON);
    assert_eq!(spare_weapons(&app, ship), [WeaponKind::ChargeCannon]);

    // A press swaps once, however long it is held.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        inventory: Some(InventoryAction::Equip(WeaponKind::ChargeCannon)),
        ..default()
    });
    for _ in 0..4 {
        app.update();
    }
    assert_eq!(active_weapon(&app, ship), WeaponKind::ChargeCannon);
    assert_eq!(spare_weapons(&app, ship), [Loadout::FREE_WEAPON]);
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());

    destroy_ship(&mut app, ship);
    assert_eq!(
        active_weapon(&app, ship),
        Loadout::FREE_WEAPON,
        "it comes back with the free loadout's weapon"
    );
    assert!(spare_weapons(&app, ship).is_empty());
    let dropped: Vec<(Entity, WeaponKind)> = app
        .world_mut()
        .query::<(Entity, &Pickup)>()
        .iter(app.world())
        .filter_map(|(entity, pickup)| match pickup {
            Pickup::Weapon(kind) => Some((entity, *kind)),
            Pickup::Substances { .. }
            | Pickup::Item(_)
            | Pickup::Module(_)
            | Pickup::DamagedPart(_)
            | Pickup::Valuable(_)
            | Pickup::Material(_) => None,
        })
        .collect();
    let [(cannon, WeaponKind::ChargeCannon)] = dropped[..] else {
        panic!("the fitted charge cannon drops, but not the free ship's cannon: {dropped:?}")
    };

    // The rival flies up to it and takes it.
    let at = pos(&app, cannon);
    app.world_mut()
        .entity_mut(rival)
        .insert(avian2d::prelude::Position(at + at.normalize() * 3.0));
    beam_pickup(&mut app, rival, cannon);
    press_inventory(&mut app, rival, InventoryAction::Take(cannon));
    assert!(spare_weapons(&app, rival).contains(&WeaponKind::ChargeCannon));
}

/// Everything in the hold weighs: weapons and items take room substances would have taken.
#[test]
fn weapons_and_items_take_room_in_the_hold() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let capacity = substance_capacity(&app, ship);
    let config = app.world().resource::<HoldConfig>().clone();
    let weapon_units = config.weapon_grams / config.substance_grams;
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(capacity - weapon_units + 1));
    let pickup = spawn_test_pickup(
        &mut app,
        Vec2::new(1.0, 0.0),
        Pickup::Weapon(WeaponKind::Cannon),
    );
    beam_pickup(&mut app, ship, pickup);
    press_inventory(&mut app, ship, InventoryAction::Take(pickup));
    assert!(app.world().get_entity(pickup).is_ok(), "no room for it");
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .take_substances(1);
    press_inventory(&mut app, ship, InventoryAction::Take(pickup));
    assert!(app.world().get_entity(pickup).is_err(), "just fits");
    assert_eq!(
        app.world()
            .get::<Hold>(ship)
            .unwrap()
            .room_for_substances(&config),
        0
    );
}

/// Holding the charge cannon's trigger fires nothing until it is let go; then one shot,
/// harder than a bolt.
#[test]
fn the_charge_cannon_fires_when_let_go() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    app.world_mut()
        .get_mut::<Weapons>(ship)
        .unwrap()
        .fit(WeaponKind::ChargeCannon);
    let shots = |app: &mut App| {
        let mut shots = app.world_mut().query::<&Projectile>();
        shots
            .iter(app.world())
            .map(|shot| match shot.payload {
                Payload::Impact { damage, .. } => damage,
                Payload::Ion { .. } => panic!("a charged shot is no ion shot"),
                Payload::Burst(_) => panic!("a charged shot doesn't explode"),
            })
            .collect::<Vec<_>>()
    };
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        fire: true,
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }
    assert!(shots(&mut app).is_empty(), "charging, not firing");
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim: Vec2::Y,
        ..default()
    });
    app.update();
    let fired = shots(&mut app);
    assert_eq!(fired.len(), 1, "one shot on letting go");
    assert!(
        fired[0] > CannonConfig::default().damage * 2.0,
        "two thirds charged hits hard: {}",
        fired[0]
    );
}

/// Fits `ship` with a grenade launcher and fires one shell along `aim`.
fn fire_one_shell(app: &mut App, ship: Entity, aim: Vec2) {
    app.world_mut()
        .get_mut::<Weapons>(ship)
        .unwrap()
        .fit(WeaponKind::GrenadeLauncher);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim,
        fire: true,
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput { aim, ..default() });
}

/// Runs one tick and adds the explosions not `seen` yet: (entity, where).
fn collect_explosions(app: &mut App, seen: &mut Vec<(Entity, Vec2)>) {
    app.update();
    let mut explosions = app
        .world_mut()
        .query_filtered::<(Entity, &avian2d::prelude::Position), With<Explosion>>();
    for (entity, position) in explosions.iter(app.world()) {
        if !seen.iter().any(|(known, _)| *known == entity) {
            seen.push((entity, position.0));
        }
    }
}

/// Every explosion seen while running `ticks` ticks, once each: (entity, where).
fn run_collecting_explosions(app: &mut App, ticks: usize) -> Vec<(Entity, Vec2)> {
    let mut seen = Vec::new();
    for _ in 0..ticks {
        collect_explosions(app, &mut seen);
    }
    seen
}

/// A shell that hits a ship explodes on it, and its blast takes a lot of the shield;
/// the shooter, well out of the blast, is unharmed.
#[test]
fn a_shell_explodes_on_the_ship_it_hits() {
    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 15.0));
    app.update();
    let full = ShipConfig::default().max_shield;
    fire_one_shell(&mut app, shooter, Vec2::Y);
    let explosions = run_collecting_explosions(&mut app, 64);
    let [(_, at)] = explosions[..] else {
        panic!("one explosion: {explosions:?}")
    };
    // The target's engine reaches 2.4 m aft.
    assert!(
        at.distance(Vec2::new(0.0, 15.0)) < 3.0,
        "on the target: {at}"
    );
    let blast = app.world().resource::<GrenadeLauncherConfig>().blast;
    assert!(
        full - shield(&app, target) > blast.damage * 0.8,
        "a direct hit: {}",
        shield(&app, target)
    );
    assert_eq!(
        shield(&app, shooter),
        full,
        "the shooter was out of the blast"
    );
}

/// The blast spares nobody: fired point-blank, it hurts the shooter too.
#[test]
fn a_shell_fired_point_blank_hurts_the_shooter() {
    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 4.0));
    app.update();
    let full = ShipConfig::default().max_shield;
    fire_one_shell(&mut app, shooter, Vec2::Y);
    run_collecting_explosions(&mut app, 16);
    assert!(shield(&app, target) < full);
    assert!(shield(&app, shooter) < full, "caught in its own blast");
}

/// A shell that hits nothing explodes where it runs out.
#[test]
fn a_shell_that_runs_out_explodes_where_it_is() {
    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    fire_one_shell(&mut app, shooter, Vec2::X);
    let config = app.world().resource::<GrenadeLauncherConfig>().clone();
    let mut last_seen = None;
    let mut explosions = Vec::new();
    for _ in 0..config.lifetime_ticks + 8 {
        let mut shells = app
            .world_mut()
            .query_filtered::<&avian2d::prelude::Position, With<Projectile>>();
        last_seen = shells
            .iter(app.world())
            .next()
            .map(|position| position.0)
            .or(last_seen);
        collect_explosions(&mut app, &mut explosions);
    }
    let last_seen = last_seen.expect("a shell flew");
    let [(_, at)] = explosions[..] else {
        panic!("one explosion: {explosions:?}")
    };
    assert!(
        at.distance(last_seen) < 1.0,
        "where it ran out: {at} {last_seen}"
    );
    let range = config.muzzle_speed * config.lifetime_ticks as f32 / 64.0;
    assert!((at.x - range).abs() < 6.0, "about {range} m out: {at}");
}

/// One wreck hatch in five holds a mining laser, a little fewer a charge cannon, one in
/// fourteen a grenade launcher, about one in ten a module, one in a hundred a large core;
/// satellites never hold a weapon or a module, and none holds a cannon.
#[test]
fn wreck_hatches_hold_weapons_and_modules_at_their_odds() {
    use kyper_sim::salvage::Loot;
    let config = SalvageConfig::default();
    let mut rng = SimRng::from_seed(7);
    let rolls = 20_000;
    let mut lasers = 0;
    let mut charge_cannons = 0;
    let mut launchers = 0;
    let mut ion_cannons = 0;
    let mut modules = 0;
    let mut large_cores = 0;
    let mut valuables = 0;
    for _ in 0..rolls {
        match config.wreck_loot.roll(&mut rng) {
            Loot::Weapon(WeaponKind::MiningLaser) => lasers += 1,
            Loot::Weapon(WeaponKind::ChargeCannon) => charge_cannons += 1,
            Loot::Weapon(WeaponKind::GrenadeLauncher) => launchers += 1,
            Loot::Weapon(WeaponKind::IonCannon) => ion_cannons += 1,
            Loot::Weapon(WeaponKind::Cannon) => panic!("a hatch never holds a cannon"),
            Loot::Module(module) => {
                assert!(
                    matches!(
                        module,
                        Module::CargoPod
                            | Module::Bow(Bow::Scanner | Bow::Salvage)
                            | Module::Engine(Engine::Large | Engine::Double | Engine::Vectored)
                            | Module::Core(Core::Large | Core::Fusion)
                            | Module::Jets(Jets::Strong | Jets::Vectored)
                    ),
                    "{module:?}"
                );
                modules += 1;
                if module == Module::Core(Core::Large) {
                    large_cores += 1;
                }
            }
            Loot::DamagedPart(_) => panic!("wrecks hold whole modules"),
            Loot::Valuable(_) => valuables += 1,
            Loot::Nothing | Loot::Item(_) | Loot::Substances { .. } => {}
        }
    }
    let share = |count: i32| count as f32 / rolls as f32;
    // What each weight comes to as a share of all of them.
    let table = &config.wreck_loot;
    let total: f32 = table.odds(1).iter().map(|(weight, _)| weight).sum();
    let odds = |weight: f32| weight / total;
    let module_weight = table.large_engine
        + table.large_core
        + table.fusion_core
        + table.double_engine
        + table.vectored_engine
        + table.strong_jets
        + table.vectored_jets
        + table.cargo_pod
        + table.scanner_bow
        + table.salvage_bow;
    assert!(
        (share(lasers) - odds(table.mining_laser)).abs() < 0.015,
        "lasers: {}",
        share(lasers)
    );
    assert!(
        (share(charge_cannons) - odds(table.charge_cannon)).abs() < 0.015,
        "charge cannons: {}",
        share(charge_cannons)
    );
    assert!(
        (share(launchers) - odds(table.grenade_launcher)).abs() < 0.01,
        "grenade launchers: {}",
        share(launchers)
    );
    assert!(
        (share(ion_cannons) - odds(table.ion_cannon)).abs() < 0.01,
        "ion cannons: {}",
        share(ion_cannons)
    );
    // A player opens some five wreck hatches a match (one or two wrecks of 3–4), so finds a relic
    // or a data core in every fifth.
    let matches_per_valuable = 1.0 / (1.0 - (1.0 - share(valuables)).powi(5));
    assert!(
        (4.0..=6.0).contains(&matches_per_valuable),
        "a valuable in {matches_per_valuable} matches"
    );
    // A wreck has 3–4 hatches, so about one in four holds a module.
    assert!(
        (share(modules) - odds(module_weight)).abs() < 0.01,
        "modules: {}",
        share(modules)
    );
    assert!(
        (share(large_cores) - odds(table.large_core)).abs() < 0.005,
        "large cores: {}",
        share(large_cores)
    );
    for _ in 0..1000 {
        assert!(matches!(
            config.satellite_loot.roll(&mut rng),
            Loot::Item(_) | Loot::Substances { .. } | Loot::Nothing
        ));
    }
}

/// Materials lie beside a hatch's loot, whatever that is: the loot is as likely with them as
/// without, and none of them takes a hatch's place.
#[test]
fn hatches_hold_materials_beside_their_loot() {
    use kyper_sim::salvage::{DerelictLoot, Loot, derelict_bundle};
    let (config, modules) = (SalvageConfig::default(), ModuleConfig::default());
    let mut rng = SimRng::from_seed(7);
    let mut world = World::new();
    for (kind, scrap_each, electronics_each) in [
        (DerelictKind::Wreck, 1.5, 0.3),
        (DerelictKind::Satellite, 0.45, 1.2),
    ] {
        let mut hatches: Vec<Stowage> = Vec::new();
        while hatches.len() < 8000 {
            let bundle =
                derelict_bundle(&mut rng, &config, &modules, kind.clone(), Vec2::ZERO, 0.0);
            let derelict = world.spawn(bundle).id();
            hatches.extend(&world.get::<DerelictLoot>(derelict).unwrap().0);
            world.despawn(derelict);
        }
        let each = |material| {
            let units = hatches
                .iter()
                .map(|hatch| hatch.materials.units_of(material));
            units.sum::<u32>() as f32 / hatches.len() as f32
        };
        let (scrap, electronics) = (each(MaterialKind::Scrap), each(MaterialKind::Electronics));
        assert!((scrap - scrap_each).abs() < 0.08, "{kind:?}: {scrap}");
        assert!(
            (electronics - electronics_each).abs() < 0.08,
            "{kind:?}: {electronics}"
        );
        assert_eq!(each(MaterialKind::DroneCore), 0.0, "of machines only");

        let (with, without): (Vec<Stowage>, Vec<Stowage>) = hatches
            .iter()
            .partition(|hatch| !hatch.materials.is_empty());
        let kits = |hatches: &[Stowage]| {
            let kit = Loot::Item(ItemKind::RepairKit);
            let kits = hatches.iter().filter(|hatch| hatch.loot == kit).count();
            kits as f32 / hatches.len() as f32
        };
        let (with, without) = (kits(&with), kits(&without));
        assert!(
            (with - without).abs() < 0.03,
            "{kind:?}: {with} and {without}"
        );
    }
}

/// Each material in a hatch is taken on its own, as much as fits, and so is the loot.
#[test]
fn a_ship_takes_materials_and_loot_from_a_hatch_one_by_one() {
    use kyper_sim::salvage::{DerelictLoot, Loot};
    let mut app = empty_app();
    let kit = Loot::Item(ItemKind::RepairKit);
    let at = Vec2::new(0.0, 12.0);
    let satellite = spawn_test_derelict(&mut app, DerelictKind::Satellite, at, kit);
    let mut materials = Materials::of(MaterialKind::Scrap, 5);
    materials.add(Materials::of(MaterialKind::Electronics, 2));
    app.world_mut()
        .get_mut::<DerelictLoot>(satellite)
        .unwrap()
        .0[0]
        .materials = materials;
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let config = app.world().resource::<HoldConfig>().clone();
    let room = 3 * config.scrap_grams + config.electronics_grams;
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    let filled = (hold.capacity_grams() - room).div_ceil(config.substance_grams);
    hold.set_substances(brack(filled));
    hold_beam(&mut app, ship, Vec2::Y, true);
    let ticks = app.world().resource::<SalvageConfig>().satellite_ticks;
    run_until(&mut app, ticks + 8, |app| {
        spot_state(app, satellite) == SpotState::Open
    });

    let stowage = |app: &App| {
        let contents = app
            .world()
            .get::<kyper_sim::salvage::HatchContents>(satellite);
        contents.unwrap().of(0)
    };
    assert_eq!(
        stowage(&app),
        Stowage {
            loot: kit,
            materials
        }
    );
    let take = |part| InventoryAction::TakeFromHatch {
        derelict: satellite,
        spot: 0,
        part,
    };
    let held = |app: &App| app.world().get::<Hold>(ship).unwrap().materials();
    press_inventory(
        &mut app,
        ship,
        take(HatchPart::Material(MaterialKind::DroneCore)),
    );
    assert_eq!(
        stowage(&app),
        Stowage {
            loot: kit,
            materials
        },
        "there is none"
    );
    press_inventory(
        &mut app,
        ship,
        take(HatchPart::Material(MaterialKind::Scrap)),
    );
    assert_eq!(
        held(&app),
        Materials::of(MaterialKind::Scrap, 3),
        "as many as fit"
    );
    assert_eq!(stowage(&app).materials.units_of(MaterialKind::Scrap), 2);
    press_inventory(&mut app, ship, take(HatchPart::Loot));
    assert_eq!(stowage(&app).loot, kit, "no room for it");

    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    hold.set_substances(Substances::NONE);
    for part in [
        HatchPart::Loot,
        HatchPart::Material(MaterialKind::Scrap),
        HatchPart::Material(MaterialKind::Electronics),
    ] {
        press_inventory(&mut app, ship, take(part));
    }
    assert_eq!(held(&app), materials);
    assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 1);
    assert_eq!(stowage(&app), Stowage::EMPTY);
}

/// Thrown out, materials float one by one, and go back in on a press.
#[test]
fn materials_are_thrown_out_and_taken_like_items() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let scrap = Thing::Material(MaterialKind::Scrap);
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    assert_eq!(hold.add_up_to(scrap, 3, &HoldConfig::default()), 3);
    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: scrap,
            count: 2,
        },
    );
    let held = |app: &App| {
        app.world()
            .get::<Hold>(ship)
            .unwrap()
            .gear()
            .count_of(scrap)
    };
    assert_eq!(held(&app), 1);
    assert_eq!(
        pickups(&mut app),
        [(); 2].map(|_| Pickup::Material(MaterialKind::Scrap))
    );
    let mut loose = app.world_mut().query_filtered::<Entity, With<Pickup>>();
    let gap = |pickup: &Entity| pos(&app, *pickup).distance(pos(&app, ship));
    let nearest = loose
        .iter(app.world())
        .min_by(|a, b| gap(a).total_cmp(&gap(b)))
        .unwrap();
    beam_pickup(&mut app, ship, nearest);
    press_inventory(&mut app, ship, InventoryAction::Take(nearest));
    assert_eq!(held(&app), 2);
    assert_eq!(pickups(&mut app).len(), 1);
}

/// Seekers, sentries, grapplers, nests and Guard scouts leave a drone core where they are
/// destroyed, near enough to find.
#[test]
fn destroyed_machines_leave_a_drone_core() {
    let at = Vec2::new(0.0, 30.0);
    for machine in ["seeker", "sentry", "grappler", "nest", "scout"] {
        let mut app = empty_app();
        let target = match machine {
            "seeker" => spawn_test_seeker(&mut app, at),
            "sentry" => {
                let rock = spawn_test_asteroid(&mut app, at, 3.0);
                spawn_test_sentry(&mut app, rock, Vec2::NEG_Y)
            }
            "grappler" => spawn_test_grappler(&mut app, at),
            "nest" => spawn_test_nest(&mut app, at).0,
            _ => spawn_test_scout(&mut app, at),
        };
        app.update();
        let from = pos(&app, target);
        let velocity = app.world().get::<avian2d::prelude::LinearVelocity>(target);
        let speed = velocity.map_or(0.0, |velocity| velocity.length());
        hit(&mut app, target, 1000.0);
        app.update();
        let cores = |app: &mut App| {
            let mut loose = app.world_mut().query::<(Entity, &Pickup)>();
            let cores = loose
                .iter(app.world())
                .filter(|(_, pickup)| **pickup == Pickup::Material(MaterialKind::DroneCore))
                .map(|(entity, _)| entity);
            cores.collect::<Vec<_>>()
        };
        let left = cores(&mut app);
        assert_eq!(left.len(), 1, "{machine}");
        // Hit again, as a sentry's wreck can be.
        if app.world().get_entity(target).is_ok() {
            hit(&mut app, target, 1000.0);
        }
        run_ticks(&mut app, 128);
        assert_eq!(cores(&mut app), left, "{machine}");
        // It drifts on as the machine did, but no blast throws it.
        let strayed = pos(&app, left[0]).distance(from);
        let drift = 2.0 * speed;
        assert!(
            strayed < 5.0 + drift,
            "the {machine}'s core is {strayed} m off"
        );
    }
}

/// Neither a seeker that goes off at something nor a scavenger's drone leaves one.
#[test]
fn other_ends_leave_no_drone_core() {
    let mut app = empty_app();
    spawn_test_ship(&mut app, Vec2::ZERO);
    spawn_test_asteroid(&mut app, Vec2::new(4.0, 0.0), 1.5);
    let seeker = spawn_test_seeker(&mut app, Vec2::new(7.5, 0.0));
    let (_, drone) = spawn_test_nest(&mut app, Vec2::new(0.0, 60.0));
    app.update();
    hit(&mut app, drone, 1000.0);
    run_until(&mut app, 128, |app| app.world().get_entity(seeker).is_err());
    assert!(app.world().get_entity(seeker).is_err(), "it went off");
    assert!(app.world().get_entity(drone).is_err(), "shot down");
    app.update();
    let core = Pickup::Material(MaterialKind::DroneCore);
    assert!(!pickups(&mut app).contains(&core));
}

// --- Sentries --------------------------------------------------------------------------

fn spawn_test_sentry(app: &mut App, rock: Entity, direction: Vec2) -> Entity {
    use avian2d::prelude::{Position, Rotation};
    let config = app.world().resource::<SentryConfig>().clone();
    let rock_position = app.world().get::<Position>(rock).unwrap().0;
    let rock_rotation = Rot2::from(*app.world().get::<Rotation>(rock).unwrap());
    let section = app.world().get::<CrossSection>(rock).unwrap().clone();
    let sentry = {
        let mut commands = app.world_mut().commands();
        kyper_sim::sentry::spawn_sentry(
            &mut commands,
            &config,
            rock,
            rock_position,
            rock_rotation,
            &section,
            direction,
        )
    };
    app.world_mut().flush();
    sentry.expect("the rock should have a surface in that direction")
}

fn sentry_target(app: &App, sentry: Entity) -> Option<Entity> {
    match app.world().get::<Sentry>(sentry)?.mode {
        SentryMode::Tracking { target, .. } if is_at_work(app, sentry) => Some(target),
        SentryMode::Tracking { .. }
        | SentryMode::Sweeping { .. }
        | SentryMode::Searching { .. } => None,
    }
}

fn is_at_work(app: &App, machine: Entity) -> bool {
    app.world().get::<Machine>(machine).unwrap().is_working()
}

/// Star towards +X. The sentry stands on top of a rock at the origin and faces +Y. One ship
/// waits in a rock's star shadow, in the open from the sentry: dark until the sweeping
/// searchlight finds it. Another, in the open, is hidden from the sentry behind a rock. An
/// observer out of the sentry's range sees the first ship once the searchlight holds it.
#[test]
fn sentry_shoots_a_ship_in_its_light_not_a_dark_one_behind_a_rock() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    let mount = spawn_test_asteroid(&mut app, Vec2::ZERO, 4.0);
    spawn_test_asteroid(&mut app, Vec2::new(16.0, 14.0), 4.0);
    spawn_test_asteroid(&mut app, Vec2::new(-8.0, 16.0), 3.0);
    let sentry = spawn_test_sentry(&mut app, mount, Vec2::Y);
    // Clockwise of the sentry's aim: the sweep starts the other way.
    let in_shadow = spawn_test_ship(&mut app, Vec2::new(10.0, 14.0));
    let behind_rock = spawn_test_ship(&mut app, Vec2::new(-12.0, 24.0));
    let observer = spawn_test_ship(&mut app, Vec2::new(-4.0, 40.0));
    for _ in 0..3 {
        app.update();
    }
    assert!(
        !sees(&app, observer, in_shadow),
        "the ship starts in the dark"
    );
    assert!(!sees(&app, sentry, in_shadow) && !sees(&app, sentry, behind_rock));

    run_until(&mut app, 512, |app| sentry_target(app, sentry).is_some());
    assert_eq!(
        sentry_target(&app, sentry),
        Some(in_shadow),
        "the searchlight should find the ship in the shadow"
    );
    app.update();
    assert!(
        sees(&app, observer, in_shadow),
        "the searchlight lights the ship for everyone"
    );
    assert_eq!(
        shield(&app, in_shadow),
        100.0,
        "no shot before the lock-on delay"
    );

    run_until(&mut app, 256, |app| shield(app, in_shadow) < 100.0);
    assert!(
        shield(&app, in_shadow) < 100.0,
        "the sentry should hit the ship in its light"
    );
    assert_eq!(
        shield(&app, behind_rock),
        100.0,
        "the ship behind the rock should be untouched"
    );
    assert!(!sees(&app, sentry, behind_rock));
}

/// A sentry that loses its target behind a rock turns its searchlight there and searches
/// around that spot, then resumes its sweep.
#[test]
fn sentry_searches_where_it_lost_a_ship() {
    use avian2d::prelude::{Position, Rotation};
    let mut app = empty_app();
    let mount = spawn_test_asteroid(&mut app, Vec2::ZERO, 4.0);
    spawn_test_asteroid(&mut app, Vec2::new(-8.0, 16.0), 3.0);
    let sentry = spawn_test_sentry(&mut app, mount, Vec2::Y);
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, 20.0));
    run_until(&mut app, 64, |app| sentry_target(app, sentry) == Some(ship));
    assert_eq!(sentry_target(&app, sentry), Some(ship));

    let hidden = Vec2::new(-12.0, 24.0);
    teleport(&mut app, ship, hidden);
    assert!(!sees(&app, sentry, ship), "the rock hides the ship");
    let mode = |app: &App| {
        let Sentry { mode, aim } = *app.world().get::<Sentry>(sentry).unwrap();
        (mode, aim)
    };
    assert!(
        matches!(mode(&app).0, SentryMode::Searching { .. }),
        "{:?}",
        mode(&app)
    );
    let config = app.world().resource::<SentryConfig>().clone();
    for _ in 0..64 {
        app.update();
    }
    let (_, aim) = mode(&app);
    let rotation = *app.world().get::<Rotation>(sentry).unwrap();
    let beam = rotation * (Rot2::radians(aim) * Vec2::Y);
    let towards = hidden - app.world().get::<Position>(sentry).unwrap().0;
    assert!(
        beam.angle_to(towards).abs() <= config.search_arc + 0.05,
        "the searchlight should search where it lost the ship: {beam} vs {towards}"
    );
    run_until(&mut app, config.search_ticks, |app| {
        matches!(mode(app).0, SentryMode::Sweeping { .. })
    });
    assert!(
        matches!(mode(&app).0, SentryMode::Sweeping { .. }),
        "then it sweeps again: {:?}",
        mode(&app)
    );
}

/// The weld holds while the rock is towed (the sentry rides along and keeps working);
/// breaking the rock kills the sentry.
fn weld_joints(app: &mut App) -> usize {
    app.world_mut()
        .query::<&kyper_sim::weld::WeldJointOf>()
        .iter(app.world())
        .count()
}

/// Like on a network client: the state arrives first, the physics later, and the joint
/// is then built from the replicated weld.
#[test]
fn weld_is_built_once_both_bodies_have_physics() {
    use avian2d::prelude::RigidBody;
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::ZERO, 3.0);
    let sentry = spawn_test_sentry(&mut app, rock, Vec2::X);
    app.world_mut().entity_mut(sentry).remove::<RigidBody>();
    app.update();
    assert_eq!(weld_joints(&mut app), 0, "no joint without a body");
    app.world_mut()
        .entity_mut(sentry)
        .insert(RigidBody::Dynamic);
    app.update();
    assert_eq!(weld_joints(&mut app), 1);
    app.update();
    assert_eq!(weld_joints(&mut app), 1, "one joint per weld");
    app.world_mut().despawn(sentry);
    assert_eq!(weld_joints(&mut app), 0, "the joint goes with its body");
}

/// Like on a network client whose predicted weld a rollback swaps for the server's: the joint
/// follows the weld, for a clamped ship and a machine alike.
#[test]
fn a_changed_weld_moves_its_joint() {
    use avian2d::prelude::FixedJoint;
    use bevy::ecs::component::Mutable;
    use kyper_sim::weld::{Weld, WeldJoint, Welded};

    fn check<T: Welded + Component<Mutability = Mutable>>(
        app: &mut App,
        body: Entity,
        weld_mut: fn(&mut T) -> &mut Weld,
    ) {
        let joint = |app: &App| {
            let joint = app.world().get::<WeldJoint>(body).unwrap().joint();
            let frame = app.world().get::<FixedJoint>(joint).unwrap();
            (joint, frame.local_frame1().unwrap())
        };
        app.update();
        let (first_joint, _) = joint(app);
        app.update();
        assert_eq!(joint(app).0, first_joint, "the same weld keeps its joint");

        let mut state = app.world_mut().get_mut::<T>(body).unwrap();
        let weld = weld_mut(&mut state);
        weld.anchor += Vec2::new(0.04, 0.03);
        weld.angle += 0.1;
        let weld = *weld;
        app.update();
        let (_, frame) = joint(app);
        assert!(frame.translation.distance(weld.anchor) < 1e-5, "{frame:?}");
        let turn = frame.rotation.angle_to(Rot2::radians(weld.angle));
        assert!(turn.abs() < 1e-5, "{frame:?}");
        assert_eq!(weld_joints(app), 1, "the old joint is gone");
    }

    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::ZERO, 3.0);
    let sentry = spawn_test_sentry(&mut app, rock, Vec2::X);
    check::<Machine>(&mut app, sentry, |machine| match &mut machine.state {
        MachineState::OnRock { weld, .. } => weld,
        state => panic!("the sentry should be welded: {state:?}"),
    });

    let (mut app, ship, _) = pushing_setup(3.0);
    check::<Clamp>(&mut app, ship, |clamp| match clamp {
        Clamp::Clamped { weld, .. } => weld,
        clamp => panic!("the ship should be clamped on: {clamp:?}"),
    });
}

#[test]
fn sentry_rides_its_rock_and_dies_with_it() {
    use avian2d::prelude::ConstantLinearAcceleration;
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::ZERO, 3.0);
    let sentry = spawn_test_sentry(&mut app, rock, Vec2::X);
    app.update();
    assert!(
        app.world().get::<LightSource>(sentry).is_some(),
        "a working searchlight is a light"
    );
    let offset = pos(&app, sentry) - pos(&app, rock);
    // About as hard as a beam tows a rock this size.
    app.world_mut()
        .entity_mut(rock)
        .insert(ConstantLinearAcceleration(Vec2::new(0.0, 6.0)));
    for _ in 0..64 {
        app.update();
    }
    assert!(pos(&app, rock).y > 2.0, "the rock should be towed");
    let distance = (pos(&app, sentry) - pos(&app, rock)).length();
    assert!(
        (distance - offset.length()).abs() < 0.1,
        "the sentry should stay on its rock: {offset} -> {distance}"
    );
    assert!(is_at_work(&app, sentry));

    hit(&mut app, rock, 10_000.0);
    for _ in 0..3 {
        app.update();
    }
    assert!(
        app.world().get_entity(rock).is_err(),
        "the rock should break"
    );
    assert!(
        !is_at_work(&app, sentry),
        "breaking its rock kills the sentry"
    );
    assert_eq!(weld_joints(&mut app), 0, "a dead sentry has no joint");
    assert!(
        app.world().get::<LightSource>(sentry).is_none(),
        "a dead sentry's searchlight is off"
    );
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

/// The jolt of a hit doesn't snap the weld, so shots wear the sentry down; a steady pull
/// with the beam tears it off.
#[test]
fn sentry_is_shot_down_or_pulled_off() {
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 3.0);
    let shot = spawn_test_sentry(&mut app, rock, Vec2::NEG_Y);
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, ship, WeaponKind::Cannon);
    app.update();
    let aim = pos(&app, shot);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        aim,
        ..default()
    });
    let dead = |app: &mut App, sentry| !is_at_work(app, sentry);
    run_until(&mut app, 128, |app| dead(app, shot));
    assert!(dead(&mut app, shot), "shots should take the sentry down");
    assert!(
        health(&app, shot) <= 0.0,
        "the shots, not the weld, should end it"
    );

    let rock = spawn_test_asteroid(&mut app, Vec2::new(30.0, 0.0), 3.0);
    let pulled = spawn_test_sentry(&mut app, rock, Vec2::NEG_X);
    teleport(&mut app, ship, Vec2::new(18.0, 0.0));
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        reel: 1.0,
        steering: Steering::Absolute {
            thrust: Vec2::NEG_X,
        },
        aim: Vec2::X,
        ..default()
    });
    run_until(&mut app, 400, |app| dead(app, pulled));
    assert!(
        dead(&mut app, pulled),
        "pulling hard should tear the sentry off"
    );
    assert!(health(&app, pulled) > 0.0);
}

// --- Sentries of ships -----------------------------------------------------------------

fn spawn_named_ship(app: &mut App, name: &'static str, position: Vec2) -> Entity {
    let ship = spawn_test_ship(app, position);
    app.world_mut().entity_mut(ship).insert(Name::new(name));
    ship
}

/// Has `ship` use a sentry kit along `aim`, and returns the sentry it set, if it did.
fn use_sentry_kit(app: &mut App, ship: Entity, aim: Vec2) -> Option<Entity> {
    let sentries = |app: &mut App| -> Vec<Entity> {
        app.world_mut()
            .query_filtered::<Entity, With<Sentry>>()
            .iter(app.world())
            .collect()
    };
    let before = sentries(app);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        aim,
        use_item: Some(ItemKind::SentryKit),
        ..default()
    });
    app.update();
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    sentries(app)
        .into_iter()
        .find(|sentry| !before.contains(sentry))
}

/// Where a machine stands on top of an unturned `rock`.
fn top_of(app: &App, rock: Entity) -> MachineSpot {
    let section = app.world().get::<CrossSection>(rock).unwrap();
    let (surface, normal) = section.nearest_surface(Vec2::Y * 10.0).unwrap();
    MachineSpot {
        rock,
        surface: app
            .world()
            .get::<avian2d::prelude::Position>(rock)
            .unwrap()
            .0
            + surface,
        normal,
    }
}

/// A sentry of "Owner", who set it on top of a rock at the origin and flew off, facing +Y,
/// where "Neighbour" floats in its reach. Its grudges last 2 s.
struct SentryScene {
    app: App,
    owner: Entity,
    neighbour: Entity,
    sentry: Entity,
}

fn ship_sentry_scene() -> SentryScene {
    let mut app = empty_app();
    app.world_mut().resource_mut::<SentryConfig>().grudge_ticks = 128;
    spawn_test_asteroid(&mut app, Vec2::ZERO, 4.0);
    let owner = spawn_named_ship(&mut app, "Owner", Vec2::new(0.0, 10.0));
    give_items(&mut app, owner, ItemKind::SentryKit, 1);
    app.update();
    let sentry = use_sentry_kit(&mut app, owner, Vec2::NEG_Y).expect("a sentry should be set");
    teleport(&mut app, owner, Vec2::new(0.0, -80.0));
    let neighbour = spawn_named_ship(&mut app, "Neighbour", Vec2::new(0.0, 22.0));
    app.update();
    SentryScene {
        app,
        owner,
        neighbour,
        sentry,
    }
}

impl SentryScene {
    /// Whether the sentry locks onto the neighbour within `ticks`.
    fn turns_on_neighbour(&mut self, ticks: u32) -> bool {
        let (sentry, neighbour) = (self.sentry, self.neighbour);
        happens_within(&mut self.app, ticks, |app| {
            sentry_target(app, sentry) == Some(neighbour)
        })
    }

    fn harm(&mut self, target: Entity, source: Entity, kind: DamageKind) {
        self.app
            .world_mut()
            .write_message(kyper_sim::health::Damage {
                target,
                amount: 1.0,
                point: Vec2::ZERO,
                direction: Vec2::X,
                area: HitArea::Point,
                source: Some(source),
                kind,
            });
        self.app.update();
    }

    fn spawn_owners_rig(&mut self, position: Vec2) -> Entity {
        let rock = spawn_test_asteroid(&mut self.app, position, 3.0);
        let config = self.app.world().resource::<RigConfig>().clone();
        self.app.update();
        let spot = top_of(&self.app, rock);
        let rig = kyper_sim::rig::spawn_rig(
            &mut self.app.world_mut().commands(),
            &config,
            RigKind::Mining,
            Name::new("Owner"),
            spot,
            Isometry2d::from_translation(position),
        );
        self.app.world_mut().flush();
        rig
    }
}

#[test]
fn a_ship_sets_a_sentry_that_leaves_peaceful_ships_alone() {
    let mut scene = ship_sentry_scene();
    let (owner, sentry) = (scene.owner, scene.sentry);
    assert_eq!(item_count(&scene.app, owner, ItemKind::SentryKit), 0);
    let machine = scene.app.world().get::<Machine>(sentry).unwrap();
    assert!(machine.is_working() && machine.owner.is(&Name::new("Owner")));
    assert!(
        scene.app.world().get::<LightSource>(sentry).is_some(),
        "its searchlight is on"
    );
    assert!(!scene.turns_on_neighbour(64 * 4));
    let neighbour = scene.neighbour;
    assert!(sees(&scene.app, sentry, neighbour), "it sees it");
    assert_eq!(shield(&scene.app, neighbour), 100.0);
    // Nor its owner.
    teleport(&mut scene.app, owner, Vec2::new(5.0, 15.0));
    scene.harm(sentry, owner, DamageKind::Force);
    for _ in 0..64 {
        scene.app.update();
        assert_eq!(sentry_target(&scene.app, sentry), None);
    }
}

/// Harm to its owner, to one of the owner's machines or to itself, each alone. It fires, and
/// makes peace once the last harm is long enough ago.
#[test]
fn a_ships_sentry_fires_at_a_ship_that_harmed_its_owner_or_machines() {
    type Target = fn(&mut SentryScene) -> Entity;
    let targets: [(&str, Target); 3] = [
        ("owner", |scene| scene.owner),
        ("sentry", |scene| scene.sentry),
        ("rig", |scene| scene.spawn_owners_rig(Vec2::new(60.0, 0.0))),
    ];
    for (name, target) in targets {
        let mut scene = ship_sentry_scene();
        let (sentry, neighbour) = (scene.sentry, scene.neighbour);
        let target = target(&mut scene);
        scene.harm(target, neighbour, DamageKind::Force);
        assert!(scene.turns_on_neighbour(8), "harm to its {name}");
        run_until(&mut scene.app, 120, |app| shield(app, neighbour) < 100.0);
        assert!(shield(&scene.app, neighbour) < 100.0, "it fires: {name}");
        run_until(&mut scene.app, 128, |app| {
            sentry_target(app, sentry).is_none()
        });
        assert!(!scene.turns_on_neighbour(64), "peace again: {name}");
        assert!(is_at_work(&scene.app, sentry));
    }
}

/// The last harm that counts goes with what it destroys.
#[test]
fn a_ships_sentry_avenges_a_machine_destroyed_by_one_hit() {
    let mut scene = ship_sentry_scene();
    let rig = scene.spawn_owners_rig(Vec2::new(60.0, 0.0));
    scene
        .app
        .world_mut()
        .get_mut::<Health>(rig)
        .unwrap()
        .current = 0.5;
    let neighbour = scene.neighbour;
    scene.harm(rig, neighbour, DamageKind::Force);
    assert!(scene.app.world().get_entity(rig).is_err());
    assert!(scene.turns_on_neighbour(8));
}

/// The one who closed in is to blame for a collision.
#[test]
fn a_ships_sentry_blames_the_one_who_rams() {
    use kyper_sim::health::ClosedIn;
    for (closed_in, hostile) in [(ClosedIn::Source, true), (ClosedIn::Target, false)] {
        let mut scene = ship_sentry_scene();
        let (owner, neighbour) = (scene.owner, scene.neighbour);
        scene.harm(owner, neighbour, DamageKind::Collision { closed_in });
        assert_eq!(scene.turns_on_neighbour(32), hostile, "{closed_in:?}");
    }
    // In a real one the neighbour drifts, and the owner flies into it.
    for owner_rams in [true, false] {
        let mut scene = ship_sentry_scene();
        let (owner, neighbour) = (scene.owner, scene.neighbour);
        teleport(&mut scene.app, owner, Vec2::new(12.0, 22.0));
        let (rammer, velocity) = match owner_rams {
            true => (owner, Vec2::NEG_X * 20.0),
            false => (neighbour, Vec2::X * 20.0),
        };
        set_velocity(&mut scene.app, rammer, velocity);
        run_until(&mut scene.app, 64, |app| shield(app, owner) < 100.0);
        assert!(shield(&scene.app, owner) < 100.0, "they should collide");
        assert_eq!(scene.turns_on_neighbour(16), !owner_rams);
    }
}

#[test]
fn a_ships_sentry_minds_theft_of_its_owners_things() {
    // Packing up a rig, from the first tick on.
    let mut scene = ship_sentry_scene();
    let rig = scene.spawn_owners_rig(Vec2::new(0.0, 28.0));
    let neighbour = scene.neighbour;
    teleport(&mut scene.app, neighbour, Vec2::new(10.0, 33.0));
    let aim = pos(&scene.app, rig) - pos(&scene.app, neighbour);
    let input = ShipInput {
        aim,
        beam: true,
        attach: true,
        ..default()
    };
    hold_beam(&mut scene.app, neighbour, aim, true);
    run_until(&mut scene.app, 64, |app| {
        beam_target(app, neighbour) == Some(rig)
    });
    assert_eq!(beam_target(&scene.app, neighbour), Some(rig));
    let sentry = scene.sentry;
    assert_eq!(sentry_target(&scene.app, sentry), None, "only holds it");
    scene.app.world_mut().entity_mut(neighbour).insert(input);
    assert!(scene.turns_on_neighbour(8), "packs it up");

    // Taking canisters: the owner's, and nobody's.
    for owned in [true, false] {
        let mut scene = ship_sentry_scene();
        let neighbour = scene.neighbour;
        let at = Vec2::new(0.0, 30.0);
        let canister = match owned {
            true => spawn_pushed_out_canister(&mut scene.app, "Owner", at, 10),
            false => spawn_loose_canister(&mut scene.app, at, 10),
        };
        hold_beam(&mut scene.app, neighbour, Vec2::Y, true);
        run_until(&mut scene.app, 64, |app| {
            beam_target(app, neighbour) == Some(canister)
        });
        assert_eq!(beam_target(&scene.app, neighbour), Some(canister));
        assert_eq!(scene.turns_on_neighbour(32), owned);
    }
}

/// Taking substances out of the owner's synthesizer by hand is theft; putting some in isn't.
#[test]
fn a_ships_sentry_minds_who_empties_its_owners_synthesizer() {
    let mut scene = ship_sentry_scene();
    let neighbour = scene.neighbour;
    let world = scene.app.world_mut();
    let config = world.resource::<SynthesizerConfig>().clone();
    let tug_config = world.resource::<TugConfig>().clone();
    let station = kyper_sim::synthesizer::spawn_synthesizer(
        &mut world.commands(),
        &config,
        &tug_config,
        Name::new("Owner"),
        MachineSite::InSpace(Isometry2d::from_xy(0.0, 31.0)),
    );
    scene.app.update();
    stock(&mut scene.app, station, mix(20, 0), 0);
    load_substances(&mut scene.app, neighbour, 5);
    hold_beam(&mut scene.app, neighbour, Vec2::Y, true);
    run_until(&mut scene.app, 64, |app| {
        beam_target(app, neighbour) == Some(station)
    });
    assert_eq!(beam_target(&scene.app, neighbour), Some(station));
    let canister = CarriedCanister::Towed(station);
    let kind = SubstanceKind::Brack;
    for (action, hostile) in [
        (InventoryAction::FillCanister { canister, kind }, false),
        (InventoryAction::EmptyCanister { canister, kind }, true),
    ] {
        scene
            .app
            .world_mut()
            .entity_mut(neighbour)
            .insert(ShipInput {
                aim: Vec2::Y,
                beam: true,
                inventory: Some(action),
                ..default()
            });
        assert_eq!(scene.turns_on_neighbour(32), hostile, "{action:?}");
    }
}

/// A depot's collectors count as the depot.
#[test]
fn a_ships_sentry_minds_harm_to_collectors() {
    let mut scene = ship_sentry_scene();
    let rock = spawn_test_asteroid(&mut scene.app, Vec2::new(60.0, 0.0), 3.0);
    scene.app.update();
    let spot = top_of(&scene.app, rock);
    let world = scene.app.world_mut();
    let config = world.resource::<DepotConfig>().clone();
    let tug_config = world.resource::<TugConfig>().clone();
    kyper_sim::depot::spawn_depot(
        &mut world.commands(),
        &config,
        &tug_config,
        Name::new("Owner"),
        spot,
        Isometry2d::from_xy(60.0, 0.0),
    );
    scene.app.update();
    let collector = collectors(&mut scene.app)[0];
    let neighbour = scene.neighbour;
    assert!(!scene.turns_on_neighbour(8));
    scene.harm(collector, neighbour, DamageKind::Force);
    assert!(scene.turns_on_neighbour(8));
}

#[test]
fn a_ships_sentry_fires_at_guards_and_hazards_on_sight() {
    let at = Vec2::new(8.0, 22.0);
    type Spawn = fn(&mut App, Vec2) -> Entity;
    let threats: [(&str, bool, Spawn); 9] = [
        ("guard", true, |app, at| {
            spawn_test_squad(app, GuardAlert::Search, &[at], Vec2::Y)[0]
        }),
        ("scout", true, spawn_test_scout),
        ("guard probe", true, spawn_test_guard_probe),
        ("seeker", true, spawn_test_seeker),
        ("grappler", true, spawn_test_grappler),
        ("nest", true, |app, at| spawn_test_nest(app, at).0),
        ("mine", true, spawn_test_mine),
        ("dropped mine", false, |app, at| {
            let config = app.world().resource::<MineConfig>().clone();
            let mine = kyper_sim::mine::mine_bundle(&config, MineKind::Dropped, at);
            app.world_mut().spawn(mine).id()
        }),
        ("arena's sentry", true, |app, at| {
            let rock = spawn_test_asteroid(app, at + Vec2::Y * 3.0, 3.0);
            spawn_test_sentry(app, rock, Vec2::NEG_Y)
        }),
    ];
    for (name, fires, spawn) in threats {
        let mut scene = ship_sentry_scene();
        let (sentry, neighbour) = (scene.sentry, scene.neighbour);
        scene.app.world_mut().despawn(neighbour);
        let threat = spawn(&mut scene.app, at);
        let mut locked = None;
        let has_locked = happens_within(&mut scene.app, 64 * 5, |app| {
            locked = sentry_target(app, sentry);
            locked.is_some()
        });
        assert_eq!(has_locked, fires, "{name}");
        // A nest's drone may be nearer.
        assert!(!fires || locked == Some(threat) || name == "nest", "{name}");
    }
}

/// It waits rather than shoot through a peaceful ship.
#[test]
fn a_ships_sentry_holds_its_fire_while_a_peaceful_ship_is_in_the_way() {
    let mut scene = ship_sentry_scene();
    let (sentry, neighbour) = (scene.sentry, scene.neighbour);
    let offender = spawn_named_ship(&mut scene.app, "Offender", Vec2::new(0.0, 30.0));
    scene.app.update();
    scene.harm(sentry, offender, DamageKind::Force);
    let hits_neighbour = |app: &mut App| shield(app, neighbour) < 100.0;
    assert!(!happens_within(&mut scene.app, 100, hits_neighbour));
    assert_eq!(sentry_target(&scene.app, sentry), Some(offender));
    assert_eq!(shield(&scene.app, offender), 100.0);
    teleport(&mut scene.app, neighbour, Vec2::new(12.0, 15.0));
    scene.harm(sentry, offender, DamageKind::Force);
    run_until(&mut scene.app, 64, |app| shield(app, offender) < 100.0);
    assert!(shield(&scene.app, offender) < 100.0, "a clear shot");
}

/// Not in an extraction zone, nor where its gun reaches into one, nor off a rock.
#[test]
fn a_sentry_kit_is_refused_near_extraction_zones() {
    let sets_it = |zone_at: Option<Vec2>, aim: Vec2| {
        let mut app = empty_app();
        spawn_test_asteroid(&mut app, Vec2::new(25.0, 25.0), 4.0);
        let ship = spawn_named_ship(&mut app, "Owner", Vec2::new(25.0, 34.0));
        give_items(&mut app, ship, ItemKind::SentryKit, 1);
        if let Some(at) = zone_at {
            spawn_test_zone(&mut app, at);
        }
        app.update();
        let is_set = use_sentry_kit(&mut app, ship, aim).is_some();
        let kits = item_count(&app, ship, ItemKind::SentryKit);
        assert_eq!(kits, u32::from(!is_set), "refused, it stays in the hold");
        is_set
    };
    // Cells are 50 m wide; the rock is in the middle of one, 25 m from the next.
    let (here, beside, far) = (
        Vec2::splat(25.0),
        Vec2::new(75.0, 25.0),
        Vec2::new(175.0, 25.0),
    );
    assert!(sets_it(None, Vec2::NEG_Y));
    assert!(sets_it(Some(far), Vec2::NEG_Y));
    assert!(!sets_it(Some(here), Vec2::NEG_Y), "in a zone");
    assert!(!sets_it(Some(beside), Vec2::NEG_Y), "reaches into a zone");
    assert!(!sets_it(None, Vec2::Y), "no rock in reach");
}

/// The fourth is refused until one is packed up. Shot down, it breaks up, so nobody makes a
/// whole one of it.
#[test]
fn a_ship_has_at_most_three_sentries_at_work() {
    let mut app = empty_app();
    let owner = spawn_named_ship(&mut app, "Owner", Vec2::ZERO);
    give_items(&mut app, owner, ItemKind::SentryKit, 5);
    let sides = [Vec2::X, Vec2::Y, Vec2::NEG_X, Vec2::NEG_Y];
    for side in sides {
        spawn_test_asteroid(&mut app, side * 9.0, 3.0);
    }
    app.update();
    let sentries: Vec<Option<Entity>> = sides
        .iter()
        .map(|&side| use_sentry_kit(&mut app, owner, side))
        .collect();
    assert!(sentries[..3].iter().all(Option::is_some), "{sentries:?}");
    assert_eq!(sentries[3], None);
    assert_eq!(item_count(&app, owner, ItemKind::SentryKit), 2);

    let ticks = app.world().resource::<MachineConfig>().pack_ticks;
    let packed = sentries[1].unwrap();
    pack_up(&mut app, owner, packed, ticks + 5).expect("packed up");
    assert_eq!(item_count(&app, owner, ItemKind::SentryKit), 3);
    app.update();
    let again = use_sentry_kit(&mut app, owner, Vec2::NEG_Y);
    assert!(again.is_some(), "room for another");

    let shot = sentries[0].unwrap();
    hit(&mut app, shot, 1000.0);
    app.update();
    app.update();
    assert!(app.world().get_entity(shot).is_err());
    assert_eq!(app.world().get(owner), Some(&SentriesAtWork(2)));
}

/// Dead and dark once its owner is destroyed, out of the arena or gone, but not while the
/// owner is in the arms of their transport.
#[test]
fn a_ships_sentry_goes_dead_without_its_owner() {
    type Leave = fn(&mut App, Entity);
    let ways: [(&str, bool, Leave); 4] = [
        ("destroyed", true, destroy_ship),
        ("extracted", true, |app, owner| {
            app.world_mut()
                .entity_mut(owner)
                .insert(ShipInactive::Extracted {
                    banked: Substances::NONE,
                });
        }),
        ("disconnected", true, |app, owner| {
            app.world_mut().despawn(owner);
        }),
        ("aboard", false, |app, owner| {
            app.world_mut()
                .entity_mut(owner)
                .insert(ShipInactive::Aboard);
        }),
    ];
    for (name, dead, leave) in ways {
        let mut scene = ship_sentry_scene();
        leave(&mut scene.app, scene.owner);
        for _ in 0..3 {
            scene.app.update();
        }
        let is_dark = scene.app.world().get::<LightSource>(scene.sentry).is_none();
        assert_eq!(is_at_work(&scene.app, scene.sentry), !dead, "{name}");
        assert_eq!(is_dark, dead, "{name}");
    }
}

/// Nobody packs up the arena's, working or dead.
#[test]
fn the_arenas_sentries_cant_be_packed_up() {
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 3.0);
    let sentry = spawn_test_sentry(&mut app, rock, Vec2::NEG_Y);
    app.world_mut().get_mut::<Machine>(sentry).unwrap().state = MachineState::Loose;
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    assert_eq!(pack_up(&mut app, ship, sentry, 32), None);
    assert_eq!(beam_target(&app, ship), Some(sentry));
    assert_eq!(packing(&app, ship), Packing::Idle);
}

/// The same scene as [`ai_keeps_out_of_a_sentrys_reach`]: a peaceful sentry doesn't keep a pilot
/// from the pickup in front of it; one hostile to it does.
#[test]
fn ai_avoids_a_ships_sentry_only_while_it_is_hostile() {
    for hostile in [false, true] {
        let mut app = empty_app();
        let mount = spawn_test_asteroid(&mut app, Vec2::ZERO, 4.0);
        // It has to be there for its sentry to work.
        spawn_named_ship(&mut app, "Owner", Vec2::new(0.0, -200.0));
        let config = app.world().resource::<SentryConfig>().clone();
        app.update();
        let spot = top_of(&app, mount);
        let sentry = kyper_sim::sentry::spawn_ship_sentry(
            &mut app.world_mut().commands(),
            &config,
            Name::new("Owner"),
            spot,
            Isometry2d::IDENTITY,
        );
        app.world_mut().flush();
        let ai = spawn_test_ai(&mut app, Vec2::new(-19.0, 31.5));
        app.world_mut().entity_mut(ai).insert(Name::new("Pilot"));
        // Too far to beam before the pilot has seen the sentry.
        spawn_test_pickup(&mut app, Vec2::new(-2.0, 18.0), test_substances(5));
        spawn_test_pickup(&mut app, Vec2::new(20.0, 33.5), test_substances(3));
        if hostile {
            app.world_mut().write_message(kyper_sim::health::Damage {
                target: sentry,
                amount: 1.0,
                point: Vec2::ZERO,
                direction: Vec2::X,
                area: HitArea::Point,
                source: Some(ai),
                kind: DamageKind::Force,
            });
        }
        run_until(&mut app, 64 * 20, |app| held_substances(app, ai) > 0);
        let expected = if hostile { 3 } else { 5 };
        assert!(is_at_work(&app, sentry));
        assert_eq!(held_substances(&app, ai), expected, "hostile: {hostile}");
        assert_eq!(shield(&app, ai), 100.0);
    }
}

// --- Salvage ---------------------------------------------------------------------------

/// A derelict at `position`, unrotated, whose first spot holds `loot`.
fn spawn_test_derelict(
    app: &mut App,
    kind: DerelictKind,
    position: Vec2,
    loot: kyper_sim::salvage::Loot,
) -> Entity {
    use kyper_sim::salvage::{DerelictLoot, derelict_bundle};
    let config = app.world().resource::<SalvageConfig>().clone();
    let modules = app.world().resource::<ModuleConfig>().clone();
    let bundle = derelict_bundle(
        &mut app.world_mut().resource_mut::<SimRng>(),
        &config,
        &modules,
        kind,
        position,
        0.0,
    );
    let derelict = app.world_mut().spawn(bundle).id();
    app.world_mut().get_mut::<DerelictLoot>(derelict).unwrap().0[0] = loot.into();
    derelict
}

fn spot_state(app: &App, derelict: Entity) -> SpotState {
    app.world().get::<Derelict>(derelict).unwrap().spots[0].state
}

fn salvage_state(app: &App, ship: Entity) -> Salvage {
    *app.world().get::<Salvage>(ship).unwrap()
}

/// Holds the beam on (or off), aimed along `aim`.
fn hold_beam(app: &mut App, ship: Entity, aim: Vec2, held: bool) {
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: held,
        aim,
        ..default()
    });
}

fn spent_spots(app: &App, derelict: Entity) -> usize {
    let derelict = app.world().get::<Derelict>(derelict).unwrap();
    derelict
        .spots
        .iter()
        .filter(|spot| spot.state == SpotState::Open)
        .count()
}

fn loose_items(app: &mut App, kind: ItemKind) -> usize {
    let mut pickups = app.world_mut().query::<&Pickup>();
    pickups
        .iter(app.world())
        .filter(|pickup| **pickup == Pickup::Item(kind))
        .count()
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

fn hatch_contents(app: &App, derelict: Entity, spot: usize) -> kyper_sim::salvage::Loot {
    app.world()
        .get::<kyper_sim::salvage::HatchContents>(derelict)
        .unwrap()
        .of(spot)
        .loot
}

/// A beam on a satellite opens its hatch, which keeps what it holds until the ship takes
/// it.
#[test]
fn a_beam_on_a_satellite_opens_it_and_the_ship_takes_its_loot() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let satellite = spawn_test_derelict(
        &mut app,
        DerelictKind::Satellite,
        Vec2::new(0.0, 12.0),
        Loot::Item(ItemKind::RepairKit),
    );
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    assert_eq!(
        hatch_contents(&app, satellite, 0),
        Loot::Nothing,
        "a sealed hatch shows nothing"
    );
    hold_beam(&mut app, ship, Vec2::Y, true);
    app.update();
    app.update();
    assert!(
        matches!(salvage_state(&app, ship), Salvage::Working { body, spot: 0, .. } if body == satellite)
    );
    let tick = app.world().resource::<SimTick>().0;
    assert!(
        app.world().get::<Exposure>(ship).unwrap().until_tick > tick,
        "salvaging exposes"
    );

    let ticks = app.world().resource::<SalvageConfig>().satellite_ticks;
    run_until(&mut app, ticks + 8, |app| {
        spot_state(app, satellite) == SpotState::Open
    });
    assert_eq!(spot_state(&app, satellite), SpotState::Open);
    for _ in 0..8 {
        app.update();
    }
    assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 0, "it stays");
    assert_eq!(
        hatch_contents(&app, satellite, 0),
        Loot::Item(ItemKind::RepairKit)
    );
    assert_eq!(
        loose_items(&mut app, ItemKind::RepairKit),
        0,
        "nothing spills"
    );
    assert_eq!(
        salvage_state(&app, ship),
        Salvage::Idle,
        "an opened derelict leaves the beam idle"
    );

    press_inventory(
        &mut app,
        ship,
        InventoryAction::TakeFromHatch {
            derelict: satellite,
            spot: 0,
            part: HatchPart::Loot,
        },
    );
    assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 1);
    assert_eq!(hatch_contents(&app, satellite, 0), Loot::Nothing);
}

/// Taking from a hatch needs the beam on its derelict.
#[test]
fn taking_from_a_hatch_needs_the_beam_on_it() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let satellite = spawn_test_derelict(
        &mut app,
        DerelictKind::Satellite,
        Vec2::new(0.0, 12.0),
        Loot::Item(ItemKind::Flare),
    );
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    hold_beam(&mut app, ship, Vec2::Y, true);
    let ticks = app.world().resource::<SalvageConfig>().satellite_ticks;
    run_until(&mut app, ticks + 8, |app| {
        spot_state(app, satellite) == SpotState::Open
    });
    hold_beam(&mut app, ship, Vec2::Y, false);
    app.update();
    press_inventory(
        &mut app,
        ship,
        InventoryAction::TakeFromHatch {
            derelict: satellite,
            spot: 0,
            part: HatchPart::Loot,
        },
    );
    assert_eq!(item_count(&app, ship, ItemKind::Flare), 0);
    assert_eq!(
        hatch_contents(&app, satellite, 0),
        Loot::Item(ItemKind::Flare)
    );
}

#[test]
fn a_beam_on_a_wreck_opens_its_hatches_one_by_one_in_order() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let wreck = spawn_test_derelict(&mut app, DerelictKind::Wreck, Vec2::ZERO, Loot::Nothing);
    app.world_mut()
        .get_mut::<kyper_sim::salvage::DerelictLoot>(wreck)
        .unwrap()
        .0
        .fill(Stowage::from(Loot::Substances {
            kind: SubstanceKind::Brack,
            units: 5,
        }));
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -15.0));
    app.update();
    hold_beam(&mut app, ship, Vec2::Y, true);
    app.update();
    app.update();
    let Salvage::Working { spot: first, .. } = salvage_state(&app, ship) else {
        panic!("the beam starts salvaging");
    };
    assert_eq!(first, 0);
    let revealed = |app: &App| -> Vec<bool> {
        app.world()
            .get::<kyper_sim::salvage::HatchContents>(wreck)
            .unwrap()
            .0
            .iter()
            .map(Option::is_some)
            .collect()
    };
    assert!(!revealed(&app).contains(&true), "nothing is known yet");

    let hatches = app.world().get::<Derelict>(wreck).unwrap().spots.len();
    let ticks = app.world().resource::<SalvageConfig>().wreck_ticks;
    run_until(&mut app, ticks + 4, |app| spent_spots(app, wreck) == 1);
    assert_eq!(spent_spots(&app, wreck), 1, "one hatch at a time");
    app.update();
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances().units(),
        0,
        "the substances stay in the hatch"
    );
    assert_eq!(
        revealed(&app).iter().filter(|known| **known).count(),
        1,
        "only the open hatch shows what it holds"
    );
    assert_eq!(
        hatch_contents(&app, wreck, first),
        Loot::Substances {
            kind: SubstanceKind::Brack,
            units: 5
        }
    );
    assert!(
        matches!(salvage_state(&app, ship), Salvage::Working { spot, .. } if spot != first),
        "on to the next"
    );
    run_until(&mut app, ticks * hatches as u32 + 16, |app| {
        spent_spots(app, wreck) == hatches
    });
    assert_eq!(
        spent_spots(&app, wreck),
        hatches,
        "the beam empties the wreck"
    );
}

#[test]
fn releasing_the_beam_resets_the_hatch_in_progress() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let wreck = spawn_test_derelict(&mut app, DerelictKind::Wreck, Vec2::ZERO, Loot::Nothing);
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -15.0));
    app.update();

    hold_beam(&mut app, ship, Vec2::Y, true);
    app.update();
    app.update();
    let Salvage::Working {
        done_tick: first, ..
    } = salvage_state(&app, ship)
    else {
        panic!("the beam starts salvaging");
    };
    for _ in 0..60 {
        app.update();
    }
    hold_beam(&mut app, ship, Vec2::Y, false);
    app.update();
    assert_eq!(salvage_state(&app, ship), Salvage::Idle, "releasing stops");
    hold_beam(&mut app, ship, Vec2::Y, true);
    app.update();
    app.update();
    let Salvage::Working {
        done_tick: again, ..
    } = salvage_state(&app, ship)
    else {
        panic!("beaming again starts over");
    };
    assert!(again > first + 60, "progress resets");
    assert_eq!(spent_spots(&app, wreck), 0);
}

/// What a ship has no room for stays in the hatch, for anyone whose beam holds the
/// derelict; substances go in as far as they fit, and the rest stays.
#[test]
fn a_hatch_keeps_what_does_not_fit_for_anyone() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let satellite = spawn_test_derelict(
        &mut app,
        DerelictKind::Satellite,
        Vec2::new(0.0, 12.0),
        Loot::Nothing,
    );
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rival = spawn_test_ship(&mut app, Vec2::new(0.0, 24.0));
    let capacity = substance_capacity(&app, ship);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(capacity - 4));
    app.update();
    hold_beam(&mut app, ship, Vec2::Y, true);
    let ticks = app.world().resource::<SalvageConfig>().satellite_ticks;
    run_until(&mut app, ticks + 8, |app| {
        spot_state(app, satellite) == SpotState::Open
    });
    // A hatch of substances: as many as fit go in.
    let rare = |units| Loot::Substances {
        kind: SubstanceKind::Halcene,
        units,
    };
    app.world_mut()
        .get_mut::<kyper_sim::salvage::HatchContents>(satellite)
        .unwrap()
        .0[0] = Some(rare(10).into());
    let take = InventoryAction::TakeFromHatch {
        derelict: satellite,
        spot: 0,
        part: HatchPart::Loot,
    };
    press_inventory(&mut app, ship, take);
    let hold = app.world().get::<Hold>(ship).unwrap().substances();
    assert_eq!(hold.units_of(SubstanceKind::Halcene), 4, "as many as fit");
    assert_eq!(hatch_contents(&app, satellite, 0), rare(6));
    assert_eq!(loose_units(&mut app), 0, "nothing spills");

    // The rest is anyone's: a rival beams the satellite from the other side and takes it.
    hold_beam(&mut app, ship, Vec2::Y, false);
    hold_beam(&mut app, rival, Vec2::NEG_Y, true);
    run_until(&mut app, 64, |app| {
        app.world().get::<TractorBeam>(rival).unwrap().target() == Some(satellite)
    });
    press_inventory(&mut app, rival, take);
    let hold = app.world().get::<Hold>(rival).unwrap().substances();
    assert_eq!(hold.units_of(SubstanceKind::Halcene), 6);
    assert_eq!(hatch_contents(&app, satellite, 0), Loot::Nothing);
}

/// A player who leaves mid-match leaves their ship behind as a derelict, drifting on, with
/// what it carried behind its hatches.
#[test]
fn an_abandoned_ship_becomes_a_derelict_holding_what_it_carried() {
    use avian2d::prelude::LinearVelocity;
    use kyper_sim::item::ItemKind;
    use kyper_sim::salvage::{DerelictLoot, Loot};
    use kyper_sim::weapon::{WeaponKind, Weapons};
    let mut app = empty_app();
    let heavy = StockFitting::Heavy.fitting();
    let ship = spawn_test_ship_of(&mut app, heavy.clone(), Vec2::new(3.0, 4.0));
    let hold_config = app.world().resource::<HoldConfig>().clone();
    let mut entity = app.world_mut().entity_mut(ship);
    let mut hold = entity.get_mut::<Hold>().unwrap();
    hold.set_substances(brack(12));
    assert!(hold.add(Thing::Item(ItemKind::RepairKit), &hold_config));
    assert!(hold.add(Thing::Module(Module::CargoPod), &hold_config));
    entity
        .get_mut::<Weapons>()
        .unwrap()
        .fit(WeaponKind::GrenadeLauncher);
    entity.insert(LinearVelocity(Vec2::new(1.5, 0.0)));

    app.world_mut().trigger(AbandonShip { entity: ship });
    app.world_mut().flush();

    assert!(app.world().get_entity(ship).is_err(), "the ship is gone");
    let (derelict, loot, velocity) = app
        .world_mut()
        .query::<(&Derelict, &DerelictLoot, &LinearVelocity)>()
        .single(app.world())
        .unwrap();
    assert_eq!(derelict.kind, DerelictKind::Ship(heavy));
    let loot: Vec<Loot> = loot.0.iter().map(|stowage| stowage.loot).collect();
    assert_eq!(
        loot,
        [
            Loot::Substances {
                kind: SubstanceKind::Brack,
                units: 12
            },
            Loot::Item(ItemKind::RepairKit),
            Loot::Weapon(WeaponKind::GrenadeLauncher),
            Loot::Module(Module::CargoPod),
        ]
    );
    assert_eq!(derelict.spots.len(), 4);
    assert!(
        derelict
            .spots
            .iter()
            .all(|spot| spot.state == SpotState::Sealed)
    );
    assert_eq!(velocity.0, Vec2::new(1.5, 0.0), "it drifts on");
}

/// The canisters on the mounts of a player who leaves mid-match come off loose with what they
/// hold, for anyone to take.
#[test]
fn an_abandoned_ship_lets_its_mounted_canisters_go() {
    use avian2d::prelude::Position;
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(3.0, 4.0));
    app.update();
    mount_canister(&mut app, ship, 0, 7);
    mount_canister(&mut app, ship, 1, 5);
    let hung = [0, 1].map(|mount| mount_flank(&app, ship, mount));

    app.world_mut().trigger(AbandonShip { entity: ship });
    app.world_mut().flush();

    let mut canisters: Vec<(u32, Vec2)> = app
        .world_mut()
        .query::<(&Canister, &Position)>()
        .iter(app.world())
        .map(|(canister, position)| {
            assert_eq!(canister.custody.owner(), None, "anyone's");
            (canister.substances.units(), position.0)
        })
        .collect();
    canisters.sort_by_key(|(units, _)| std::cmp::Reverse(*units));
    assert_eq!(
        canisters
            .iter()
            .map(|(units, _)| *units)
            .collect::<Vec<_>>(),
        [7, 5]
    );
    for ((_, position), hung) in canisters.iter().zip(hung) {
        assert!(
            position.distance(hung) < 1.5,
            "{position} instead of {hung}"
        );
    }
}

/// Whoever salvages an abandoned free ship finds the cannon it had found, not its own.
#[test]
fn an_abandoned_free_ship_does_not_hold_its_cannon() {
    use kyper_sim::salvage::{DerelictLoot, Loot};
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_spare(&mut app, ship, WeaponKind::Cannon);
    app.world_mut().trigger(AbandonShip { entity: ship });
    app.world_mut().flush();
    let mut loot = app.world_mut().query::<&DerelictLoot>();
    let [stowage] = loot.single(app.world()).unwrap().0[..] else {
        panic!("one hatch, for the cannon")
    };
    assert_eq!(stowage.loot, Loot::Weapon(WeaponKind::Cannon));
}

/// A module taken from a hatch goes into the hold as gear, by its weight; it isn't fitted.
#[test]
fn a_salvaged_module_is_carried_not_fitted() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let satellite = spawn_test_derelict(
        &mut app,
        DerelictKind::Satellite,
        Vec2::new(0.0, 12.0),
        Loot::Module(Module::Engine(Engine::Large)),
    );
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    hold_beam(&mut app, ship, Vec2::Y, true);
    let ticks = app.world().resource::<SalvageConfig>().satellite_ticks;
    run_until(&mut app, ticks + 8, |app| {
        spot_state(app, satellite) == SpotState::Open
    });
    app.update();
    press_inventory(
        &mut app,
        ship,
        InventoryAction::TakeFromHatch {
            derelict: satellite,
            spot: 0,
            part: HatchPart::Loot,
        },
    );
    let hold_config = app.world().resource::<HoldConfig>().clone();
    let hold = app.world().get::<Hold>(ship).unwrap();
    assert_eq!(hold.modules(), [Module::Engine(Engine::Large)]);
    assert_eq!(
        hold.load_grams(&hold_config),
        hold_config.large_engine_grams
    );
    assert_eq!(
        app.world().get::<Fitting>(ship),
        Some(&Fitting::default()),
        "not fitted mid-raid"
    );
}

/// A ship that is out (destroyed, aboard or extracted) leaves nothing behind.
#[test]
fn an_abandoned_ship_that_is_out_leaves_no_derelict() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInactive::Aboard);

    app.world_mut().trigger(AbandonShip { entity: ship });
    app.world_mut().flush();

    assert!(app.world().get_entity(ship).is_err());
    let derelicts = app
        .world_mut()
        .query::<&Derelict>()
        .iter(app.world())
        .count();
    assert_eq!(derelicts, 0);
}

#[test]
fn two_beams_on_one_wreck_work_different_hatches() {
    use kyper_sim::salvage::DerelictLoot;
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let wreck = spawn_test_derelict(&mut app, DerelictKind::Wreck, Vec2::ZERO, Loot::Nothing);
    // All four hatches, whichever one the roll left out.
    let hatches = DerelictKind::Wreck.hatches(&ModuleConfig::default());
    app.world_mut().get_mut::<Derelict>(wreck).unwrap().spots = hatches
        .iter()
        .map(|&offset| SalvageSpot {
            offset,
            state: SpotState::Sealed,
        })
        .collect();
    app.world_mut().get_mut::<DerelictLoot>(wreck).unwrap().0 =
        vec![Loot::Nothing.into(); hatches.len()];
    let a = spawn_test_ship(&mut app, Vec2::new(-1.4, -15.0));
    let b = spawn_test_ship(&mut app, Vec2::new(-14.0, -3.0));
    app.update();
    hold_beam(&mut app, a, Vec2::Y, true);
    hold_beam(&mut app, b, Vec2::X, true);
    app.update();
    app.update();
    let (
        Salvage::Working {
            body: body_a,
            spot: spot_a,
            ..
        },
        Salvage::Working {
            body: body_b,
            spot: spot_b,
            ..
        },
    ) = (salvage_state(&app, a), salvage_state(&app, b))
    else {
        panic!(
            "both beams salvage: {:?}, {:?}",
            salvage_state(&app, a),
            salvage_state(&app, b)
        );
    };
    assert_eq!((body_a, body_b), (wreck, wreck));
    assert_ne!(spot_a, spot_b, "a hatch is worked by one beam at a time");
    assert_eq!(spot_a.min(spot_b), 0, "in order");
    assert_eq!(spot_a.max(spot_b), 1, "in order");
}

#[test]
fn a_wreck_shadows_a_ship() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
    // Star towards +X; the wreck's long side faces it.
    spawn_test_derelict(
        &mut app,
        DerelictKind::Wreck,
        Vec2::new(10.0, 0.0),
        Loot::Nothing,
    );
    let a = spawn_test_ship(&mut app, Vec2::new(4.0, 20.0));
    let b = spawn_test_ship(&mut app, Vec2::new(5.0, 0.0));
    app.update();
    app.update();
    assert!(!sees(&app, a, b), "B is in the wreck's shadow");
    teleport(&mut app, b, Vec2::new(4.0, -12.0));
    assert!(sees(&app, a, b), "B is lit");
}

// --- AI and hazards, items, salvage -----------------------------------------------------

/// A mine sits right between an AI pilot and a pickup. The pilot flies around it without
/// arming it.
#[test]
fn ai_routes_around_a_mine_in_its_path() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let mine = spawn_test_mine(&mut app, Vec2::new(0.0, 15.0));
    spawn_test_pickup(
        &mut app,
        Vec2::new(0.0, 30.0),
        Pickup::Substances {
            kind: SubstanceKind::Brack,
            units: 3,
        },
    );
    run_until(&mut app, 64 * 10, |app| {
        assert_eq!(
            app.world().get::<Mine>(mine),
            Some(&Mine::Idle),
            "the pilot armed the mine"
        );
        app.world().get::<Hold>(ai).unwrap().substances().units() > 0
    });
    assert_eq!(
        app.world().get::<Hold>(ai).unwrap().substances().units(),
        3,
        "the pilot should reach the pickup"
    );
}

fn test_substances(units: u32) -> Pickup {
    Pickup::Substances {
        kind: SubstanceKind::Brack,
        units,
    }
}

fn held_substances(app: &App, ship: Entity) -> u32 {
    app.world().get::<Hold>(ship).unwrap().substances().units()
}

/// A pilot beams substances it wants from afar instead of flying onto them, takes as many as it has
/// room for, and leaves the rest alone.
#[test]
fn ai_beams_the_substances_it_has_room_for() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let chunk = spawn_test_pickup(&mut app, Vec2::new(0.0, 30.0), test_substances(10));
    app.update();
    let capacity = substance_capacity(&app, ai);
    // It would leave with a hold this full otherwise.
    app.world_mut().resource_mut::<AiConfig>().evacuate_fill = 2.0;
    load_substances(&mut app, ai, capacity - 4);
    run_until(&mut app, 64 * 10, |app| units_in(app, chunk) < 10);
    assert_eq!(units_in(&app, chunk), 6);
    assert_eq!(held_substances(&app, ai), capacity);
    let distance = pos(&app, ai).distance(Vec2::new(0.0, 30.0));
    assert!(distance > 10.0, "it flew up to them: {distance} m");
    run_ticks(&mut app, 32);
    assert_ne!(ai_goal(&app, ai), AiGoal::Collect { pickup: chunk });
}

/// Rocks lie, and drift, across the way to a pickup, too close together to miss by luck. The
/// pilot gets there without a hit.
#[test]
fn ai_threads_a_field_of_drifting_rocks() {
    let mut app = empty_app();
    log_impacts(&mut app);
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    for (index, (x, y, radius)) in [
        (0.5, 10.0, 2.5),
        (-8.0, 12.0, 2.0),
        (8.5, 13.0, 2.5),
        (-3.5, 21.0, 2.0),
        (4.5, 22.0, 2.5),
        (-11.0, 23.0, 2.5),
    ]
    .into_iter()
    .enumerate()
    {
        let rock = spawn_test_asteroid(&mut app, Vec2::new(x, y), radius);
        let drift = if index % 2 == 0 { 1.5 } else { -1.5 };
        set_velocity(&mut app, rock, Vec2::new(drift, 0.0));
    }
    spawn_test_pickup(&mut app, Vec2::new(0.0, 34.0), test_substances(3));
    run_until(&mut app, 64 * 12, |app| held_substances(app, ai) > 0);
    assert_eq!(
        held_substances(&app, ai),
        3,
        "it gets there: {}",
        pos(&app, ai)
    );
    assert!(impacts_on(&app, ai).is_empty(), "unharmed");
}

/// A pickup walled in by rocks: the pilot looks for a way in for a while, then leaves it
/// alone and does something else.
#[test]
fn ai_gives_up_on_what_it_cannot_reach() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let walled_in = Vec2::new(0.0, 25.0);
    for index in 0..8 {
        let direction = Vec2::from_angle(index as f32 * std::f32::consts::TAU / 8.0);
        spawn_test_asteroid(&mut app, walled_in + direction * 9.0, 4.5);
    }
    let pickup = spawn_test_pickup(&mut app, walled_in, test_substances(3));
    app.update();
    assert_eq!(ai_goal(&app, ai), AiGoal::Collect { pickup });
    let gave_up = |app: &mut App| ai_goal(app, ai) != AiGoal::Collect { pickup };
    run_until(&mut app, 64 * 30, gave_up);
    assert!(gave_up(&mut app), "still at it, at {}", pos(&app, ai));
    for _ in 0..64 * 5 {
        app.update();
        assert!(gave_up(&mut app), "back at it, at {}", pos(&app, ai));
    }
}

/// A sentry's reach lies between a pilot and a pickup: the pilot flies round it. It leaves
/// a pickup right in front of the gun alone, though that is nearer.
#[test]
fn ai_keeps_out_of_a_sentrys_reach() {
    let mut app = empty_app();
    let mount = spawn_test_asteroid(&mut app, Vec2::ZERO, 4.0);
    let sentry = spawn_test_sentry(&mut app, mount, Vec2::Y);
    let ai = spawn_test_ai(&mut app, Vec2::new(-19.0, 31.5));
    // Too far to beam before the pilot has seen the sentry.
    spawn_test_pickup(&mut app, Vec2::new(-2.0, 18.0), test_substances(5));
    spawn_test_pickup(&mut app, Vec2::new(20.0, 33.5), test_substances(3));
    run_until(&mut app, 64 * 20, |app| {
        assert_eq!(sentry_target(app, sentry), None, "at {}", pos(app, ai));
        held_substances(app, ai) > 0
    });
    assert_eq!(held_substances(&app, ai), 3, "from {}", pos(&app, ai));
    assert_eq!(shield(&app, ai), 100.0);
}

/// A grappler comes for a pilot with nothing else to do but collect: the pilot shoots it
/// down first. One that already holds the ship fares no better.
#[test]
fn ai_shoots_down_a_grappler_that_comes_for_it_or_holds_it() {
    for distance in [28.0, 8.0] {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        // What it would be dragged into.
        spawn_test_asteroid(&mut app, Vec2::new(25.0, 0.0), 4.0);
        let drone = spawn_test_grappler(&mut app, Vec2::new(0.0, distance));
        run_until(&mut app, 64 * 10, |app| {
            app.world().get_entity(drone).is_err()
        });
        assert!(
            app.world().get_entity(drone).is_err(),
            "from {distance} m: {:?}, the pilot on {:?}",
            grappler(&app, drone),
            ai_goal(&app, ai)
        );
        assert_eq!(shield(&app, ai), 100.0, "from {distance} m");
    }
}

/// A scavenger tows substances home past a pilot, which shoots it down and takes them.
#[test]
fn ai_shoots_a_scavenger_for_its_substances() {
    let mut app = empty_app();
    let (_, drone) = spawn_test_nest(&mut app, Vec2::new(0.0, 60.0));
    let substances = spawn_test_pickup(&mut app, Vec2::new(0.0, 115.0), test_substances(4));
    run_until(&mut app, 64 * 15, |app| {
        task(app, drone).load() == Some(substances)
    });
    assert_eq!(task(&app, drone).load(), Some(substances));
    let beside_it = pos(&app, drone) - Vec2::new(20.0, 0.0);
    let ai = spawn_test_ai(&mut app, beside_it);
    run_until(&mut app, 64 * 15, |app| held_substances(app, ai) > 0);
    assert!(
        app.world().get_entity(drone).is_err(),
        "shot down: the pilot at {} is on {:?}, the drone at {} on {:?}",
        pos(&app, ai),
        ai_goal(&app, ai),
        pos(&app, drone),
        task(&app, drone)
    );
    assert_eq!(held_substances(&app, ai), 4);
}

/// A seeker comes for an AI pilot in the open; the pilot shoots it before it gets close.
#[test]
fn ai_shoots_down_a_seeker_hunting_it() {
    for weapon in [WeaponKind::Cannon, WeaponKind::ChargeCannon] {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        fit_weapon(&mut app, ai, weapon);
        let seeker = spawn_test_seeker(&mut app, Vec2::new(0.0, 25.0));
        run_until(&mut app, 64 * 5, |app| {
            app.world().get_entity(seeker).is_err()
        });
        assert!(
            app.world().get_entity(seeker).is_err(),
            "the seeker should be gone ({weapon:?})"
        );
        for _ in 0..4 {
            app.update();
        }
        assert!(
            shield(&app, ai) >= 90.0,
            "the seeker should go off out of reach of the {weapon:?}: {}",
            shield(&app, ai)
        );
    }
}

/// In a fight, a pilot charges its charge cannon fully for every shot, after its reaction
/// time.
#[test]
fn ai_charges_fully_for_every_shot_in_a_fight() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 20.0));
    fit_weapon(&mut app, ai, WeaponKind::ChargeCannon);
    let mut charges = std::collections::BTreeMap::new();
    for _ in 0..64 * 12 {
        app.update();
        // Neither wears down.
        for ship in [ai, enemy] {
            let mut shield = app.world_mut().get_mut::<Shield>(ship).unwrap();
            shield.charge = shield.max;
        }
        let mut shots = app.world_mut().query::<&Projectile>();
        for shot in shots.iter(app.world()).filter(|shot| shot.shooter == ai) {
            let ProjectileKind::Charged { charge } = shot.kind else {
                panic!("a charge cannon fires charged shots, not {:?}", shot.kind);
            };
            charges.insert(shot.fired_tick, charge);
        }
    }
    assert!(
        charges.len() >= 4 && charges.values().all(|&charge| charge == 1.0),
        "fired at tick, charge: {charges:?}"
    );
    let first = *charges.keys().next().unwrap();
    let earliest = app.world().resource::<AiConfig>().reaction_ticks
        + app
            .world()
            .resource::<ChargeCannonConfig>()
            .full_charge_ticks;
    assert!(first >= earliest as u64, "it reacts first: {first}");
}

#[test]
fn ai_uses_a_shield_charge_once_the_shield_breaks() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    give_items(&mut app, ai, ItemKind::ShieldCharge, 2);
    app.update();
    hit(&mut app, ai, 150.0);
    run_until(&mut app, 64, |app| {
        matches!(item_use(app, ai), ItemUse::Using { .. })
    });
    assert!(matches!(
        item_use(&app, ai),
        ItemUse::Using {
            kind: ItemKind::ShieldCharge,
            ..
        }
    ));
    for _ in 0..use_ticks(&app) + 1 {
        app.update();
    }
    assert_eq!(shield(&app, ai), 50.0);
    assert_eq!(
        item_count(&app, ai, ItemKind::ShieldCharge),
        1,
        "one charge is enough to fix a broken shield"
    );
    for _ in 0..64 {
        app.update();
    }
    assert_eq!(
        item_count(&app, ai, ItemKind::ShieldCharge),
        1,
        "the pilot keeps the other for later"
    );
}

#[test]
fn ai_uses_a_repair_kit_when_the_hull_is_low() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    give_items(&mut app, ai, ItemKind::RepairKit, 1);
    app.update();
    app.world_mut().get_mut::<Health>(ai).unwrap().current = 10.0;
    for _ in 0..use_ticks(&app) + 4 {
        app.update();
    }
    assert_eq!(health(&app, ai), app.world().get::<Health>(ai).unwrap().max);
    assert_eq!(item_count(&app, ai, ItemKind::RepairKit), 0);
}

/// A failing engine is worth a kit though the main parts are whole; a broken one isn't, as no
/// kit brings it back.
#[test]
fn ai_repairs_a_failing_engine_but_not_a_broken_one() {
    for (share, kits_left) in [(0.7, 0), (1.0, 1)] {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        give_items(&mut app, ai, ItemKind::RepairKit, 1);
        app.update();
        damage_parts(&mut app, ai, share, is_engine);
        app.world_mut().get_mut::<Shield>(ai).unwrap().charge = 100.0;
        for _ in 0..use_ticks(&app) + 32 {
            app.update();
        }
        let left = item_count(&app, ai, ItemKind::RepairKit);
        assert_eq!(left, kits_left, "engine damaged by {share}");
    }
}

#[test]
fn ai_salvages_a_nearby_satellite() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let satellite = spawn_test_derelict(
        &mut app,
        DerelictKind::Satellite,
        Vec2::new(-12.0, 15.0),
        Loot::Item(ItemKind::RepairKit),
    );
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    run_until(&mut app, 64 * 15, |app| {
        item_count(app, ai, ItemKind::RepairKit) > 0
    });
    assert_eq!(
        spot_state(&app, satellite),
        SpotState::Open,
        "the pilot should salvage the hatch"
    );
    assert_eq!(
        item_count(&app, ai, ItemKind::RepairKit),
        1,
        "and pick up what was inside"
    );
}

/// Materials too, out of a hatch and loose.
#[test]
fn ai_collects_materials() {
    use kyper_sim::salvage::{DerelictLoot, Loot};
    let mut app = empty_app();
    let at = Vec2::new(-12.0, 15.0);
    let satellite = spawn_test_derelict(&mut app, DerelictKind::Satellite, at, Loot::Nothing);
    app.world_mut()
        .get_mut::<DerelictLoot>(satellite)
        .unwrap()
        .0[0]
        .materials = Materials::of(MaterialKind::Electronics, 3);
    let core = Pickup::Material(MaterialKind::DroneCore);
    spawn_test_pickup(&mut app, Vec2::new(14.0, 10.0), core);
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let held = |app: &App| app.world().get::<Hold>(ai).unwrap().materials();
    let mut wanted = Materials::of(MaterialKind::Electronics, 3);
    wanted.add(Materials::of(MaterialKind::DroneCore, 1));
    run_until(&mut app, 64 * 30, |app| held(app) == wanted);
    assert_eq!(held(&app), wanted);
}

// --- AI and the items it launches and drops ----------------------------------------------

/// Puts `goal` into the pilot, which keeps it while nothing better comes up.
fn set_ai_goal(app: &mut App, ai: Entity, goal: AiGoal) {
    app.world_mut().get_mut::<AiPilot>(ai).unwrap().goal = goal;
}

/// Runs for `ticks`, or until the pilot used up its `kind`; whether it did.
fn uses_item(app: &mut App, ai: Entity, kind: ItemKind, ticks: u32) -> bool {
    happens_within(app, ticks, |app| item_count(app, ai, kind) == 0)
}

/// A pilot whose aim is perfect, so a test checks its choices and not its luck.
fn spawn_sharp_ai(app: &mut App, position: Vec2) -> Entity {
    app.world_mut().resource_mut::<AiConfig>().aim_error = 0.0;
    spawn_test_ai(app, position)
}

/// Makes `ship` fly on at `velocity`.
fn fly_on(app: &mut App, ship: Entity, velocity: Vec2) {
    app.world_mut()
        .entity_mut(ship)
        .insert(avian2d::prelude::LinearDamping(0.0));
    set_velocity(app, ship, velocity);
}

/// A rock whose edge comes within `gap` of the line x = 0, left of it.
fn spawn_rock_beside_the_line(app: &mut App, y: f32, gap: f32) -> Entity {
    let rock = spawn_test_asteroid(app, Vec2::new(-20.0, y), 3.0);
    let shape = app.world().get::<AsteroidShape>(rock).unwrap();
    let reach = shape.vertices.iter().map(|v| v.x).fold(0.0, f32::max);
    teleport(app, rock, Vec2::new(-reach - gap, y));
    rock
}

#[test]
fn ai_fires_a_rocket_at_an_enemy_it_can_hit() {
    let mut app = empty_app();
    let ai = spawn_sharp_ai(&mut app, Vec2::ZERO);
    let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 22.0));
    app.update();
    give_items(&mut app, ai, ItemKind::Rocket, 1);
    let reaction = app.world().resource::<AiConfig>().reaction_ticks;
    assert!(
        !uses_item(&mut app, ai, ItemKind::Rocket, reaction - 4),
        "not before its reaction time"
    );
    assert!(uses_item(&mut app, ai, ItemKind::Rocket, 64));
    let own_shield = shield(&app, ai);
    for _ in 0..64 {
        app.update();
    }
    assert!(shield(&app, enemy) < 50.0, "hit: {}", shield(&app, enemy));
    assert_eq!(shield(&app, ai), own_shield, "out of its own blast");
}

/// The pilot sees the enemy past the rock, but the rocket would clip it.
#[test]
fn ai_fires_no_rocket_at_a_rock_in_the_way() {
    let mut app = empty_app();
    let ai = spawn_sharp_ai(&mut app, Vec2::ZERO);
    let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 24.0));
    let rock = spawn_rock_beside_the_line(&mut app, 12.0, 0.2);
    give_items(&mut app, ai, ItemKind::Rocket, 1);
    // The pilot holds still, or it would find a clear line.
    for _ in 0..64 * 3 {
        teleport(&mut app, ai, Vec2::ZERO);
        set_velocity(&mut app, ai, Vec2::ZERO);
        // Its cannon must not push the enemy off or wear it down until it isn't worth a rocket.
        teleport(&mut app, enemy, Vec2::new(0.0, 24.0));
        set_velocity(&mut app, enemy, Vec2::ZERO);
        let mut shield = app.world_mut().get_mut::<Shield>(enemy).unwrap();
        shield.charge = shield.max;
        assert!(sees(&app, ai, enemy));
        assert_eq!(item_count(&app, ai, ItemKind::Rocket), 1);
    }
    app.world_mut().despawn(rock);
    assert!(uses_item(&mut app, ai, ItemKind::Rocket, 64 * 2));
}

/// Too close, the pilot would be in the blast itself; and a wreck of an enemy isn't worth it.
#[test]
fn ai_saves_its_rocket_up_close_and_for_a_fresh_enemy() {
    for (distance, fresh) in [(7.0, true), (22.0, false)] {
        let mut app = empty_app();
        let ai = spawn_sharp_ai(&mut app, Vec2::ZERO);
        let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, distance));
        app.update();
        give_items(&mut app, ai, ItemKind::Rocket, 1);
        for _ in 0..50 {
            teleport(&mut app, ai, Vec2::ZERO);
            teleport(&mut app, enemy, Vec2::new(0.0, distance));
            let mut shield = app.world_mut().get_mut::<Shield>(enemy).unwrap();
            shield.charge = if fresh { shield.max } else { 0.0 };
            let mut health = app.world_mut().get_mut::<Health>(enemy).unwrap();
            health.current = health.max * if fresh { 1.0 } else { 0.5 };
        }
        let goal = ai_goal(&app, ai);
        assert!(
            matches!(goal, AiGoal::Engage { .. }),
            "at {distance} m: {goal:?}, shield {}",
            shield(&app, ai)
        );
        assert_eq!(item_count(&app, ai, ItemKind::Rocket), 1, "at {distance} m");
    }
}

#[test]
fn ai_fires_a_rocket_at_a_loaded_transport() {
    let mut app = empty_app();
    let rival = spawn_test_ship(&mut app, Vec2::new(150.0, -150.0));
    let transport = spawn_test_transport(&mut app, rival, Vec2::ZERO);
    stow(&mut app, transport, 20);
    let ai = spawn_sharp_ai(&mut app, Vec2::new(0.0, -25.0));
    fit_weapon(&mut app, ai, WeaponKind::Cannon);
    app.update();
    give_items(&mut app, ai, ItemKind::Rocket, 1);
    assert!(uses_item(&mut app, ai, ItemKind::Rocket, 64 * 3));
    assert_eq!(ai_goal(&app, ai), AiGoal::Raid { transport });
}

/// An EMP rocket stops an enemy that flies away; one that stays and fights isn't worth it.
#[test]
fn ai_stops_an_escaping_enemy_with_an_emp_rocket() {
    for (velocity, fires) in [(Vec2::new(0.0, 7.0), true), (Vec2::ZERO, false)] {
        let mut app = empty_app();
        let ai = spawn_sharp_ai(&mut app, Vec2::ZERO);
        let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, 18.0));
        app.update();
        give_items(&mut app, ai, ItemKind::EmpRocket, 1);
        fly_on(&mut app, enemy, velocity);
        assert_eq!(
            uses_item(&mut app, ai, ItemKind::EmpRocket, 64 * 2),
            fires,
            "enemy flying at {velocity}"
        );
        if fires {
            run_until(&mut app, 128, |app| {
                controls(app, enemy) != ShipControls::Online
            });
            assert_ne!(controls(&app, enemy), ShipControls::Online, "stopped");
        }
    }
}

/// A fleeing pilot drops its mine in the path of the enemy that chases it, live by the time
/// the enemy gets there; one that only watches gets none.
#[test]
fn ai_mines_the_path_of_a_chaser() {
    for (velocity, drops) in [(Vec2::new(0.0, 8.0), true), (Vec2::ZERO, false)] {
        for kind in [ItemKind::Mine, ItemKind::EmpMine] {
            let mut app = empty_app();
            let ai = spawn_test_ai(&mut app, Vec2::ZERO);
            let enemy = spawn_test_ship(&mut app, Vec2::new(0.0, -26.0));
            app.update();
            app.world_mut().get_mut::<Shield>(ai).unwrap().charge = 0.0;
            give_items(&mut app, ai, kind, 1);
            fly_on(&mut app, enemy, velocity);
            assert_eq!(
                uses_item(&mut app, ai, kind, 64 * 3),
                drops,
                "{kind:?}, enemy flying at {velocity}"
            );
            if drops {
                let full = shield(&app, enemy);
                run_until(&mut app, 64 * 6, |app| {
                    shield(app, enemy) < full || controls(app, enemy) != ShipControls::Online
                });
                assert!(
                    shield(&app, enemy) < full || controls(&app, enemy) != ShipControls::Online,
                    "{kind:?} catches the chaser"
                );
                assert_eq!(controls(&app, ai), ShipControls::Online, "clear of it");
            }
        }
    }
}

/// Getting away unseen, a pilot mines the gap between two rocks it leaves through, not open
/// space.
#[test]
fn ai_mines_a_choke_it_leaves_through() {
    use avian2d::prelude::Position;
    let mut app = empty_app();
    let threat = spawn_test_ship(&mut app, Vec2::new(0.0, -150.0));
    for x in [-7.5, 7.5] {
        spawn_test_asteroid(&mut app, Vec2::new(x, 20.0), 4.0);
    }
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ai, ItemKind::Mine, 1);
    set_ai_goal(
        &mut app,
        ai,
        AiGoal::Flee {
            reason: FleeReason::Outmatched,
            threat,
            hide_at: Vec2::new(0.0, 60.0),
            until_tick: u64::MAX,
        },
    );
    assert!(uses_item(&mut app, ai, ItemKind::Mine, 64 * 6));
    let mine = app
        .world_mut()
        .query_filtered::<&Position, With<Mine>>()
        .single(app.world())
        .unwrap()
        .0;
    assert!(
        mine.distance(Vec2::new(0.0, 20.0)) < 7.0,
        "in the gap or its mouth: {mine}"
    );
}

/// Once a rock stands between it and the enemy, a fleeing pilot sends its decoy off to where
/// it isn't going itself; in the open it keeps it.
#[test]
fn ai_sends_a_decoy_off_its_course_when_breaking_contact() {
    use avian2d::prelude::LinearVelocity;
    use kyper_sim::light::{Contact, ContactKind};
    for covered in [true, false] {
        let mut app = empty_app();
        let threat = spawn_test_ship(&mut app, Vec2::new(0.0, -150.0));
        if covered {
            spawn_test_asteroid(&mut app, Vec2::ZERO, 5.0);
        }
        let ai = spawn_test_ai(&mut app, Vec2::new(0.0, 12.0));
        app.update();
        give_items(&mut app, ai, ItemKind::Decoy, 1);
        set_velocity(&mut app, ai, Vec2::new(0.0, 10.0));
        set_ai_goal(
            &mut app,
            ai,
            AiGoal::Flee {
                reason: FleeReason::Outmatched,
                threat,
                hide_at: Vec2::new(0.0, 60.0),
                until_tick: u64::MAX,
            },
        );
        let tick = tick(&app);
        app.world_mut()
            .get_mut::<Sight>(ai)
            .unwrap()
            .remember(Contact {
                ship: threat,
                position: Vec2::new(0.0, -15.0),
                velocity: Vec2::ZERO,
                tick,
                kind: ContactKind::LostSight,
            });
        assert_eq!(uses_item(&mut app, ai, ItemKind::Decoy, 32), covered);
        if covered {
            app.update();
            let flight = app
                .world_mut()
                .query_filtered::<&LinearVelocity, With<Decoy>>()
                .single(app.world())
                .unwrap()
                .0;
            let course = app.world().get::<LinearVelocity>(ai).unwrap().0;
            assert!(
                flight.angle_to(course).abs() > 0.6,
                "off its own course {course}: {flight}"
            );
        }
    }
}

/// Star towards +X, so a rock at (10, 0) shades (4, 0). A searching pilot shoots its flare
/// there, where it burns near the spot, but not to a spot in starlight.
#[test]
fn ai_lights_a_dark_spot_it_searches_with_a_flare() {
    use avian2d::prelude::Position;
    for (point, fires) in [(Vec2::new(4.0, 0.0), true), (Vec2::new(4.0, -14.0), false)] {
        let mut app = empty_app();
        app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
        spawn_test_asteroid(&mut app, Vec2::new(10.0, 0.0), 4.0);
        let ai = spawn_test_ai(&mut app, point + Vec2::new(0.0, 30.0));
        app.update();
        give_items(&mut app, ai, ItemKind::Flare, 1);
        set_ai_goal(
            &mut app,
            ai,
            AiGoal::Search {
                lead: point,
                heading: Vec2::ZERO,
                point,
                until_tick: u64::MAX,
            },
        );
        assert_eq!(
            uses_item(&mut app, ai, ItemKind::Flare, 32),
            fires,
            "{point}"
        );
        if fires {
            for _ in 0..64 * 4 {
                app.update();
            }
            let flare = app
                .world_mut()
                .query_filtered::<&Position, With<Flare>>()
                .single(app.world())
                .unwrap()
                .0;
            let radius = app.world().resource::<FlareConfig>().light_radius;
            assert!(flare.distance(point) < radius, "lights the spot: {flare}");
        }
    }
}

/// A pilot that lost the enemy it fought behind a rock's shadow sends a probe after it, whose
/// ping it follows.
#[test]
fn ai_looks_for_a_lost_enemy_with_a_probe() {
    on_several_seeds(|seed| {
        let (mut app, observer, target) = visibility_scene();
        app.insert_resource(SimRng::from_seed(seed));
        app.world_mut().despawn(observer);
        // Too far from the shadow to find the enemy there by itself.
        let ai = spawn_test_ai(&mut app, Vec2::new(4.0, 26.0));
        app.update();
        give_items(&mut app, ai, ItemKind::BasicProbe, 1);
        teleport(&mut app, target, Vec2::new(4.0, 8.0));
        run_until(&mut app, 64, |app| {
            matches!(ai_goal(app, ai), AiGoal::Engage { .. })
        });
        // Once it has reacted, it launches things.
        let reaction_ticks = app.world().resource::<AiConfig>().reaction_ticks;
        run_ticks(&mut app, reaction_ticks);
        assert_eq!(item_count(&app, ai, ItemKind::BasicProbe), 1);
        teleport(&mut app, target, Vec2::new(4.0, 0.0));
        assert!(uses_item(&mut app, ai, ItemKind::BasicProbe, 64 * 3));
        run_until(&mut app, 64, |app| {
            !app.world().get::<Sight>(ai).unwrap().tracks.is_empty()
        });
        let tracks = &app.world().get::<Sight>(ai).unwrap().tracks;
        assert!(tracks.iter().any(|track| track.ship == target), "pinged");
    });
}

/// With a full hold, a pilot sends a probe ahead to a zone it can't see into; not to one in
/// plain view.
#[test]
fn ai_probes_an_unseen_zone_before_it_brings_its_load_there() {
    for (zone, launches) in [(Vec2::new(150.0, 0.0), true), (Vec2::new(60.0, 0.0), false)] {
        let mut app = empty_app();
        spawn_test_zone(&mut app, zone);
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        app.update();
        let heavy = heavy_load(&app, ai);
        app.world_mut()
            .get_mut::<Hold>(ai)
            .unwrap()
            .set_substances(brack(heavy));
        give_items(&mut app, ai, ItemKind::BasicProbe, 1);
        assert_eq!(
            uses_item(&mut app, ai, ItemKind::BasicProbe, 64),
            launches,
            "zone at {zone}"
        );
    }
}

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

/// A mining rig of "Rival" on the side of `rock` that faces `direction`.
fn spawn_rivals_rig(app: &mut App, rock: Entity, direction: Vec2) -> Entity {
    let position = pos(app, rock);
    let section = app.world().get::<CrossSection>(rock).unwrap();
    let (surface, normal) = section.nearest_surface(direction * 10.0).unwrap();
    let spot = MachineSpot {
        rock,
        surface: position + surface,
        normal,
    };
    let config = app.world().resource::<RigConfig>().clone();
    let rig = kyper_sim::rig::spawn_rig(
        &mut app.world_mut().commands(),
        &config,
        RigKind::Mining,
        Name::new("Rival"),
        spot,
        Isometry2d::from_translation(position),
    );
    app.world_mut().flush();
    rig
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

// --- AI mining operations --------------------------------------------------------------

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

/// Systems that touch the same data must run in a fixed order, or each app's schedule picks
/// one and same-seed matches (and server and client) drift apart.
#[test]
fn fixed_update_systems_run_in_a_fixed_order() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, SimPlugin::default()));
    app.edit_schedule(FixedUpdate, |schedule| {
        schedule.set_build_settings(bevy::ecs::schedule::ScheduleBuildSettings {
            ambiguity_detection: bevy::ecs::schedule::LogLevel::Error,
            ..default()
        });
    });
    app.finish();
    app.cleanup();
    app.world_mut().run_schedule(FixedUpdate);
}

// --- Towing ----------------------------------------------------------------------------

/// Tows `load` (8 m above the ship) at full thrust straight away from it for `secs`, and
/// returns the load's speed after each second and its mass.
fn tow(app: &mut App, ship: Entity, load: Entity, secs: u32) -> (Vec<f32>, f32) {
    use avian2d::prelude::{ComputedMass, LinearVelocity};
    hold_beam(app, ship, Vec2::Y, true);
    app.update();
    app.update();
    assert!(
        matches!(app.world().get::<TractorBeam>(ship), Some(TractorBeam::Attached { target, .. }) if *target == load)
    );
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        steering: Steering::Absolute { thrust: -Vec2::Y },
        ..default()
    });
    let mut speeds = Vec::new();
    for _ in 0..secs {
        for _ in 0..64 {
            app.update();
        }
        speeds.push(app.world().get::<LinearVelocity>(load).unwrap().length());
    }
    (
        speeds,
        app.world().get::<ComputedMass>(load).unwrap().value(),
    )
}

#[test]
#[ignore = "prints towing speeds for tuning: cargo test --workspace towing_speeds -- --ignored --nocapture"]
fn towing_speeds() {
    use kyper_sim::salvage::Loot;
    for boost in [0.0, ShipConfig::default().towing_boost] {
        for load in ["rock 18", "rock 40", "satellite", "wreck"] {
            let mut app = empty_app();
            app.world_mut().resource_mut::<ShipConfig>().towing_boost = boost;
            let ship = spawn_test_ship(&mut app, Vec2::ZERO);
            let body = match load {
                "rock 18" => spawn_test_asteroid(&mut app, Vec2::new(0.0, 10.0), 2.0),
                "rock 40" => spawn_test_asteroid(&mut app, Vec2::new(0.0, 11.0), 3.0),
                "satellite" => spawn_test_derelict(
                    &mut app,
                    DerelictKind::Satellite,
                    Vec2::new(0.0, 9.0),
                    Loot::Nothing,
                ),
                _ => spawn_test_derelict(
                    &mut app,
                    DerelictKind::Wreck,
                    Vec2::new(0.0, 13.0),
                    Loot::Nothing,
                ),
            };
            app.update();
            let (speeds, mass) = tow(&mut app, ship, body, 8);
            let speeds: Vec<String> = speeds.iter().map(|speed| format!("{speed:5.2}")).collect();
            println!(
                "boost {boost:.2} {load:>9} ({mass:5.1} kg): {}",
                speeds.join(" ")
            );
        }
    }
}

/// A satellite caught by its body or by a wing follows the ship that tows it, also when it
/// is dragged into a rock on the way: its wings neither make it spin nor hang it up.
#[test]
fn a_towed_satellite_gets_past_a_rock_in_its_way() {
    use avian2d::prelude::{AngularVelocity, LinearVelocity, Position};
    use kyper_sim::salvage::Loot;
    for caught_at in [-1.5, 0.0] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let satellite = spawn_test_derelict(
            &mut app,
            DerelictKind::Satellite,
            Vec2::new(-caught_at, 9.0),
            Loot::Nothing,
        );
        // Beside the ship's way, but not the satellite's.
        let rock = spawn_test_asteroid(&mut app, Vec2::new(3.8, -8.0), 3.0);
        app.update();
        hold_beam(&mut app, ship, Vec2::Y, true);
        app.world_mut().get_mut::<ShipInput>(ship).unwrap().steering = Steering::Absolute {
            thrust: -Vec2::Y * 0.3,
        };
        let mut fastest_spin: f32 = 0.0;
        for _ in 0..64 * 6 {
            app.update();
            let spin = app.world().get::<AngularVelocity>(satellite).unwrap().0;
            fastest_spin = fastest_spin.max(spin.abs());
        }
        let world = app.world();
        let y = |entity| world.get::<Position>(entity).unwrap().y;
        let pushed = world.get::<LinearVelocity>(rock).unwrap().length();
        assert!(pushed > 0.0, "caught at {caught_at}: it hits the rock");
        assert_eq!(
            world.get::<TractorBeam>(ship).unwrap().target(),
            Some(satellite),
            "caught at {caught_at}"
        );
        assert!(
            y(satellite) < y(rock) - 10.0,
            "caught at {caught_at}: it is past the rock"
        );
        assert!(fastest_spin < 5.0, "caught at {caught_at}: {fastest_spin}");
    }
}

#[test]
fn the_towing_boost_gets_a_wreck_going_but_it_stays_heavy() {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let wreck = spawn_test_derelict(
        &mut app,
        DerelictKind::Wreck,
        Vec2::new(0.0, 13.0),
        Loot::Nothing,
    );
    app.update();
    let (speeds, _) = tow(&mut app, ship, wreck, 4);
    // Thrust alone gets it to about 0.35 m/s in 4 s.
    assert!(
        (0.8..2.0).contains(&speeds[3]),
        "wreck speed after 4 s of towing: {speeds:?}"
    );
}

/// A network client's sim without the netcode: its match runs on an empty field (the
/// server spawns the world), and the test drives the tick.
fn client_app() -> App {
    let mut app = App::new();
    app.add_plugins((
        MinimalPlugins,
        TransformPlugin,
        SimPlugin {
            role: SimRole::Client,
        },
    ))
    .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
        1.0 / kyper_sim::TICK_HZ,
    )))
    .add_systems(FixedFirst, |mut tick: ResMut<SimTick>| tick.0 += 1);
    app.finish();
    app.cleanup();
    run_on_one_thread(&mut app);
    start_match(&mut app);
    app.update();
    app
}

/// A network client predicts without `SimRng`: a rollback doesn't restore it, so nothing it
/// runs may draw from it. Firing at a rock, calling a transport and salvaging run every
/// predicted system that sits next to an authoritative, random one.
#[test]
fn client_predicts_without_the_rng() {
    let mut app = client_app();
    assert!(!app.world().contains_resource::<SimRng>());

    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 15.0), 2.0);
    let config = app.world().resource::<SalvageConfig>().clone();
    let derelict = kyper_sim::salvage::derelict_bundle(
        &mut SimRng::from_seed(1),
        &config,
        &ModuleConfig::default(),
        DerelictKind::Satellite,
        Vec2::new(0.0, -3.0),
        0.0,
    );
    app.world_mut().spawn(derelict);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        beacon: true,
        attach: true,
        ..default()
    });
    let beacon_ticks = app.world().resource::<TransportConfig>().beacon_hold_ticks;
    for _ in 0..beacon_ticks + 10 {
        app.update();
    }

    let health = app.world().get::<Health>(rock).unwrap();
    assert!(health.current < health.max, "the client predicts the hits");
    let transports = app
        .world_mut()
        .query::<&Transport>()
        .iter(app.world())
        .count();
    assert_eq!(transports, 0, "clients wait for the server's transport");
}

/// Breaks are the server's, so a client keeps a towed rock its prediction destroyed until
/// the pieces arrive; its beam lets go of it right away, as the server's does.
#[test]
fn client_beam_lets_go_of_a_rock_its_prediction_destroyed() {
    let mut app = client_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 0.6);
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        ..default()
    });
    for _ in 0..3 {
        app.update();
    }
    assert!(matches!(
        app.world().get::<TractorBeam>(ship),
        Some(TractorBeam::Attached { .. })
    ));

    hit(&mut app, rock, 1000.0);
    for _ in 0..3 {
        app.update();
    }
    assert!(
        app.world().get_entity(rock).is_ok(),
        "the client doesn't break rocks"
    );
    assert_eq!(
        app.world().get::<TractorBeam>(ship),
        Some(&TractorBeam::Broken)
    );
}

/// A client never despawns what it predicts (shots aside, `kyper_net::shots`): a rollback
/// restores components but not entities, so a despawn the server didn't make would lose the
/// entity on that client for good. It waits for the server's despawn instead: a pickup it
/// takes stays, a mine stays armed past its delay, shot-down drones stay.
#[test]
fn client_leaves_despawns_to_the_server() {
    let mut app = client_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let pickup = spawn_test_pickup(&mut app, Vec2::new(0.0, 3.0), test_substances(4));
    let mine = spawn_test_mine(&mut app, Vec2::new(2.0, 0.0));
    let seeker = spawn_test_seeker(&mut app, Vec2::new(0.0, 40.0));
    let grappler = spawn_test_grappler(&mut app, Vec2::new(0.0, -40.0));
    app.update();
    hit(&mut app, seeker, 1000.0);
    hit(&mut app, grappler, 1000.0);
    beam_pickup(&mut app, ship, pickup);
    tap_take(&mut app, ship, pickup);
    let arm_ticks = app.world().resource::<MineConfig>().arm_ticks;
    for _ in 0..arm_ticks + 10 {
        app.update();
    }

    assert!(
        matches!(app.world().get::<Mine>(mine), Some(Mine::Armed { .. })),
        "the client predicts arming"
    );
    for (name, entity) in [
        ("pickup", pickup),
        ("mine", mine),
        ("seeker", seeker),
        ("grappler", grappler),
    ] {
        assert!(
            app.world().get_entity(entity).is_ok(),
            "the client despawned the {name}"
        );
    }
    assert_eq!(held_substances(&app, ship), 4, "the client predicts taking");
}

// --- Loadouts and hauls ------------------------------------------------------------------

/// The light stock fitting of own modules, a grenade launcher and a shield charge.
fn test_loadout() -> Loadout {
    Loadout {
        fitting: LoadoutFitting::whole(&StockFitting::Light.fitting()),
        own_weapon: Some(WeaponKind::GrenadeLauncher),
        carried: Gear {
            items: vec![ItemKind::ShieldCharge],
            ..default()
        },
    }
}

/// A ram bow, a frame with one engine and strong stern jets of the player's own; the rest is the
/// free ship's, its cannon too.
fn mixed_loadout() -> Loadout {
    let whole = ConditionPercent::WHOLE;
    Loadout {
        fitting: LoadoutFitting::new(OwnParts {
            bow: Some(Bow::Ram),
            fore: vec![OwnSegment::Frame {
                left: Some(OwnPart {
                    kind: Engine::Small,
                    condition: whole,
                }),
                right: None,
            }],
            stern_jets: Some(OwnPart {
                kind: Jets::Strong,
                condition: whole,
            }),
            ..default()
        })
        .unwrap(),
        ..default()
    }
}

/// A ship named `P1`, which takes in [`test_loadout`].
fn spawn_outfitted_ship(app: &mut App, position: Vec2) -> Entity {
    spawn_ship_with(app, position, test_loadout())
}

/// A ship named `P1`, which takes in `loadout`.
fn spawn_ship_with(app: &mut App, position: Vec2, loadout: Loadout) -> Entity {
    app.world_mut()
        .resource_mut::<MatchSettings>()
        .loadouts
        .insert("P1".into(), loadout);
    let ship = spawn_test_ship(app, position);
    app.world_mut().entity_mut(ship).insert(Name::new("P1"));
    app.update();
    ship
}

/// An AI pilot takes over `ship`, to fly another run a second after this one ends.
fn hand_to_pilot(app: &mut App, ship: Entity) {
    app.world_mut().resource_mut::<AiConfig>().next_run = Some(NextRunConfig {
        after_ticks: 64,
        least_left_ticks: 0,
    });
    app.world_mut().entity_mut(ship).insert(AiPilot::default());
}

/// Until the pilot of `ship` is on its next run (see [`hand_to_pilot`]).
fn run_until_next_run(app: &mut App, ship: Entity) {
    run_until(app, 64 + 5, |app| {
        app.world().get::<ShipInactive>(ship).is_none()
    });
    assert!(app.world().get::<ShipInactive>(ship).is_none(), "back");
}

/// What `ship` took into the match.
fn taken_in(app: &App, ship: Entity) -> Gear {
    app.world().get::<TakenIn>(ship).unwrap().0.clone()
}

/// Flies the free loadout: the cannon, an empty hold, the free fitting (once it is
/// built again).
fn is_free(app: &App, ship: Entity) -> bool {
    app.world().get::<Weapons>(ship).unwrap().fitted() == Loadout::FREE_WEAPON
        && app.world().get::<Hold>(ship).unwrap().gear().is_empty()
        && *app.world().get::<Loadout>(ship).unwrap() == Loadout::default()
}

#[test]
fn a_ship_takes_in_its_loadout_and_others_fly_the_free_one() {
    let mut app = empty_app();
    let ship = spawn_outfitted_ship(&mut app, Vec2::ZERO);
    let other = spawn_test_ship(&mut app, Vec2::new(10.0, 0.0));
    app.update();
    assert_eq!(
        app.world().get::<Weapons>(ship).unwrap().active().kind(),
        WeaponKind::GrenadeLauncher
    );
    assert_eq!(
        app.world()
            .get::<Hold>(ship)
            .unwrap()
            .count(ItemKind::ShieldCharge),
        1
    );
    assert_eq!(app.world().get::<Loadout>(ship), Some(&test_loadout()));
    // Built from the loadout's fitting: the light one has no cargo pod.
    assert_eq!(
        app.world().get::<Fitting>(ship),
        Some(&StockFitting::Light.fitting())
    );
    let hold = |ship| substance_capacity(&app, ship);
    assert!(hold(ship) < hold(other), "{} {}", hold(ship), hold(other));
    assert!(
        is_free(&app, other),
        "a ship not listed flies the free loadout"
    );
    assert_eq!(app.world().get::<Fitting>(other), Some(&Fitting::default()));
}

#[test]
fn an_extracted_ship_brings_its_loadout_out_and_comes_back_free() {
    let mut app = small_arena_app();
    let ship = spawn_outfitted_ship(&mut app, Vec2::new(0.0, -12.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(7));
    start_docking(&mut app, ship, transport);
    run_until(&mut app, 64 * 15, |app| {
        app.world().get::<ShipInactive>(ship).is_some()
    });
    assert_eq!(
        app.world().get::<ShipInactive>(ship),
        Some(&ShipInactive::Aboard)
    );
    hand_to_pilot(&mut app, ship);
    run_until(&mut app, 64 * 25, |app| {
        app.world().get_entity(transport).is_err()
    });
    assert!(matches!(
        app.world().get::<ShipInactive>(ship),
        Some(ShipInactive::Extracted { banked, .. }) if banked.units() == 7
    ));
    let haul_parts = app
        .world()
        .get::<Haul>(ship)
        .unwrap()
        .extracted_parts
        .clone();
    assert_eq!(
        app.world().get::<Haul>(ship),
        Some(&Haul {
            extracted: Gear {
                substances: brack(7),
                ..test_loadout().gear()
            },
            extracted_parts: haul_parts,
        })
    );
    assert!(is_free(&app, ship), "it left everything in the haul");
    assert_eq!(taken_in(&app, ship), test_loadout().gear());

    run_until_next_run(&mut app, ship);
    assert!(is_free(&app, ship), "it comes back with the free loadout");
    app.update();
    assert_eq!(
        app.world().get::<Fitting>(ship),
        Some(&Fitting::default()),
        "and the free fitting: its own modules went into the haul"
    );

    // Its next run takes nothing in and, lost, takes nothing away.
    destroy_ship(&mut app, ship);
    assert_eq!(taken_in(&app, ship), test_loadout().gear());
    let extracted = &app.world().get::<Haul>(ship).unwrap().extracted;
    assert_eq!(extracted.substances, brack(7));
    assert_eq!(extracted.count(ItemKind::ShieldCharge), 1);
}

#[test]
fn a_destroyed_ship_loses_its_loadout() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_outfitted_ship(&mut app, Vec2::ZERO);
    hand_to_pilot(&mut app, ship);
    destroy_ship(&mut app, ship);
    assert_eq!(app.world().get::<Haul>(ship), Some(&Haul::default()));
    assert_eq!(taken_in(&app, ship), test_loadout().gear());
    assert!(is_free(&app, ship));
    let mut dropped = app.world_mut().query::<&Pickup>();
    let mut dropped: Vec<Pickup> = dropped.iter(app.world()).cloned().collect();
    dropped.sort_by_key(|pickup| format!("{pickup:?}"));
    assert_eq!(
        dropped,
        [
            Pickup::Item(ItemKind::ShieldCharge),
            Pickup::Module(Module::Bow(Bow::Basic)),
            Pickup::Module(Module::Core(Core::Basic)),
            Pickup::Module(Module::Engine(Engine::Large)),
            Pickup::Module(Module::Jets(Jets::Basic)),
            Pickup::Module(Module::Jets(Jets::Basic)),
            Pickup::Module(Module::Stern),
            Pickup::Weapon(WeaponKind::GrenadeLauncher)
        ],
        "what it carried and its own modules drop for others to find"
    );

    // A pilot's next run is with the free loadout, which costs nothing to lose.
    run_until_next_run(&mut app, ship);
    destroy_ship(&mut app, ship);
    assert_eq!(
        taken_in(&app, ship),
        test_loadout().gear(),
        "taken in once, for the first run"
    );
}

/// The modules in `gear`, sorted.
fn sorted_modules(gear: &Gear) -> Vec<Module> {
    let mut modules = gear.modules.clone();
    modules.sort();
    modules
}

/// Destroyed, abandoned, stranded or extracted: only the player's own parts are lost, dropped,
/// salvaged or banked, whatever became of the free ones, and the next run is on the free ship.
#[test]
fn free_parts_leave_a_match_by_no_way() {
    let own = sorted_modules(&mixed_loadout().gear());
    assert_eq!(own.len(), 4);

    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_ship_with(&mut app, Vec2::ZERO, mixed_loadout());
    app.update();
    assert_eq!(
        app.world().get::<Fitting>(ship),
        Some(&mixed_loadout().fitting.fitting())
    );
    assert_eq!(sorted_modules(&taken_in(&app, ship)), own);
    hand_to_pilot(&mut app, ship);
    destroy_ship(&mut app, ship);
    let mut dropped = Gear::default();
    for pickup in pickups(&mut app) {
        let Pickup::Module(module) = pickup else {
            panic!("{pickup:?} dropped");
        };
        dropped.modules.push(module);
    }
    assert_eq!(sorted_modules(&dropped), own, "destroyed");
    assert_eq!(app.world().get::<Haul>(ship), Some(&Haul::default()));
    run_until_next_run(&mut app, ship);
    app.update();
    assert!(is_free(&app, ship));
    assert_eq!(app.world().get::<Fitting>(ship), Some(&Fitting::default()));
    destroy_ship(&mut app, ship);
    assert_eq!(pickups(&mut app).len(), own.len(), "nothing more");

    let mut app = empty_app();
    let ship = spawn_ship_with(&mut app, Vec2::ZERO, mixed_loadout());
    app.update();
    app.world_mut()
        .trigger(kyper_sim::salvage::AbandonShip { entity: ship });
    app.world_mut().flush();
    let mut loot = app.world_mut().query::<&kyper_sim::salvage::DerelictLoot>();
    let mut left = Gear::default();
    for stowage in &loot.single(app.world()).unwrap().0 {
        let kyper_sim::salvage::Loot::Module(module) = stowage.loot else {
            panic!("{stowage:?} left aboard");
        };
        left.modules.push(module);
    }
    assert_eq!(sorted_modules(&left), own, "abandoned");

    let mut app = empty_app();
    end_match_in_ticks(&mut app, 4);
    spawn_ship_with(&mut app, Vec2::ZERO, mixed_loadout());
    run_until(&mut app, 16, |app| match_state(app) == MatchState::Idle);
    let results = app.world().resource::<MatchResults>();
    let result = results.ships.iter().find(|ship| ship.name == "P1").unwrap();
    assert_eq!(result.fate, ShipFate::Stranded);
    assert_eq!(sorted_modules(&result.taken_in), own);
    assert_eq!(result.haul, Haul::default());

    let mut app = small_arena_app();
    let ship = spawn_ship_with(&mut app, Vec2::new(4.0, -14.0), mixed_loadout());
    app.update();
    // The free ship's engine, pod and bow jets among them.
    damage_parts(&mut app, ship, 0.5, |_| true);
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    start_docking(&mut app, ship, transport);
    run_until(&mut app, 64 * 40, |app| {
        app.world().get_entity(transport).is_err()
    });
    let haul = app.world().get::<Haul>(ship).unwrap();
    assert_eq!(
        sorted_modules(&haul.extracted),
        [Module::Bow(Bow::Ram), Module::Frame]
    );
    let engine = Module::Engine(Engine::Small);
    let jets = Module::Jets(Jets::Strong);
    let mut parts = haul.extracted.damaged_parts.clone();
    parts.sort();
    assert_eq!(parts, [damaged_part(engine, 50), damaged_part(jets, 50)]);
    assert!(haul.extracted.weapons.is_empty());
    let listed = haul.extracted_parts.iter().map(|part| part.module);
    assert_eq!(listed.collect::<Vec<_>>(), [engine, jets]);
    assert!(is_free(&app, ship));
}

fn pickups(app: &mut App) -> Vec<Pickup> {
    let mut pickups = app.world_mut().query::<&Pickup>();
    pickups.iter(app.world()).cloned().collect()
}

/// Puts a spare `kind` into the ship's hold, as if found.
fn give_spare(app: &mut App, ship: Entity, kind: WeaponKind) {
    let config = app.world().resource::<HoldConfig>().clone();
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    assert!(hold.add(Thing::Weapon(kind), &config));
}

/// Anyone has the free loadout for nothing, so it isn't loot: neither the free fitting's
/// modules nor its cannon drop, or are lost.
#[test]
fn the_free_loadout_drops_nothing() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    destroy_ship(&mut app, ship);
    assert_eq!(pickups(&mut app), []);
    assert_eq!(app.world().get::<Haul>(ship), Some(&Haul::default()));
    assert!(taken_in(&app, ship).is_empty());
}

/// Of two cannons aboard the free ship one is the ship's own; the found one is real.
#[test]
fn a_cannon_found_with_the_free_ship_drops() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_spare(&mut app, ship, WeaponKind::Cannon);
    destroy_ship(&mut app, ship);
    assert_eq!(pickups(&mut app), [Pickup::Weapon(WeaponKind::Cannon)]);
    assert!(taken_in(&app, ship).is_empty());
}

/// What the free ship at (0, -12) banks when it leaves on a transport with `spares`.
fn weapons_extracted_with(spares: &[WeaponKind]) -> Vec<WeaponKind> {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -12.0));
    app.update();
    for &kind in spares {
        give_spare(&mut app, ship, kind);
    }
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: Vec2::Y * 0.5,
        },
        ..default()
    });
    run_until(&mut app, 64 * 25, |app| {
        app.world().get_entity(transport).is_err()
    });
    assert!(matches!(
        app.world().get::<ShipInactive>(ship),
        Some(ShipInactive::Extracted { .. })
    ));
    assert!(is_free(&app, ship));
    app.world()
        .get::<Haul>(ship)
        .unwrap()
        .extracted
        .weapons
        .clone()
}

#[test]
fn extracting_banks_found_cannons_but_not_the_free_one() {
    assert_eq!(weapons_extracted_with(&[]), []);
    assert_eq!(
        weapons_extracted_with(&[WeaponKind::Cannon]),
        [WeaponKind::Cannon]
    );
}

/// Thrown out, the free ship's cannon is gone, or a friend could sell it; a found one is a
/// pickup.
#[test]
fn the_free_cannon_cannot_be_handed_on() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_spare(&mut app, ship, WeaponKind::ChargeCannon);
    give_spare(&mut app, ship, WeaponKind::Cannon);
    press_inventory(
        &mut app,
        ship,
        InventoryAction::Equip(WeaponKind::ChargeCannon),
    );
    let throw_out = InventoryAction::Drop {
        thing: Thing::Weapon(WeaponKind::Cannon),
        count: 1,
    };
    press_inventory(&mut app, ship, throw_out);
    assert_eq!(pickups(&mut app), [Pickup::Weapon(WeaponKind::Cannon)]);
    press_inventory(&mut app, ship, throw_out);
    assert!(spare_weapons(&app, ship).is_empty());
    assert_eq!(
        pickups(&mut app).len(),
        1,
        "the last one was the ship's own"
    );
}

/// An AI ship that starts with another weapon carries a cannon to fall back on, still has
/// room to mine into with a mining rig aboard, and a kill drops both weapons, the rig and its
/// own modules.
#[test]
fn an_ai_ship_starts_with_gear_of_its_own_and_drops_it() {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, SimPlugin::default()))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / kyper_sim::TICK_HZ,
        )))
        .insert_resource(MatchSettings {
            ai_count: 1,
            seed: Some(1),
            ..default()
        })
        .insert_resource(AiConfig {
            starting_gear: StartingGearOdds {
                weapons: vec![(1.0, WeaponKind::ChargeCannon)],
                shapes: vec![(1.0, StockFitting::Light)],
                bows: vec![(1.0, Bow::Ram)],
                mining_rig_chance: 1.0,
                prospector_chance: 1.0,
                ..default()
            },
            ..default()
        });
    spare_what_is_aboard(&mut app);
    app.finish();
    app.cleanup();
    run_on_one_thread(&mut app);
    start_match(&mut app);
    app.update();
    app.update();
    let ship = app
        .world_mut()
        .query_filtered::<Entity, With<AiPilot>>()
        .single(app.world())
        .unwrap();
    assert_eq!(active_weapon(&app, ship), WeaponKind::ChargeCannon);
    assert_eq!(spare_weapons(&app, ship), [WeaponKind::Cannon]);
    let loadout = app.world().get::<Loadout>(ship).unwrap().clone();
    assert_eq!(loadout.own_weapon, Some(WeaponKind::ChargeCannon));
    let fitting = app.world().get::<Fitting>(ship).unwrap().clone();
    assert_eq!(fitting.spine().bow, Bow::Ram);
    assert_eq!(fitting.spine().segment_count(), 0, "the light shape");
    assert_eq!(loadout.fitting, LoadoutFitting::whole(&fitting));
    assert_eq!(
        loadout.carried.items,
        [ItemKind::MiningRig, ItemKind::Prospector]
    );
    assert_eq!(item_count(&app, ship, ItemKind::MiningRig), 1);
    assert_eq!(item_count(&app, ship, ItemKind::Prospector), 1);
    assert_eq!(taken_in(&app, ship), loadout.gear());
    // The spare goes into the hold the fitting sized, not one without room.
    let hold_config = app.world().resource::<HoldConfig>().clone();
    let hold = app.world().get::<Hold>(ship).unwrap();
    assert!(hold.room_for_substances(&hold_config) > 0);
    assert!(hold.fill(&hold_config) < app.world().resource::<AiConfig>().evacuate_fill);

    destroy_ship(&mut app, ship);
    let mut dropped_weapons = Vec::new();
    let mut dropped_modules = Vec::new();
    let mut dropped_items = Vec::new();
    for pickup in app.world_mut().query::<&Pickup>().iter(app.world()) {
        match pickup {
            Pickup::Weapon(kind) => dropped_weapons.push(*kind),
            Pickup::Module(module) => dropped_modules.push(*module),
            Pickup::Item(kind) => dropped_items.push(*kind),
            Pickup::DamagedPart(part) => panic!("{part:?} of an unhurt ship"),
            Pickup::Valuable(kind) => panic!("{kind:?} of a ship without any"),
            Pickup::Material(kind) => panic!("{kind:?} of a ship without any"),
            Pickup::Substances { .. } => {}
        }
    }
    dropped_weapons.sort();
    assert_eq!(
        dropped_weapons,
        [WeaponKind::Cannon, WeaponKind::ChargeCannon]
    );
    dropped_items.sort_by_key(|kind| *kind as usize);
    let mut carried_items = loadout.carried.items.clone();
    carried_items.sort_by_key(|kind| *kind as usize);
    assert_eq!(dropped_items, carried_items);
    let mut own_modules = fitting.spine().modules();
    own_modules.sort();
    dropped_modules.sort();
    assert_eq!(dropped_modules, own_modules);
    assert!(dropped_modules.contains(&Module::Bow(Bow::Ram)));
}

/// A ship named `P1` that takes in [`test_loadout`] and found a cargo pod.
fn spawn_outfitted_ship_with_found_pod(app: &mut App, position: Vec2) -> Entity {
    let ship = spawn_outfitted_ship(app, position);
    let hold_config = app.world().resource::<HoldConfig>().clone();
    let mut hold = app.world_mut().get_mut::<Hold>(ship).unwrap();
    assert!(hold.add(Thing::Module(Module::CargoPod), &hold_config));
    ship
}

#[test]
fn an_extracted_ship_brings_out_the_modules_it_found() {
    let mut app = small_arena_app();
    let ship = spawn_outfitted_ship_with_found_pod(&mut app, Vec2::new(0.0, -12.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    start_docking(&mut app, ship, transport);
    run_until(&mut app, 64 * 25, |app| {
        app.world().get_entity(transport).is_err()
    });
    let haul = app.world().get::<Haul>(ship).unwrap();
    assert_eq!(haul.extracted.module_count(Module::CargoPod), 1, "the pod");
    let mut own = test_loadout().gear();
    own.modules.push(Module::CargoPod);
    assert_eq!(
        haul.extracted.modules.len(),
        own.modules.len(),
        "and its own modules"
    );
    assert_eq!(taken_in(&app, ship), test_loadout().gear());
    assert!(app.world().get::<Hold>(ship).unwrap().modules().is_empty());
}

#[test]
fn a_destroyed_ship_drops_the_modules_it_found_for_others() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let ship = spawn_outfitted_ship_with_found_pod(&mut app, Vec2::ZERO);
    destroy_ship(&mut app, ship);
    assert_eq!(
        taken_in(&app, ship),
        test_loadout().gear(),
        "the pod was never the player's, so it is no loss"
    );
    let pods: Vec<Entity> = app
        .world_mut()
        .query::<(Entity, &Pickup)>()
        .iter(app.world())
        .filter(|(_, pickup)| **pickup == Pickup::Module(Module::CargoPod))
        .map(|(entity, _)| entity)
        .collect();
    let [pod] = pods[..] else {
        panic!("one pod dropped: {pods:?}")
    };

    // A rival flies up to it and takes it.
    let rival = spawn_test_ship(&mut app, Vec2::new(30.0, 0.0));
    app.update();
    let at = pos(&app, pod);
    app.world_mut()
        .entity_mut(rival)
        .insert(avian2d::prelude::Position(at + at.normalize() * 3.0));
    beam_pickup(&mut app, rival, pod);
    press_inventory(&mut app, rival, InventoryAction::Take(pod));
    assert!(app.world().get_entity(pod).is_err());
    assert!(
        app.world()
            .get::<Hold>(rival)
            .unwrap()
            .modules()
            .contains(&Module::CargoPod)
    );
}

/// Substances out of the stash go into the hold like anything else, and are lost like it: they
/// float loose in a canister.
#[test]
fn substances_taken_in_are_in_the_hold_and_lost_with_the_ship() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let mut loadout = test_loadout();
    loadout.carried.substances = brack(20);
    app.world_mut()
        .resource_mut::<MatchSettings>()
        .loadouts
        .insert("P1".into(), loadout.clone());
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.world_mut().entity_mut(ship).insert(Name::new("P1"));
    app.update();
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances(),
        brack(20)
    );

    destroy_ship(&mut app, ship);
    let haul = app.world().get::<Haul>(ship).unwrap();
    assert_eq!(taken_in(&app, ship).substances, brack(20));
    assert!(haul.extracted.is_empty());
    let loose: Vec<Substances> = canisters(&mut app)
        .into_iter()
        .map(|(_, canister)| canister.substances)
        .collect();
    assert_eq!(loose, [brack(20)]);
}

#[test]
fn the_results_say_what_a_stranded_ship_took_in_and_that_nothing_came_out() {
    let mut app = empty_app();
    end_match_in_ticks(&mut app, 4);
    spawn_outfitted_ship(&mut app, Vec2::ZERO);
    run_until(&mut app, 16, |app| match_state(app) == MatchState::Idle);
    let results = app.world().resource::<MatchResults>();
    let result = results.ships.iter().find(|ship| ship.name == "P1").unwrap();
    assert_eq!(result.fate, ShipFate::Stranded);
    assert_eq!(result.taken_in, test_loadout().gear());
    assert_eq!(result.haul, Haul::default());
}

// --- Guards ----------------------------------------------------------------------------

/// A match without AI whose Guards come in by `schedule`.
fn guard_match_app(schedule: GuardSchedule, secs: u64) -> App {
    let mut app = match_app(MatchSettings {
        ai_count: 0,
        duration: Duration::from_secs(secs),
        seed: Some(0x6b_7970_6572),
        ..default()
    });
    app.world_mut().resource_mut::<GuardConfig>().schedule = schedule;
    app
}

fn guard_ships(app: &mut App) -> Vec<Entity> {
    app.world_mut()
        .query_filtered::<Entity, With<GuardShip>>()
        .iter(app.world())
        .collect()
}

fn count<T: Component>(app: &mut App) -> usize {
    app.world_mut().query::<&T>().iter(app.world()).count()
}

/// A squad of `alert` with its ships at `slots` (the first the leader), heading `inward`;
/// its ships.
fn spawn_test_squad(app: &mut App, alert: GuardAlert, slots: &[Vec2], inward: Vec2) -> Vec<Entity> {
    let config = app.world().resource::<GuardConfig>().clone();
    let stage = alert.stage(&config).unwrap().clone();
    let ship_config = app.world().resource::<ShipConfig>().clone();
    let now = tick(app);
    let squad = app
        .world_mut()
        .resource_scope(|world, mut rng: Mut<SimRng>| {
            let mut commands = world.commands();
            spawn_squad_at(
                &mut commands,
                &mut rng,
                &config,
                &stage,
                &ship_config,
                slots,
                Dir2::new(inward).unwrap(),
                now,
                1,
            )
        });
    app.world_mut().flush();
    app.world()
        .get::<GuardSquad>(squad)
        .unwrap()
        .members
        .clone()
}

fn role(app: &App, guard: Entity) -> GuardRole {
    app.world().get::<GuardShip>(guard).unwrap().role
}

/// Squads and scouts never warp in inside an extraction zone: here six round the edge.
#[test]
fn guards_arrive_outside_the_extraction_zones() {
    for seed in 1..=3 {
        let mut app = guard_match_app(GuardSchedule::Fixed(GuardAlert::Lockdown), 60);
        app.world_mut().resource_mut::<MatchSettings>().seed = Some(seed);
        app.world_mut().resource_mut::<ExtractionZoneConfig>().count = 0;
        // All of them within half a second.
        let mut config = app.world_mut().resource_mut::<GuardConfig>();
        config.arrival_interval_ticks = 2;
        config.scout.arrival_interval_ticks = 2;
        app.update();
        let arena = app.world().resource::<ArenaConfig>().clone();
        let zones: Vec<ExtractionZone> = (0..6)
            .map(|index| {
                let around = Vec2::from_angle(index as f32 * std::f32::consts::TAU / 6.0);
                ExtractionZone::new(arena.nearest_cell(around * 1e3))
            })
            .collect();
        for &zone in &zones {
            app.world_mut().spawn(zone);
        }
        let config = app.world().resource::<GuardConfig>().clone();
        // Where each Guard is when it first shows up.
        let mut arrivals: std::collections::HashMap<Entity, Vec2> = Default::default();
        for _ in 0..32 {
            app.update();
            let mut q = app.world_mut().query_filtered::<
                (Entity, &avian2d::prelude::Position),
                Or<(With<GuardShip>, With<GuardScout>)>,
            >();
            for (guard, at) in q.iter(app.world()) {
                arrivals.entry(guard).or_insert(at.0);
            }
        }
        for at in arrivals.values() {
            assert!(
                zones.iter().all(|zone| zone.is_clear(*at, 2.0)),
                "seed {seed}: a Guard came in at {at}"
            );
            assert!(
                arena.is_inside(ArenaPart::Whole, *at, config.edge_inset - 0.5),
                "seed {seed}: a Guard came in partly outside at {at}"
            );
        }
        let seen = arrivals.len();
        assert!(seen >= 3, "seed {seed}: Guards came in ({seen})");
    }
}

/// Nobody comes before the Patrol stage; then a squad warps in at the edge, heading
/// inwards, and the Guards stay out of the results.
#[test]
fn guards_arrive_at_the_edge_once_patrol_starts() {
    let mut app = guard_match_app(GuardSchedule::Clock, 8);
    app.update();
    let config = app.world().resource::<GuardConfig>().clone();
    let running = *app.world().resource::<RunningMatch>();
    assert_eq!(
        running.guard_alert(&config, tick(&app)),
        Some(GuardAlert::Unaware)
    );
    let patrol = running.next_guard_alert(&config, tick(&app)).unwrap();
    assert_eq!(patrol.stage, GuardAlert::Patrol);
    while tick(&app) + 1 < patrol.tick {
        app.update();
        assert!(guard_ships(&mut app).is_empty(), "no Guards before Patrol");
    }
    run_until(&mut app, 8, |app| !guard_ships(app).is_empty());
    let guards = guard_ships(&mut app);
    assert_eq!(guards.len(), 2, "a Patrol squad is a pair");
    assert_eq!(count::<GuardSquad>(&mut app), 1);
    assert_eq!(count::<GuardArrival>(&mut app), 1);
    let arena = app.world().resource::<ArenaConfig>().clone();
    for &guard in &guards {
        let at = pos(&app, guard);
        assert!(
            arena.distance_to_edge(ArenaPart::Whole, at) < config.edge_inset + 2.0,
            "they come in at the edge: {at}"
        );
        let velocity = app
            .world()
            .get::<avian2d::prelude::LinearVelocity>(guard)
            .unwrap()
            .0;
        assert!(
            velocity.normalize().dot(-*arena.nearest_edge(at).outward) > 0.9,
            "heading inwards: {velocity} at {at}"
        );
        assert!(app.world().get::<AiPilot>(guard).is_none());
    }
    // Halfway through, still the one squad: Patrol allows no more.
    for _ in 0..64 {
        app.update();
    }
    assert_eq!(count::<GuardSquad>(&mut app), 1);

    run_until(&mut app, 64 * 8, |app| match_state(app) == MatchState::Idle);
    let results = app.world().resource::<MatchResults>();
    assert!(
        results
            .ships
            .iter()
            .all(|ship| !ship.name.starts_with("Guard")),
        "the Guards are no players: {:?}",
        results.ships
    );
}

/// In Lockdown, squads keep coming until three are in, and no more.
#[test]
fn lockdown_brings_in_squads_up_to_its_cap() {
    let mut app = guard_match_app(GuardSchedule::Fixed(GuardAlert::Lockdown), 60);
    app.world_mut()
        .resource_mut::<GuardConfig>()
        .arrival_interval_ticks = 2;
    for _ in 0..16 {
        app.update();
    }
    assert_eq!(count::<GuardSquad>(&mut app), 3);
    let sizes: Vec<usize> = app
        .world_mut()
        .query::<&GuardSquad>()
        .iter(app.world())
        .map(|squad| squad.members.len())
        .collect();
    assert!(
        sizes.iter().all(|size| (3..=4).contains(size)),
        "Lockdown squads of 3 or 4: {sizes:?}"
    );
}

/// A Patrol squad's shots deal less than a cannon's damage, a Lockdown squad's the full.
#[test]
fn guard_shots_are_weaker_early() {
    let bolt_damage = |alert: GuardAlert| -> f32 {
        let mut app = empty_app();
        spawn_test_ship(&mut app, Vec2::ZERO);
        let guards = spawn_test_squad(
            &mut app,
            alert,
            &[Vec2::new(0.0, 25.0), Vec2::new(8.0, 25.0)],
            Vec2::NEG_Y,
        );
        let mut shots = app.world_mut().query::<&Projectile>();
        for _ in 0..64 * 4 {
            app.update();
            if let Some(shot) = shots
                .iter(app.world())
                .find(|shot| guards.contains(&shot.shooter))
            {
                let Payload::Impact { damage, .. } = shot.payload else {
                    panic!("a cannon bolt: {:?}", shot.payload);
                };
                return damage;
            }
        }
        panic!("the {alert:?} squad never fired");
    };
    let cannon = CannonConfig::default().damage;
    let patrol = GuardConfig::default().patrol.firepower;
    assert!(patrol < 1.0);
    assert_eq!(bolt_damage(GuardAlert::Patrol), cannon * patrol);
    assert_eq!(bolt_damage(GuardAlert::Lockdown), cannon);
}

/// A squad that sees a ship splits into an anchor, a flanker about 90° round the target
/// from it, and a cutter, and opens fire after its reaction time.
#[test]
fn squad_engages_with_anchor_flanker_and_cutter() {
    let mut app = empty_app();
    let target = spawn_test_ship(&mut app, Vec2::ZERO);
    let guards = spawn_test_squad(
        &mut app,
        GuardAlert::Lockdown,
        &[
            Vec2::new(0.0, 30.0),
            Vec2::new(8.0, 30.0),
            Vec2::new(-8.0, 30.0),
        ],
        Vec2::NEG_Y,
    );
    run_until(&mut app, 64, |app| {
        guards
            .iter()
            .all(|&guard| role(app, guard) != GuardRole::Formation)
    });
    let with_role = |app: &App, wanted: GuardRole| -> Vec<Entity> {
        guards
            .iter()
            .copied()
            .filter(|&guard| role(app, guard) == wanted)
            .collect()
    };
    let (anchors, flankers, cutters) = (
        with_role(&app, GuardRole::Anchor),
        with_role(&app, GuardRole::Flanker),
        with_role(&app, GuardRole::Cutter),
    );
    assert_eq!(
        (anchors.len(), flankers.len(), cutters.len()),
        (1, 1, 1),
        "one of each role"
    );
    for _ in 0..64 * 4 {
        app.update();
    }
    let target_at = pos(&app, target);
    let angle = (pos(&app, anchors[0]) - target_at)
        .angle_to(pos(&app, flankers[0]) - target_at)
        .abs();
    assert!(
        (0.9..2.2).contains(&angle),
        "the flanker goes round the target, about 90° from the anchor: {angle}"
    );
    assert!(shield(&app, target) < 100.0, "they open fire");
}

/// A squad that comes within reach of a waiting transport shoots it down, though they don't
/// see its caller.
#[test]
fn guards_shoot_down_a_transport_within_reach() {
    let mut app = empty_app();
    let caller = spawn_test_ship(&mut app, Vec2::new(150.0, 0.0));
    let transport = spawn_test_transport(&mut app, caller, Vec2::ZERO);
    stow(&mut app, transport, 12);
    let guards = spawn_test_squad(
        &mut app,
        GuardAlert::Lockdown,
        &[Vec2::new(0.0, 35.0), Vec2::new(8.0, 35.0)],
        Vec2::NEG_Y,
    );
    run_until(&mut app, 64 * 8, |app| {
        shield(app, transport) < app.world().resource::<TransportConfig>().max_shield
    });
    assert!(
        guards
            .iter()
            .any(|&guard| role(&app, guard) == GuardRole::Anchor),
        "they attack it"
    );
    run_until(&mut app, 64 * 40, |app| {
        app.world().get_entity(transport).is_err()
    });
    assert!(app.world().get_entity(transport).is_err(), "shot down");
    assert_eq!(loose_units(&mut app), 12, "it spills its load");
}

/// A GuardShip keeps the hold its fitting sized, with its drop in it.
#[test]
fn a_guard_ship_hold_has_room() {
    let mut app = empty_app();
    let guard = spawn_test_squad(&mut app, GuardAlert::Lockdown, &[Vec2::ZERO], Vec2::Y)[0];
    let drop_substances = app.world().resource::<GuardConfig>().drop_substances;
    let hold = app.world().get::<Hold>(guard).unwrap();
    assert!(hold.capacity_grams() > 0);
    assert!(hold.fill(app.world().resource::<HoldConfig>()) < 1.0);
    assert_eq!(hold.substances().units(), drop_substances);
}

/// Hazards treat a GuardShip like any ship: a mine arms for it, a seeker hunts it.
#[test]
fn hazards_treat_guard_ships_like_ships() {
    let mut app = empty_app();
    let guard = spawn_test_squad(&mut app, GuardAlert::Lockdown, &[Vec2::ZERO], Vec2::Y)[0];
    let mine = spawn_test_mine(&mut app, Vec2::new(2.0, 0.0));
    let seeker = spawn_test_seeker(&mut app, Vec2::new(-25.0, 0.0));
    for _ in 0..3 {
        app.update();
    }
    assert!(matches!(
        app.world().get::<Mine>(mine),
        Some(Mine::Armed { .. })
    ));
    assert!(
        matches!(app.world().get::<Seeker>(seeker), Some(Seeker::Hunting { target, .. }) if *target == guard)
    );
}

/// A GuardShip shoots down a seeker hunting it before it gets close, also with its weaker
/// shots early on. Its charge cannon it lets go as soon as the charge is enough.
#[test]
fn a_guard_ship_shoots_down_a_seeker_hunting_it() {
    for weapon in [WeaponKind::Cannon, WeaponKind::ChargeCannon] {
        for alert in [GuardAlert::Patrol, GuardAlert::Lockdown] {
            let mut app = empty_app();
            let guard = spawn_test_squad(&mut app, alert, &[Vec2::ZERO], Vec2::Y)[0];
            fit_weapon(&mut app, guard, weapon);
            let full_shield = shield(&app, guard);
            let seeker = spawn_test_seeker(&mut app, Vec2::new(0.0, 25.0));
            let mut shots = app.world_mut().query::<&Projectile>();
            for _ in 0..64 * 5 {
                app.update();
                for shot in shots.iter(app.world()) {
                    if let ProjectileKind::Charged { charge } = shot.kind {
                        assert!(
                            charge < 0.2,
                            "{alert:?}: charged no longer than needed: {charge}"
                        );
                    }
                }
                if app.world().get_entity(seeker).is_err() {
                    break;
                }
            }
            assert!(
                app.world().get_entity(seeker).is_err(),
                "the seeker should be gone ({weapon:?}, {alert:?})"
            );
            for _ in 0..4 {
                app.update();
            }
            assert_eq!(
                shield(&app, guard),
                full_shield,
                "the seeker should go off out of reach of the {weapon:?} ({alert:?})"
            );
        }
    }
}

fn ai_goal(app: &App, ai: Entity) -> AiGoal {
    app.world().get::<AiPilot>(ai).unwrap().goal
}

/// AI ships fight a Guard they can beat, flee two together, with a full hold need better
/// odds to fight, and with better gear take worse ones.
#[test]
fn ai_ships_fight_or_flee_guards_by_the_odds_and_their_cargo() {
    let engages_in = |fitting: Fitting,
                      alert: GuardAlert,
                      guards: &[Vec2],
                      shield_lost: f32,
                      full_hold: bool| {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        app.world_mut().entity_mut(ai).insert(fitting);
        spawn_test_squad(&mut app, alert, guards, Vec2::NEG_Y);
        app.update();
        if shield_lost > 0.0 {
            hit(&mut app, ai, shield_lost);
        }
        if full_hold {
            let config = app.world().resource::<HoldConfig>().clone();
            let mut hold = app.world_mut().get_mut::<Hold>(ai).unwrap();
            let room = hold.room_for_substances(&config);
            hold.add_substances(Substances::of(SubstanceKind::Brack, room), &config);
        }
        for _ in 0..20 {
            app.update();
        }
        ai_goal(&app, ai)
    };
    let engages = |alert, guards: &[Vec2], shield_lost, full_hold| {
        engages_in(Fitting::default(), alert, guards, shield_lost, full_hold)
    };
    use GuardAlert::{Lockdown, Patrol};
    let one = [Vec2::new(0.0, 20.0)];
    let two = [Vec2::new(0.0, 20.0), Vec2::new(6.0, 20.0)];
    assert!(matches!(
        engages(Lockdown, &one, 0.0, false),
        AiGoal::Engage { .. }
    ));
    assert!(matches!(
        engages(Lockdown, &two, 0.0, false),
        AiGoal::Flee { .. }
    ));
    assert!(matches!(
        engages(Lockdown, &one, 50.0, false),
        AiGoal::Engage { .. }
    ));
    assert!(matches!(
        engages(Lockdown, &one, 50.0, true),
        AiGoal::Flee { .. }
    ));
    // Rare gear (grade 8) makes a pilot bold enough to fight it anyway.
    let rare = Fitting::new(Spine {
        bow_jets: Jets::Vectored,
        core: Core::Fusion,
        stern: Stern {
            engine: Some(Engine::Vectored),
            jets: Jets::Vectored,
        },
        ..Fitting::default().spine().clone()
    })
    .unwrap();
    assert!(matches!(
        engages_in(rare, Lockdown, &one, 50.0, true),
        AiGoal::Engage { .. }
    ));
    // A Patrol Guard's weaker guns count: worth fighting even with a full hold.
    assert!(matches!(
        engages(Patrol, &one, 50.0, true),
        AiGoal::Engage { .. }
    ));
}

/// A destroyed GuardShip drops a few substances (in a canister, like any ship), never comes
/// back and is cleared.
#[test]
fn destroyed_guard_ship_drops_a_little_and_is_cleared() {
    let mut app = empty_app();
    spare_what_is_aboard(&mut app);
    let guard = spawn_test_squad(&mut app, GuardAlert::Lockdown, &[Vec2::ZERO], Vec2::Y)[0];
    app.update();
    // The first hit breaks the shield, the second the hull.
    for _ in 0..2 {
        hit(&mut app, guard, 1000.0);
        app.update();
    }
    assert!(matches!(
        app.world().get::<ShipInactive>(guard),
        Some(ShipInactive::Destroyed { .. })
    ));
    let drops = app.world().resource::<GuardConfig>().drop_substances;
    let dropped: u32 = canisters(&mut app)
        .iter()
        .map(|(_, canister)| canister.substances.units())
        .sum();
    assert_eq!(dropped, drops);
    let wreck_ticks = app.world().resource::<GuardConfig>().wreck_ticks;
    for _ in 0..wreck_ticks + 2 {
        app.update();
    }
    assert!(
        app.world().get_entity(guard).is_err(),
        "the wreck is cleared"
    );
}

/// The data cores aboard the ships of `squads` squads of `alert` with `size` ships each.
fn data_cores_of_squads(app: &mut App, alert: GuardAlert, squads: usize, size: usize) -> Vec<u32> {
    let slots: Vec<Vec2> = (0..size)
        .map(|index| Vec2::X * index as f32 * 9.0)
        .collect();
    let mut credits = Vec::new();
    for _ in 0..squads {
        for guard in spawn_test_squad(app, alert, &slots, Vec2::Y) {
            let hold = app.world().get::<Hold>(guard).unwrap();
            assert!(hold.valuables().len() <= 1);
            credits.extend(hold.valuables().iter().map(|kind| kind.credits()));
            app.world_mut().despawn(guard);
        }
    }
    credits
}

/// A Search squad has about one data core among its two or three ships, a Lockdown one more and
/// better ones, and a Patrol none.
#[test]
fn guards_carry_data_cores_from_search_on() {
    const SQUADS: usize = 100;
    let mut app = empty_app();
    let mut cores = |alert, size| data_cores_of_squads(&mut app, alert, SQUADS, size);
    assert!(cores(GuardAlert::Patrol, 2).is_empty());
    let search: Vec<u32> = [2, 3]
        .into_iter()
        .flat_map(|size| cores(GuardAlert::Search, size))
        .collect();
    let per_squad = search.len() as f32 / (2 * SQUADS) as f32;
    assert!((0.9..1.4).contains(&per_squad), "{per_squad} in a squad");
    let lockdown = cores(GuardAlert::Lockdown, 3);
    let per_ship = |cores: usize, ships: usize| cores as f32 / ships as f32;
    assert!(per_ship(lockdown.len(), 3 * SQUADS) > per_ship(search.len(), 5 * SQUADS));
    let mean = |cores: &[u32]| cores.iter().sum::<u32>() as f32 / cores.len() as f32;
    assert!(mean(&lockdown) > 1.5 * mean(&search), "of a better class");
}

/// Puts a data core of `class` aboard `guard` instead of what it came in with.
fn give_data_core(app: &mut App, guard: Entity, class: Rarity) {
    let mut hold = app.world_mut().get_mut::<Hold>(guard).unwrap();
    for held in hold.valuables().to_vec() {
        hold.take(Thing::Valuable(held), 1);
    }
    hold.put_gear(&Gear {
        valuables: vec![Valuable::DataCore(class)],
        ..default()
    });
}

/// A data core and the scrap go by the rule for every ship: a derelict keeps them, an explosion
/// spares each only by chance.
#[test]
fn a_guard_ships_data_core_is_left_like_any_ships_cargo() {
    use kyper_sim::material::MaterialKind;
    use kyper_sim::salvage::Loot;
    let core = Valuable::DataCore(Rarity::Rare);
    let mut app = empty_app();
    let guard = spawn_test_squad(&mut app, GuardAlert::Search, &[Vec2::ZERO], Vec2::Y)[0];
    app.update();
    give_data_core(&mut app, guard, Rarity::Rare);
    bring_down(&mut app, guard);
    assert!(sealed_loot(&mut app).contains(&Loot::Valuable(core)));
    let scrap: u32 = sealed_stowage(&mut app)
        .iter()
        .map(|stowage| stowage.materials.units_of(MaterialKind::Scrap))
        .sum();
    assert!(scrap >= app.world().resource::<GuardConfig>().drop_scrap);

    for (survival_chance, survivors) in [(0.0, 0), (1.0, 1)] {
        let mut app = empty_app();
        app.world_mut()
            .resource_mut::<ShipEndConfig>()
            .survival_chance = survival_chance;
        let guard = spawn_test_squad(&mut app, GuardAlert::Search, &[Vec2::ZERO], Vec2::Y)[0];
        app.update();
        give_data_core(&mut app, guard, Rarity::Rare);
        destroy_ship(&mut app, guard);
        assert_eq!(ship_end(&app, guard), Some(ShipEnd::Explosion));
        let left = pickups(&mut app);
        let cores = left
            .iter()
            .filter(|&pickup| *pickup == Pickup::Valuable(core));
        assert_eq!(cores.count(), survivors, "{left:?}");
    }
}

// --- GuardProbes -----------------------------------------------------------------------

fn spawn_test_guard_probe(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<GuardConfig>().clone();
    let now = tick(app);
    let probe = spawn_guard_probe(&mut app.world_mut().commands(), &config, position, now);
    app.world_mut().flush();
    probe
}

fn guard_probes(app: &mut App) -> Vec<Vec2> {
    app.world_mut()
        .query_filtered::<&avian2d::prelude::Position, With<GuardProbe>>()
        .iter(app.world())
        .map(|position| position.0)
        .collect()
}

fn intel_source(app: &App, ship: Entity) -> Option<IntelSource> {
    app.world()
        .resource::<GuardIntel>()
        .contact(ship)
        .map(|contact| contact.source)
}

/// Star towards +X, the rock at (10, 0). A GuardProbe at (-10, 0) finds B in the rock's
/// shadow at (4, 0), but not C in starlight on the far side of the rock, and the Guards
/// learn of B. The probe glows, so a ship sees it from afar though it lies in the shadow.
#[test]
fn a_guard_probe_pings_a_ship_in_shadow_but_not_behind_a_rock() {
    let (mut app, a, b) = visibility_scene();
    teleport(&mut app, a, Vec2::new(-10.0, 60.0));
    let c = spawn_test_ship(&mut app, Vec2::new(18.0, 0.0));
    let probe = spawn_test_guard_probe(&mut app, Vec2::new(-10.0, 0.0));
    run_until(&mut app, 128, |app| intel_source(app, b).is_some());
    assert_eq!(
        intel_source(&app, b),
        Some(IntelSource::Probed { by: probe })
    );
    assert_eq!(intel_source(&app, c), None, "the rock hides C");
    assert_eq!(intel_source(&app, a), None, "A is out of its range");
    assert!(
        app.world()
            .get::<GuardProbe>(probe)
            .unwrap()
            .found_tick
            .is_some(),
        "it flashes when it finds a ship"
    );
    assert!(sees(&app, a, probe), "its glow shows it from 60 m");
    assert!(
        !sees(&app, a, b),
        "the ship in the shadow stays hidden from A"
    );
}

/// A squad far off goes for the ship a probe found, like any intel.
#[test]
fn a_squad_hunts_what_a_guard_probe_found() {
    let (mut app, a, b) = visibility_scene();
    teleport(&mut app, a, Vec2::new(4.0, 80.0));
    spawn_test_guard_probe(&mut app, Vec2::new(-10.0, 0.0));
    spawn_test_squad(
        &mut app,
        GuardAlert::Search,
        &[Vec2::new(-150.0, 0.0)],
        Vec2::X,
    );
    run_until(&mut app, 128, |app| {
        app.world_mut()
            .query::<&GuardSquad>()
            .iter(app.world())
            .any(|squad| matches!(squad.task, SquadTask::Hunt { contact } if contact.ship == b))
    });
    let mut squads = app.world_mut().query::<&GuardSquad>();
    let squad = squads.iter(app.world()).next().unwrap();
    assert!(
        matches!(squad.task, SquadTask::Hunt { contact } if contact.ship == b),
        "{:?}",
        squad.task
    );
}

/// In Search, roaming squads drop probes apart from each other, up to the stage's cap.
#[test]
fn roaming_squads_drop_probes_up_to_the_cap() {
    let mut app = guard_match_app(GuardSchedule::Fixed(GuardAlert::Search), 60);
    {
        let mut config = app.world_mut().resource_mut::<GuardConfig>();
        config.arrival_interval_ticks = 2;
        config.probe_spacing = 12.0;
        config.probe_edge_clearance = 10.0;
    }
    let config = app.world().resource::<GuardConfig>().clone();
    run_until(&mut app, 64 * 20, |app| {
        guard_probes(app).len() >= config.search.probes
    });
    for _ in 0..64 * 2 {
        app.update();
    }
    let probes = guard_probes(&mut app);
    assert_eq!(
        probes.len(),
        config.search.probes,
        "up to the cap: {probes:?}"
    );
    let arena = app.world().resource::<ArenaConfig>().clone();
    for (index, probe) in probes.iter().enumerate() {
        let from_edge = arena.distance_to_edge(ArenaPart::Whole, *probe);
        assert!(from_edge >= config.probe_edge_clearance - 1.0);
        for other in &probes[index + 1..] {
            assert!(
                probe.distance(*other) >= config.probe_spacing - 1.0,
                "apart: {probe} {other}"
            );
        }
    }
}

/// Two cannon hits shoot a probe down.
#[test]
fn a_guard_probe_is_shot_down_in_two_hits() {
    let mut app = empty_app();
    let probe = spawn_test_guard_probe(&mut app, Vec2::ZERO);
    app.update();
    hit(&mut app, probe, 10.0);
    app.update();
    assert!(
        app.world().get_entity(probe).is_ok(),
        "one hit isn't enough"
    );
    hit(&mut app, probe, 10.0);
    app.update();
    app.update();
    assert!(app.world().get_entity(probe).is_err(), "shot down");
}

// --- Guard scouts ----------------------------------------------------------------------

fn spawn_test_scout(app: &mut App, position: Vec2) -> Entity {
    let config = app.world().resource::<GuardConfig>().clone();
    let scout = app
        .world_mut()
        .spawn(guard_scout_bundle(&config, position, Dir2::NEG_Y, position))
        .id();
    app.world_mut().flush();
    scout
}

fn scout_state(app: &App, scout: Entity) -> GuardScout {
    *app.world().get::<GuardScout>(scout).unwrap()
}

fn intel_on(app: &App, ship: Entity) -> Option<GuardContact> {
    app.world().resource::<GuardIntel>().contact(ship).copied()
}

/// Runs until `scout` signals, and checks that it does.
fn until_signalling(app: &mut App, scout: Entity) {
    run_until(app, 8, |app| {
        matches!(scout_state(app, scout), GuardScout::Signalling { .. })
    });
    assert!(
        matches!(scout_state(app, scout), GuardScout::Signalling { .. }),
        "it signals: {:?}",
        scout_state(app, scout)
    );
}

/// A scout that sees a ship signals; only once the signal is done do the Guards learn of
/// the ship, and then the scout shadows the ship and keeps reporting it.
#[test]
fn a_finished_scout_signal_enters_the_sighting_into_the_intel() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let scout = spawn_test_scout(&mut app, Vec2::new(0.0, 30.0));
    until_signalling(&mut app, scout);
    let GuardScout::Signalling { target, done_tick } = scout_state(&app, scout) else {
        unreachable!()
    };
    assert_eq!(target, ship);
    while tick(&app) < done_tick {
        assert!(intel_on(&app, ship).is_none(), "nothing before it is done");
        app.update();
    }
    app.update();
    let contact = intel_on(&app, ship).expect("reported once done");
    assert_eq!(contact.source, IntelSource::Scouted { by: scout });
    assert_eq!(
        scout_state(&app, scout),
        GuardScout::Shadowing { target: ship }
    );
    for _ in 0..64 {
        app.update();
    }
    assert_eq!(
        intel_on(&app, ship).unwrap().tick,
        tick(&app),
        "keeps reporting"
    );
    let shadow_range = app.world().resource::<GuardConfig>().scout.shadow_range;
    let distance = pos(&app, scout).distance(pos(&app, ship));
    assert!(
        (shadow_range * 0.6..shadow_range * 1.3).contains(&distance),
        "keeps its distance: {distance}"
    );
}

/// Killing the scout, or getting out of its sight, before its signal is done: nobody
/// learns of the ship.
#[test]
fn an_interrupted_scout_signal_tells_the_guards_nothing() {
    let signal_ticks = GuardConfig::default().scout.signal_ticks;

    // Shot down halfway.
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let scout = spawn_test_scout(&mut app, Vec2::new(0.0, 30.0));
    until_signalling(&mut app, scout);
    for _ in 0..signal_ticks / 2 {
        app.update();
    }
    hit(&mut app, scout, 1000.0);
    for _ in 0..signal_ticks {
        app.update();
    }
    assert!(app.world().get_entity(scout).is_err(), "shot down");
    assert!(intel_on(&app, ship).is_none());

    // Out of sight halfway: it goes to look where it lost the ship instead.
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let scout = spawn_test_scout(&mut app, Vec2::new(0.0, 30.0));
    until_signalling(&mut app, scout);
    for _ in 0..signal_ticks / 2 {
        app.update();
    }
    app.world_mut()
        .entity_mut(ship)
        .insert(avian2d::prelude::Position(Vec2::new(0.0, -150.0)));
    for _ in 0..signal_ticks {
        app.update();
    }
    assert!(matches!(
        scout_state(&app, scout),
        GuardScout::Investigating { .. }
    ));
    assert!(intel_on(&app, ship).is_none());
}

/// A scout flies to a noise it hears but can't see the source of.
#[test]
fn a_scout_flies_to_a_noise() {
    let mut app = empty_app();
    let scout = spawn_test_scout(&mut app, Vec2::new(0.0, 25.0));
    // Behind a rock, within earshot of a shot.
    spawn_test_asteroid(&mut app, Vec2::ZERO, 6.0);
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -15.0));
    fit_weapon(&mut app, ship, WeaponKind::Cannon);
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        aim: Vec2::NEG_Y,
        ..default()
    });
    run_until(&mut app, 32, |app| {
        matches!(scout_state(app, scout), GuardScout::Investigating { .. })
    });
    let GuardScout::Investigating { point, .. } = scout_state(&app, scout) else {
        panic!("it investigates: {:?}", scout_state(&app, scout));
    };
    assert!(point.y < 0.0, "where the shot was: {point}");
}

/// AI ships shoot a scout signalling about them, before anything else; a mine arms for a
/// scout like for a ship.
#[test]
fn ai_ships_shoot_a_signalling_scout_and_mines_arm_for_scouts() {
    for weapon in [WeaponKind::Cannon, WeaponKind::ChargeCannon] {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::ZERO);
        fit_weapon(&mut app, ai, weapon);
        let scout = spawn_test_scout(&mut app, Vec2::new(0.0, 25.0));
        run_until(&mut app, 32, |app| {
            matches!(ai_goal(app, ai), AiGoal::ShootScout { .. })
        });
        assert!(
            matches!(ai_goal(&app, ai), AiGoal::ShootScout { scout: shooting, .. } if shooting == scout)
        );
        run_until(&mut app, 64 * 3, |app| {
            app.world().get_entity(scout).is_err()
        });
        // After its reaction time, so most often only once the signal is done.
        assert!(
            app.world().get_entity(scout).is_err(),
            "shot down with the {weapon:?}"
        );
    }

    let mut app = empty_app();
    spawn_test_scout(&mut app, Vec2::ZERO);
    let mine = spawn_test_mine(&mut app, Vec2::new(1.5, 0.0));
    for _ in 0..3 {
        app.update();
    }
    assert!(matches!(
        app.world().get::<Mine>(mine),
        Some(Mine::Armed { .. })
    ));
}

/// Scouts come in at the edge up to the stage's cap.
#[test]
fn lockdown_brings_in_scouts_up_to_its_cap() {
    let mut app = guard_match_app(GuardSchedule::Fixed(GuardAlert::Lockdown), 60);
    {
        let mut config = app.world_mut().resource_mut::<GuardConfig>();
        config.scout.arrival_interval_ticks = 2;
        // Only the scouts.
        config.lockdown.squads = 0;
        config.lockdown.probes = 0;
    }
    for _ in 0..20 {
        app.update();
    }
    let config = app.world().resource::<GuardConfig>().clone();
    assert_eq!(count::<GuardScout>(&mut app), config.lockdown.scouts);
    let arena = app.world().resource::<ArenaConfig>().clone();
    let mut q = app.world_mut().query_filtered::<Entity, With<GuardScout>>();
    let scouts: Vec<Entity> = q.iter(app.world()).collect();
    for scout in scouts {
        let from_edge = arena.distance_to_edge(ArenaPart::Whole, pos(&app, scout));
        assert!(from_edge < config.edge_inset + 4.0);
    }
}

// --- Inventory ---------------------------------------------------------------------------

/// However near, a pickup is taken only while the ship's beam holds it.
#[test]
fn taking_needs_the_beam() {
    let stow_radius = InventoryConfig::default().stow_radius;
    for distance in [stow_radius - 1.0, stow_radius + 3.0] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let flare = spawn_test_pickup(
            &mut app,
            Vec2::new(0.0, distance),
            Pickup::Item(ItemKind::Flare),
        );
        app.update();
        press_inventory(&mut app, ship, InventoryAction::Take(flare));
        assert_eq!(item_count(&app, ship, ItemKind::Flare), 0, "no beam");

        beam_pickup(&mut app, ship, flare);
        press_inventory(&mut app, ship, InventoryAction::Take(flare));
        run_until(&mut app, 32, |app| app.world().get_entity(flare).is_err());
        assert_eq!(item_count(&app, ship, ItemKind::Flare), 1, "on the beam");
        assert!(app.world().get_entity(flare).is_err());
    }
}

/// Making room for a pickup that the beam holds behind the ship: what goes out of the back flies
/// past it, so it neither cuts the beam nor blocks the way in.
#[test]
fn throwing_out_to_make_room_keeps_the_pickup_on_the_beam() {
    let spare = Thing::Item(ItemKind::ShieldCharge);
    let substances = Thing::Substance(SubstanceKind::Brack);
    for (thrown, count) in [(spare, 1), (substances, 60)] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let kit = spawn_test_pickup(
            &mut app,
            Vec2::new(0.0, -12.0),
            Pickup::Item(ItemKind::RepairKit),
        );
        app.update();
        let config = HoldConfig::default();
        let mut hold = Hold::with_capacity(count * config.grams(thrown));
        assert_eq!(hold.add_up_to(thrown, count, &config), count);
        let kit_fits_after =
            hold.capacity_grams() >= config.grams(Thing::Item(ItemKind::RepairKit));
        assert!(kit_fits_after, "{thrown:?}");
        app.world_mut().entity_mut(ship).insert(hold);
        beam_pickup(&mut app, ship, kit);
        press_inventory(
            &mut app,
            ship,
            InventoryAction::Drop {
                thing: thrown,
                count,
            },
        );
        assert_eq!(beam_target(&app, ship), Some(kit), "{thrown:?}");
        press_inventory(&mut app, ship, InventoryAction::Take(kit));
        run_until(&mut app, 96, |app| app.world().get_entity(kit).is_err());
        assert_eq!(item_count(&app, ship, ItemKind::RepairKit), 1, "{thrown:?}");
    }
}

/// Throwing a thing out of the back: it leaves the hold and floats off behind the ship,
/// with its velocity and a push backwards.
#[test]
fn a_dropped_thing_goes_out_of_the_back() {
    use avian2d::prelude::{LinearVelocity, Rotation};
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    give_items(&mut app, ship, ItemKind::Decoy, 1);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .add(Thing::Module(Module::CargoPod), &HoldConfig::default());
    app.world_mut()
        .entity_mut(ship)
        .insert(LinearVelocity(Vec2::new(2.0, 0.0)));
    app.update();
    let behind = *app.world().get::<Rotation>(ship).unwrap() * Vec2::NEG_Y;

    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: Thing::Item(ItemKind::Decoy),
            count: 1,
        },
    );
    assert_eq!(item_count(&app, ship, ItemKind::Decoy), 0);
    let ship_position = pos(&app, ship);
    let ship_velocity = app.world().get::<LinearVelocity>(ship).unwrap().0;
    let (position, velocity) = app
        .world_mut()
        .query::<(&Pickup, &Transform, &LinearVelocity)>()
        .iter(app.world())
        .find(|(pickup, ..)| **pickup == Pickup::Item(ItemKind::Decoy))
        .map(|(_, transform, velocity)| (transform.translation.truncate(), velocity.0))
        .expect("the decoy floats loose");
    assert!(
        (position - ship_position).dot(behind) > 1.0,
        "behind the ship: {position} from {ship_position}"
    );
    assert!(
        (velocity - ship_velocity).dot(behind) > 0.5,
        "pushed backwards: {velocity} at {ship_velocity}"
    );

    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: Thing::Module(Module::CargoPod),
            count: 1,
        },
    );
    assert!(app.world().get::<Hold>(ship).unwrap().modules().is_empty());
    assert_eq!(
        app.world_mut()
            .query::<&Pickup>()
            .iter(app.world())
            .filter(|pickup| **pickup == Pickup::Module(Module::CargoPod))
            .count(),
        1
    );
    // Nothing of it in the hold: nothing goes out.
    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: Thing::Item(ItemKind::Decoy),
            count: 1,
        },
    );
    assert_eq!(loose_items(&mut app, ItemKind::Decoy), 1);
}

/// Substances go out of the back by kind, in as many canisters as it takes, as far as the hold
/// has them.
#[test]
fn substances_go_out_of_the_back_in_canisters() {
    let mut app = empty_app();
    let ship = spawn_test_ship_of(&mut app, StockFitting::Heavy.fitting(), Vec2::ZERO);
    app.update();
    let mut substances = brack(30);
    substances.add(Substances::of(SubstanceKind::Halcene, 100));
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(substances);
    let capacity = app.world().resource::<CanisterConfig>().capacity;

    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: Thing::Substance(SubstanceKind::Brack),
            count: 10,
        },
    );
    let loads: Vec<Substances> = canisters(&mut app)
        .into_iter()
        .map(|(_, canister)| canister.substances)
        .collect();
    assert_eq!(loads, [brack(10)]);

    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: Thing::Substance(SubstanceKind::Halcene),
            count: 1000,
        },
    );
    let mut rare: Vec<u32> = canisters(&mut app)
        .into_iter()
        .map(|(_, canister)| canister.substances.units_of(SubstanceKind::Halcene))
        .filter(|&units| units > 0)
        .collect();
    rare.sort();
    assert_eq!(rare, [100 - capacity, capacity]);
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances(),
        brack(20)
    );
    assert_eq!(loose_units(&mut app), 0);
}

/// Equipping a spare weapon swaps it with the fitted one at once, but the gun can't fire
/// for `equip_ticks`.
#[test]
fn an_equipped_weapon_fires_only_after_a_moment() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    app.world_mut()
        .get_mut::<Weapons>(ship)
        .unwrap()
        .fit(WeaponKind::GrenadeLauncher);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .add(Thing::Weapon(WeaponKind::Cannon), &HoldConfig::default());
    let equip_ticks = app.world().resource::<InventoryConfig>().equip_ticks;
    app.world_mut().entity_mut(ship).insert(ShipInput {
        fire: true,
        aim: Vec2::Y,
        inventory: Some(InventoryAction::Equip(WeaponKind::Cannon)),
        ..default()
    });
    let shots = |app: &mut App| {
        app.world_mut()
            .query::<&Projectile>()
            .iter(app.world())
            .count()
    };
    let pressed = tick(&app) + 1;
    let first_shot = (0..equip_ticks + 32).find_map(|_| {
        app.update();
        (shots(&mut app) > 0).then(|| tick(&app))
    });
    assert_eq!(active_weapon(&app, ship), WeaponKind::Cannon);
    assert_eq!(spare_weapons(&app, ship), [WeaponKind::GrenadeLauncher]);
    let first_shot = first_shot.expect("the cannon fires once ready");
    assert!(
        first_shot >= pressed + equip_ticks as u64,
        "no shot while equipping: pressed at {pressed}, fired at {first_shot}"
    );
    assert!(first_shot <= pressed + equip_ticks as u64 + 2);
    assert!(app.world().get::<Weapons>(ship).unwrap().is_ready());
}

/// Moving substances to a canister goes by kind: the others stay in the hold.
#[test]
fn canister_transfers_move_one_kind() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let canister = spawn_loose_canister(&mut app, Vec2::new(0.0, 5.0), 0);
    app.update();
    let mut substances = brack(20);
    substances.add(Substances::of(SubstanceKind::Halcene, 5));
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(substances);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        ..default()
    });
    run_until(&mut app, 64, |app| {
        app.world().get::<TractorBeam>(ship).unwrap().target() == Some(canister)
    });
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        inventory: Some(InventoryAction::FillCanister {
            canister: CarriedCanister::Towed(canister),
            kind: SubstanceKind::Halcene,
        }),
        ..default()
    });
    let fill_ticks = app.world().resource::<CanisterConfig>().fill_ticks;
    for _ in 0..fill_ticks * 12 {
        app.update();
    }
    assert_eq!(
        app.world().get::<Canister>(canister).unwrap().substances,
        Substances::of(SubstanceKind::Halcene, 5)
    );
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances(),
        brack(20)
    );
}

/// A network client predicts what its inventory actions do to the hold, but leaves
/// spawning and despawning to the server.
#[test]
fn a_client_predicts_inventory_actions_in_the_hold() {
    let mut app = client_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let flare = spawn_test_pickup(&mut app, Vec2::new(1.5, 0.0), Pickup::Item(ItemKind::Flare));
    app.update();
    app.world_mut().get_mut::<Hold>(ship).unwrap().add(
        Thing::Weapon(WeaponKind::MiningLaser),
        &HoldConfig::default(),
    );

    beam_pickup(&mut app, ship, flare);
    press_inventory(&mut app, ship, InventoryAction::Take(flare));
    assert_eq!(item_count(&app, ship, ItemKind::Flare), 1, "predicted");
    assert!(
        app.world().get_entity(flare).is_ok(),
        "the server despawns it"
    );

    press_inventory(
        &mut app,
        ship,
        InventoryAction::Drop {
            thing: Thing::Item(ItemKind::Flare),
            count: 1,
        },
    );
    assert_eq!(item_count(&app, ship, ItemKind::Flare), 0, "predicted");
    assert_eq!(
        loose_items(&mut app, ItemKind::Flare),
        1,
        "only the old one"
    );

    press_inventory(
        &mut app,
        ship,
        InventoryAction::Equip(WeaponKind::MiningLaser),
    );
    assert_eq!(active_weapon(&app, ship), WeaponKind::MiningLaser);
}

/// An AI pilot takes what it can use and leaves gear it can't (a module: it keeps no
/// stash).
#[test]
fn ai_takes_what_it_can_use_and_leaves_the_rest() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let pod = spawn_test_pickup(
        &mut app,
        Vec2::new(5.0, 0.0),
        Pickup::Module(Module::CargoPod),
    );
    let kit = spawn_test_pickup(
        &mut app,
        Vec2::new(-12.0, 0.0),
        Pickup::Item(ItemKind::RepairKit),
    );
    run_until(&mut app, 64 * 10, |app| {
        item_count(app, ai, ItemKind::RepairKit) > 0
    });
    assert_eq!(item_count(&app, ai, ItemKind::RepairKit), 1);
    assert!(app.world().get_entity(kit).is_err());
    assert!(app.world().get_entity(pod).is_ok(), "the pod stays");
    assert!(app.world().get::<Hold>(ai).unwrap().modules().is_empty());
}

/// A pilot whose beam caught what it is after takes it in with one press and waits for it.
#[test]
fn ai_waits_for_a_beamed_pickup_to_arrive() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    let kit = spawn_test_pickup(
        &mut app,
        Vec2::new(-25.0, 0.0),
        Pickup::Item(ItemKind::RepairKit),
    );
    let collects = |app: &App| {
        matches!(app.world().get::<AiPilot>(ai).unwrap().goal,
            AiGoal::Collect { pickup } if pickup == kit)
    };
    run_until(&mut app, 64 * 2, |app| collects(app));
    assert!(collects(&app));
    app.world_mut()
        .entity_mut(ai)
        .insert(TractorBeam::Attached {
            target: kit,
            local_anchor: Vec2::ZERO,
            pull: BeamPull::Rope { length: 30.0 },
            tension: 0.0,
        });
    let mut presses = 0;
    run_until(&mut app, 64, |app| {
        presses += app
            .world()
            .get::<ShipInput>(ai)
            .unwrap()
            .inventory
            .is_some() as u32;
        item_count(app, ai, ItemKind::RepairKit) > 0
    });
    assert_eq!(item_count(&app, ai, ItemKind::RepairKit), 1);
    assert_eq!(presses, 1);
}

/// A pilot with a full hold throws out Brack, in a canister, to make room for a
/// found weapon worth more.
#[test]
fn ai_throws_out_commons_for_a_better_find() {
    let mut app = empty_app();
    // Not off to bank the full hold: here it only collects.
    app.insert_resource(AiConfig {
        evacuate_fill: 2.0,
        ..default()
    });
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    app.update();
    let capacity = substance_capacity(&app, ai);
    app.world_mut()
        .get_mut::<Hold>(ai)
        .unwrap()
        .set_substances(brack(capacity));
    let laser = spawn_test_pickup(
        &mut app,
        Vec2::new(8.0, 0.0),
        Pickup::Weapon(WeaponKind::MiningLaser),
    );
    run_until(&mut app, 64 * 10, |app| {
        app.world().get_entity(laser).is_err()
    });
    assert!(spare_weapons(&app, ai).contains(&WeaponKind::MiningLaser));
    let thrown: u32 = canisters(&mut app)
        .iter()
        .map(|(_, canister)| canister.substances.units_of(SubstanceKind::Brack))
        .sum();
    let held = app.world().get::<Hold>(ai).unwrap().substances().units();
    assert!(thrown > 0, "brack went out in a canister");
    assert_eq!(held + thrown, capacity, "no more than needed: {thrown}");
}

// --- Canister mounts ------------------------------------------------------------------

fn mounts(app: &App, ship: Entity) -> CanisterMounts {
    app.world().get::<CanisterMounts>(ship).unwrap().clone()
}

/// Puts a canister of `units` Brack with full health on `ship`'s `mount`.
fn mount_canister(app: &mut App, ship: Entity, mount: usize, units: u32) {
    let max_health = app.world().resource::<CanisterConfig>().max_health;
    let mounted = app
        .world_mut()
        .get_mut::<CanisterMounts>(ship)
        .unwrap()
        .mount(
            mount,
            MountedCanister {
                substances: brack(units),
                health: Health::new(max_health),
            },
        );
    assert!(mounted);
}

/// Reeled all the way in, a canister clamps onto the nearest free mount and the beam lets
/// go; with no mount free, it stays on the beam.
#[test]
fn reeling_a_canister_in_mounts_it_until_the_mounts_are_full() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let canister = spawn_loose_canister(&mut app, Vec2::new(8.0, 0.0), 12);
    app.update();
    assert_eq!(
        mounts(&app, ship).slots().len(),
        2,
        "the free fitting has 2"
    );
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::X,
        reel: 1.0,
        brake: true,
        ..default()
    });
    run_until(&mut app, 64 * 4, |app| {
        app.world().get_entity(canister).is_err()
    });
    assert!(app.world().get_entity(canister).is_err(), "it went on");
    let on = mounts(&app, ship);
    // The right flank's, nearest to where it came from.
    assert_eq!(on.slots()[0], None);
    assert_eq!(on.get(1).unwrap().substances, brack(12));
    assert!(!matches!(
        app.world().get::<TractorBeam>(ship).unwrap(),
        TractorBeam::Attached { .. }
    ));
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances().units(),
        0,
        "not in the hold"
    );

    // Both mounts taken: the next one stays on the beam.
    mount_canister(&mut app, ship, 0, 0);
    let third = spawn_loose_canister(&mut app, Vec2::new(-8.0, 0.0), 3);
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::NEG_X,
        reel: 1.0,
        brake: true,
        ..default()
    });
    for _ in 0..64 * 3 {
        app.update();
    }
    assert!(app.world().get_entity(third).is_ok());
    assert_eq!(
        app.world().get::<TractorBeam>(ship).unwrap().target(),
        Some(third)
    );
}

/// Mounted canisters take no room in the hold, but weigh on the ship: a full pair makes it
/// much heavier and slower to turn.
#[test]
fn a_full_pair_of_mounted_canisters_flies_heavier() {
    use avian2d::prelude::{AngularInertia, Mass};
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    let empty = app.world().get::<Mass>(ship).unwrap().0;
    let empty_inertia = app.world().get::<AngularInertia>(ship).unwrap().0;
    let capacity = app.world().resource::<CanisterConfig>().capacity;
    mount_canister(&mut app, ship, 0, capacity);
    mount_canister(&mut app, ship, 1, capacity);
    app.update();
    let full = app.world().get::<Mass>(ship).unwrap().0;
    let full_inertia = app.world().get::<AngularInertia>(ship).unwrap().0;
    assert!(full > 1.7 * empty, "{full} vs {empty}");
    assert!(full_inertia > 1.7 * empty_inertia);
    assert_eq!(
        app.world()
            .get::<Hold>(ship)
            .unwrap()
            .free_grams(&HoldConfig::default()),
        app.world().get::<Hold>(ship).unwrap().capacity_grams()
    );
}

/// Filling and emptying a mounted canister needs no beam; throwing it out releases it out
/// of the back, with what it holds.
#[test]
fn a_mounted_canister_fills_empties_and_goes_out_of_the_back() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    mount_canister(&mut app, ship, 0, 0);
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(20));
    let fill_ticks = app.world().resource::<CanisterConfig>().fill_ticks;
    let transfer = |canister: InventoryAction| ShipInput {
        inventory: Some(canister),
        ..default()
    };
    app.world_mut()
        .entity_mut(ship)
        .insert(transfer(InventoryAction::FillCanister {
            canister: CarriedCanister::Mounted(0),
            kind: SubstanceKind::Brack,
        }));
    for _ in 0..fill_ticks * 10 {
        app.update();
    }
    let units = mounts(&app, ship).get(0).unwrap().substances.units();
    assert!((9..=11).contains(&units), "about ten units in: {units}");
    assert_eq!(
        app.world().get::<Hold>(ship).unwrap().substances().units() + units,
        20
    );
    app.world_mut()
        .entity_mut(ship)
        .insert(transfer(InventoryAction::EmptyCanister {
            canister: CarriedCanister::Mounted(0),
            kind: SubstanceKind::Brack,
        }));
    for _ in 0..fill_ticks * 4 {
        app.update();
    }
    assert!(mounts(&app, ship).get(0).unwrap().substances.units() < units);
    // An empty mount moves nothing.
    app.world_mut()
        .entity_mut(ship)
        .insert(transfer(InventoryAction::FillCanister {
            canister: CarriedCanister::Mounted(1),
            kind: SubstanceKind::Brack,
        }));
    let before = app.world().get::<Hold>(ship).unwrap().substances();
    for _ in 0..fill_ticks * 4 {
        app.update();
    }
    assert_eq!(app.world().get::<Hold>(ship).unwrap().substances(), before);

    let on_mount = mounts(&app, ship).get(0).unwrap().substances;
    app.world_mut()
        .entity_mut(ship)
        .insert(ShipInput::default());
    app.update();
    press(
        &mut app,
        ship,
        transfer(InventoryAction::DropCanister { mount: 0 }),
    );
    app.update();
    assert_eq!(mounts(&app, ship).get(0), None);
    let out = canisters(&mut app);
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].1.substances, on_mount);
    assert!(pos(&app, out[0].0).y < -1.0, "out of the back");
}

/// A world-space point on the flank `ship`'s `mount` hangs on.
fn mount_flank(app: &App, ship: Entity, mount: usize) -> Vec2 {
    let stats = app.world().get::<ShipStats>(ship).unwrap();
    let transform = app.world().get::<Transform>(ship).unwrap();
    transform
        .transform_point(stats.canister_mounts[mount].flank.extend(0.0))
        .truncate()
}

/// A hit on the flank a canister hangs on knocks it loose, anybody's, and spares the
/// shield; one that breaks it spills its substances.
#[test]
fn a_hit_knocks_a_mounted_canister_loose_or_spills_it() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    mount_canister(&mut app, ship, 0, 10);
    mount_canister(&mut app, ship, 1, 20);
    let full_shield = shield(&app, ship);
    let max_health = app.world().resource::<CanisterConfig>().max_health;
    let flank = mount_flank(&app, ship, 1);
    app.world_mut().write_message(kyper_sim::health::Damage {
        target: ship,
        amount: 10.0,
        point: flank,
        direction: Vec2::X,
        area: HitArea::Point,
        source: None,
        kind: DamageKind::Force,
    });
    app.update();
    app.update();
    assert_eq!(shield(&app, ship), full_shield, "the canister took it");
    assert_eq!(mounts(&app, ship).get(1), None);
    assert!(mounts(&app, ship).get(0).is_some(), "the other stays on");
    let loose = canisters(&mut app);
    assert_eq!(loose.len(), 1);
    assert_eq!(loose[0].1.substances, brack(20));
    assert_eq!(
        app.world().get::<Health>(loose[0].0).unwrap().current,
        max_health - 10.0
    );

    // Broken, it spills.
    let flank = mount_flank(&app, ship, 0);
    app.world_mut().write_message(kyper_sim::health::Damage {
        target: ship,
        amount: max_health,
        point: flank,
        direction: Vec2::NEG_X,
        area: HitArea::Point,
        source: None,
        kind: DamageKind::Force,
    });
    app.update();
    app.update();
    assert_eq!(mounts(&app, ship).get(0), None);
    assert_eq!(canisters(&mut app).len(), 1);
    let broken = breakups(&mut app);
    assert_eq!(broken.len(), 1);
    assert_eq!(broken[0].0.of, Breakable::Canister);
    // Loose, or already drawn into the ship's hold beside them.
    let hold_units = app.world().get::<Hold>(ship).unwrap().substances().units();
    assert_eq!(loose_units(&mut app) + hold_units, 10);
    assert_eq!(shield(&app, ship), full_shield);
}

/// A destroyed ship's canisters come off loose, with what they hold.
#[test]
fn a_destroyed_ships_canisters_come_off_loose() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    mount_canister(&mut app, ship, 0, 10);
    mount_canister(&mut app, ship, 1, 0);
    destroy_ship(&mut app, ship);
    assert!(mounts(&app, ship).mounted().next().is_none());
    let mut loads: Vec<u32> = canisters(&mut app)
        .iter()
        .map(|(_, canister)| canister.substances.units())
        .collect();
    loads.sort();
    assert_eq!(loads, [0, 10]);
}

/// Docking takes the mounted canisters aboard with the hold.
#[test]
fn docking_takes_mounted_canisters_aboard() {
    let mut app = small_arena_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -12.0));
    let transport = spawn_test_transport(&mut app, ship, Vec2::ZERO);
    app.update();
    app.world_mut()
        .get_mut::<Hold>(ship)
        .unwrap()
        .set_substances(brack(7));
    mount_canister(&mut app, ship, 0, 30);
    start_docking(&mut app, ship, transport);
    run_until(&mut app, 64 * 9, |app| is_aboard(app, ship));
    assert!(is_aboard(&app, ship));
    assert_eq!(load(&app, transport), 37);
    assert!(mounts(&app, ship).mounted().next().is_none());
}

// --- Collision assist --------------------------------------------------------------------

/// A wide flat rock: 24 × 6 m, too heavy for a ship to shove about.
fn spawn_slab(app: &mut App, position: Vec2) -> Entity {
    let slab = spawn_test_asteroid(app, position, 6.0);
    app.update();
    // In place of the one of its mesh.
    app.world_mut()
        .entity_mut(slab)
        .insert(avian2d::prelude::Collider::rectangle(24.0, 6.0));
    slab
}

/// How far (m) `ship`'s hull is from `obstacle`.
fn hull_gap(app: &App, ship: Entity, obstacle: Entity) -> f32 {
    use avian2d::collision::collider::contact_query::distance;
    use avian2d::prelude::{Collider, Position, Rotation};
    let pose = |entity: Entity| {
        let entity = app.world().entity(entity);
        (
            entity.get::<Collider>().unwrap(),
            entity.get::<Position>().unwrap().0,
            *entity.get::<Rotation>().unwrap(),
        )
    };
    let (a, a_position, a_rotation) = pose(ship);
    let (b, b_position, b_rotation) = pose(obstacle);
    distance(a, a_position, a_rotation, b, b_position, b_rotation).unwrap()
}

fn velocity(app: &App, entity: Entity) -> Vec2 {
    app.world()
        .get::<avian2d::prelude::LinearVelocity>(entity)
        .unwrap()
        .0
}

/// Thrust along the hull's own axes, so it doesn't turn.
fn thrust_along_hull(app: &mut App, ship: Entity, thrust: Vec2) {
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Relative { thrust, turn: 0.0 },
        ..default()
    });
}

/// Runs for `ticks` and returns the smallest gap between `ship` and `obstacle` on the way.
fn closest_gap(app: &mut App, ship: Entity, obstacle: Entity, ticks: u32) -> f32 {
    let mut closest = f32::INFINITY;
    for _ in 0..ticks {
        app.update();
        closest = closest.min(hull_gap(app, ship, obstacle));
    }
    closest
}

/// A ship below a slab, `gap` between its nose and the slab.
fn ship_before_slab(fitting: Fitting, gap: f32) -> (App, Entity, Entity) {
    let mut app = empty_app();
    let ship = spawn_test_ship_of(&mut app, fitting, Vec2::ZERO);
    let nose = app.world().get::<ShipStats>(ship).unwrap().bounds().max.y;
    let slab = spawn_slab(&mut app, Vec2::new(0.0, nose + gap + 3.0));
    app.update();
    (app, ship, slab)
}

#[test]
fn a_slow_ship_stops_before_a_rock() {
    let gap = CollisionAssistConfig::default().gap;
    for stock in [
        StockFitting::Light,
        StockFitting::Medium,
        StockFitting::Heavy,
    ] {
        for speed_in in [2.0, 9.0] {
            let (mut app, ship, slab) = ship_before_slab(stock.fitting(), 8.0);
            set_velocity(&mut app, ship, Vec2::Y * speed_in);
            let mut braked = false;
            run_until(&mut app, 64 * 6, |app| {
                braked |= app.world().get::<Propulsion>(ship).unwrap().linear.y < -0.3;
                braked && speed(app, ship) < 0.01
            });
            let stopped_at = hull_gap(&app, ship, slab);
            assert!(
                (stopped_at - gap).abs() < 0.1,
                "{stock:?} at {speed_in} m/s stops {stopped_at} m off"
            );
            assert!(speed(&app, ship) < 0.05, "stopped: {}", speed(&app, ship));
            assert!(braked, "the flames show it");
        }
    }
}

/// Also a ship coming in broadside, with its long side to the rock.
#[test]
fn a_ship_coming_in_sideways_stops_by_its_real_hull() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Heavy.fitting(), 8.0);
    app.world_mut()
        .entity_mut(ship)
        .insert(avian2d::prelude::Rotation::degrees(90.0));
    set_velocity(&mut app, ship, Vec2::Y * 6.0);
    let closest = closest_gap(&mut app, ship, slab, 64 * 5);
    assert!((0.4..0.6).contains(&closest), "{closest}");
}

#[test]
fn the_assist_holds_against_thrust_and_lets_the_ship_leave() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 2.5);
    thrust_along_hull(&mut app, ship, Vec2::Y);
    let closest = closest_gap(&mut app, ship, slab, 64 * 4);
    assert!((0.4..0.6).contains(&closest), "held off: {closest}");
    assert!(speed(&app, ship) < 0.05, "{}", speed(&app, ship));

    // Away at full thrust: as fast as in open space.
    thrust_along_hull(&mut app, ship, Vec2::NEG_Y);
    let mut open = empty_app();
    let free = spawn_test_ship_of(&mut open, StockFitting::Medium.fitting(), Vec2::ZERO);
    open.update();
    thrust_along_hull(&mut open, free, Vec2::NEG_Y);
    for _ in 0..32 {
        app.update();
        open.update();
    }
    let (leaving, expected) = (velocity(&app, ship).y, velocity(&open, free).y);
    assert!(
        (leaving - expected).abs() < 0.1,
        "leaves at {leaving}, free {expected}"
    );
}

#[test]
fn a_fast_ship_is_left_alone_all_the_way_in() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 10.0);
    set_velocity(&mut app, ship, Vec2::Y * 13.0);
    run_until(&mut app, 64 * 3, |app| {
        if hull_gap(app, ship, slab) < 0.3 {
            return true;
        }
        assert_eq!(
            app.world().get::<Propulsion>(ship).unwrap().linear,
            Vec2::ZERO
        );
        false
    });
    assert!(hull_gap(&app, ship, slab) < 0.3);
    assert!(speed(&app, ship) > 11.0, "{}", speed(&app, ship));
}

#[test]
fn a_ship_slides_along_a_rock() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 2.0);
    teleport(&mut app, ship, Vec2::new(-8.0, 0.0));
    set_velocity(&mut app, ship, Vec2::new(4.0, 4.0));
    let closest = closest_gap(&mut app, ship, slab, 64 * 2);
    assert!((0.4..0.6).contains(&closest), "{closest}");
    let sliding = velocity(&app, ship);
    assert!(
        sliding.x > 3.4 && sliding.y.abs() < 0.05,
        "keeps its way along the face: {sliding}"
    );
}

/// Against the rock's own motion: it drifts towards the ship, and it spins.
#[test]
fn a_ship_stops_before_a_drifting_rock() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 8.0);
    set_velocity(&mut app, slab, Vec2::NEG_Y * 2.0);
    set_velocity(&mut app, ship, Vec2::Y * 4.0);
    let closest = closest_gap(&mut app, ship, slab, 64 * 5);
    assert!((0.4..0.6).contains(&closest), "drifting: {closest}");

    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 4.0);
    teleport(&mut app, ship, Vec2::new(8.0, 0.0));
    app.world_mut()
        .get_mut::<avian2d::prelude::AngularVelocity>(slab)
        .unwrap()
        .0 = -0.2;
    set_velocity(&mut app, ship, Vec2::Y * 2.0);
    let closest = closest_gap(&mut app, ship, slab, 64 * 3);
    assert!(closest > 0.2, "spinning: {closest}");
}

/// Between two rocks with less room at its sides than the gap it keeps before them.
#[test]
fn a_ship_flies_through_a_narrow_gap() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -8.0));
    let half_width = app.world().get::<ShipStats>(ship).unwrap().bounds().max.x;
    for side in [-1.0, 1.0] {
        spawn_slab(&mut app, Vec2::new(side * (12.0 + half_width + 0.3), 0.0));
    }
    app.update();
    set_velocity(&mut app, ship, Vec2::Y * 5.0);
    for _ in 0..64 * 4 {
        app.update();
    }
    assert!(pos(&app, ship).y > 8.0, "{}", pos(&app, ship));
}

#[test]
fn a_ship_that_touches_a_rock_can_leave_it() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 0.0);
    thrust_along_hull(&mut app, ship, Vec2::NEG_Y);
    for _ in 0..64 {
        app.update();
    }
    assert!(hull_gap(&app, ship, slab) > 3.0);
}

/// A rock on the beam comes in as close as it is reeled.
#[test]
fn a_beamed_rock_does_not_trip_the_assist() {
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 6.0);
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        ..default()
    });
    run_until(&mut app, 64, |app| {
        app.world().get::<TractorBeam>(ship).unwrap().target() == Some(slab)
    });
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        aim: Vec2::Y,
        steering: Steering::Relative {
            thrust: Vec2::Y * 0.2,
            turn: 0.0,
        },
        ..default()
    });
    let closest = closest_gap(&mut app, ship, slab, 64 * 4);
    assert!(closest < 0.1, "{closest}");
}

/// Switched off, for AI pilots, and before other ships, nothing brakes. The switch works
/// during a match.
#[test]
fn the_assist_is_for_players_ships_before_obstacles_and_can_be_switched_off() {
    let touches = |app: &mut App, ship, obstacle| {
        set_velocity(app, ship, Vec2::Y * 5.0);
        closest_gap(app, ship, obstacle, 64 * 2) < 0.1
    };
    let (mut app, ship, slab) = ship_before_slab(StockFitting::Medium.fitting(), 4.0);
    app.world_mut()
        .resource_mut::<CollisionAssistConfig>()
        .player_ships = CollisionAssist::Off;
    assert!(touches(&mut app, ship, slab), "switched off");

    app.world_mut()
        .resource_mut::<CollisionAssistConfig>()
        .player_ships = CollisionAssist::On;
    teleport(&mut app, ship, Vec2::NEG_Y * 3.0);
    let slab = {
        app.world_mut().despawn(slab);
        spawn_slab(&mut app, Vec2::new(0.0, 8.0))
    };
    app.update();
    assert!(!touches(&mut app, ship, slab), "switched on again");

    let (mut app, ship, _) = ship_before_slab(StockFitting::Medium.fitting(), 30.0);
    let other = spawn_test_ship(&mut app, Vec2::Y * 9.0);
    app.update();
    assert!(touches(&mut app, ship, other), "a ship is no obstacle");

    app.world_mut().entity_mut(ship).insert(AiPilot::default());
    app.update();
    assert_eq!(
        app.world().get::<CollisionAssist>(ship),
        Some(&CollisionAssist::Off)
    );
}

#[test]
fn the_assist_brakes_before_everything_solid_and_unmoving() {
    use kyper_sim::salvage::Loot;
    let ahead = Vec2::Y * 14.0;
    for kind in ["wreck", "nest", "megastructure"] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        let obstacle = match kind {
            "wreck" => spawn_test_derelict(&mut app, DerelictKind::Wreck, ahead, Loot::Nothing),
            "nest" => {
                let config = app.world().resource::<ScavengerConfig>().clone();
                app.world_mut()
                    .spawn(kyper_sim::scavenger::nest_bundle(&config, ahead))
                    .id()
            }
            _ => app
                .world_mut()
                .spawn((
                    MegastructureSegment {
                        slabs: vec![Slab {
                            center: Vec3::ZERO,
                            half_size: Vec3::new(6.0, 2.0, 3.0),
                            rotation: Quat::IDENTITY,
                            kind: SlabKind::Girder,
                        }],
                    },
                    avian2d::prelude::Position(ahead),
                    Transform::from_translation(ahead.extend(0.0)),
                ))
                .id(),
        };
        app.update();
        set_velocity(&mut app, ship, Vec2::Y * 6.0);
        let closest = closest_gap(&mut app, ship, obstacle, 64 * 5);
        // It glides past the wreck's slanted side, a corner closer than it would stop.
        assert!((0.1..0.6).contains(&closest), "{kind}: {closest}");
    }
}

// --- Turn assist -------------------------------------------------------------------------

/// A steering mode in which the hull turns towards the thrust by itself.
type SelfTurning = fn(Vec2) -> Steering;

const SELF_TURNING: [(&str, SelfTurning); 2] = [
    ("twin-stick", |thrust| Steering::Absolute { thrust }),
    ("point", |thrust| Steering::Point {
        thrust,
        heading: PointHeading::FollowThrust,
    }),
];

fn steer(app: &mut App, ship: Entity, steering: Steering) {
    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering,
        ..default()
    });
}

/// Long and slim: about 8 × 1.5 m.
fn long_fitting() -> Fitting {
    let frames = || vec![Segment::frame(None), Segment::frame(None)];
    fitting(frames(), frames(), Some(Engine::Large))
}

/// Puts `ship` at `position`, heading for `+X`.
fn lay_along_x(app: &mut App, ship: Entity, position: Vec2) {
    use avian2d::prelude::{Position, Rotation};
    let rotation = Rotation::degrees(-90.0);
    app.world_mut().entity_mut(ship).insert((
        Position(position),
        rotation,
        Transform::from_translation(position.extend(0.0)).with_rotation(rotation.into()),
    ));
    app.update();
}

/// A long ship heading for `+X`, its side to a slab above it, `gap` away.
fn long_ship_beside_slab(gap: f32) -> (App, Entity, Entity) {
    let mut app = empty_app();
    let ship = spawn_test_ship_of(&mut app, long_fitting(), Vec2::ZERO);
    let slab = spawn_slab(&mut app, Vec2::new(0.0, 13.0));
    lay_along_x(&mut app, ship, Vec2::ZERO);
    let too_far = hull_gap(&app, ship, slab) - gap;
    lay_along_x(&mut app, ship, Vec2::Y * too_far);
    assert!((hull_gap(&app, ship, slab) - gap).abs() < 0.01);
    app.update();
    (app, ship, slab)
}

fn is_turn_blocked(app: &App, ship: Entity) -> bool {
    match app.world().get::<HullTurn>(ship).unwrap() {
        HullTurn::Free => false,
        HullTurn::Blocked => true,
    }
}

fn set_turn_assist(app: &mut App, assist: TurnAssist) {
    app.world_mut()
        .resource_mut::<TurnAssistConfig>()
        .player_ships = assist;
}

/// What a flight past an obstacle came to.
#[derive(Debug)]
struct Flight {
    closest: f32,
    /// How often the assist began to hold the turn back.
    blocks: u32,
}

fn fly_past(app: &mut App, ship: Entity, obstacle: Entity, ticks: u32) -> Flight {
    let mut flight = Flight {
        closest: f32::INFINITY,
        blocks: 0,
    };
    let mut was_blocked = false;
    for _ in 0..ticks {
        app.update();
        flight.closest = flight.closest.min(hull_gap(app, ship, obstacle));
        let blocked = is_turn_blocked(app, ship);
        flight.blocks += u32::from(blocked && !was_blocked);
        was_blocked = blocked;
    }
    flight
}

/// Away from the rock: it moves off broadside and turns, without a new input, as soon as its
/// motion makes the turn free. Without the assist, its stern swings into the rock.
#[test]
fn a_long_ship_leaves_a_rock_before_it_turns_away() {
    for (mode, steering) in SELF_TURNING {
        let (mut app, ship, slab) = long_ship_beside_slab(0.3);
        steer(&mut app, ship, steering(Vec2::NEG_Y));
        app.update();
        assert!(is_turn_blocked(&app, ship), "{mode}");
        let mut turned_from = None;
        let mut closest = f32::INFINITY;
        for _ in 0..64 * 3 {
            app.update();
            closest = closest.min(hull_gap(&app, ship, slab));
            if !is_turn_blocked(&app, ship) {
                turned_from.get_or_insert(hull_gap(&app, ship, slab));
            } else {
                assert_eq!(turned_from, None, "{mode}: starts once and goes through");
                assert!(heading(&app, ship).angle_to(Vec2::X).abs() < 0.02, "{mode}");
            }
        }
        assert!(closest > 0.1, "{mode}: {closest}");
        assert!(velocity(&app, ship).y < -10.0, "{mode}: moves away");
        assert!(
            heading(&app, ship).angle_to(Vec2::NEG_Y).abs() < 0.02,
            "{mode}"
        );
        // Half its length, less its half width, is what a turn on the spot takes.
        let turned_from = turned_from.unwrap();
        assert!(turned_from < 2.0, "{mode}: only at {turned_from} m");

        let (mut app, ship, slab) = long_ship_beside_slab(0.3);
        set_turn_assist(&mut app, TurnAssist::Off);
        steer(&mut app, ship, steering(Vec2::NEG_Y));
        let flight = fly_past(&mut app, ship, slab, 64);
        assert!(flight.closest < 0.05, "{mode}, switched off: {flight:?}");
        assert_eq!(flight.blocks, 0, "{mode}, switched off");
    }
}

/// Back along the rock, it flies stern first until it is past it, then turns round.
#[test]
fn a_long_ship_backs_out_along_a_rock_and_turns_past_it() {
    for (mode, steering) in SELF_TURNING {
        let (mut app, ship, slab) = long_ship_beside_slab(0.6);
        steer(&mut app, ship, steering(Vec2::NEG_X * 0.5));
        let flight = fly_past(&mut app, ship, slab, 32);
        assert!(is_turn_blocked(&app, ship), "{mode}");
        assert!(heading(&app, ship).angle_to(Vec2::X).abs() < 0.02, "{mode}");
        assert!(velocity(&app, ship).x < -1.0, "{mode}: moves back");
        assert_eq!(flight.blocks, 1, "{mode}");

        let flight = fly_past(&mut app, ship, slab, 64 * 6);
        assert!(flight.closest > 0.1, "{mode}: {flight:?}");
        assert!(flight.blocks <= 1, "{mode}: {flight:?}");
        assert!(
            heading(&app, ship).angle_to(Vec2::NEG_X).abs() < 0.02,
            "{mode}: turned round past the rock"
        );
    }
}

/// Slanted into the rock: it slides along it broadside, its bow doesn't swing in.
#[test]
fn a_long_ship_pushed_at_a_rock_slides_along_it() {
    for (mode, steering) in SELF_TURNING {
        let (mut app, ship, slab) = long_ship_beside_slab(1.5);
        let start = Vec2::new(-6.0, pos(&app, ship).y);
        lay_along_x(&mut app, ship, start);
        steer(&mut app, ship, steering(Vec2::new(0.3, 0.3)));
        let flight = fly_past(&mut app, ship, slab, 64);
        assert!(flight.closest > 0.1, "{mode}: {flight:?}");
        assert_eq!(flight.blocks, 1, "{mode}");
        assert!(heading(&app, ship).angle_to(Vec2::X).abs() < 0.02, "{mode}");
        assert!(velocity(&app, ship).x > 2.0, "{mode}: moves along");
    }
}

/// Between two rocks, less apart than the ship is long, it still goes where it is pushed.
#[test]
fn a_long_ship_gets_out_of_a_corridor_backwards() {
    for (mode, steering) in SELF_TURNING {
        let (mut app, ship, slab) = long_ship_beside_slab(0.7);
        let below = 2.0 * pos(&app, ship).y - 13.0;
        spawn_slab(&mut app, Vec2::new(0.0, below));
        steer(&mut app, ship, steering(Vec2::NEG_X * 0.5));
        let flight = fly_past(&mut app, ship, slab, 64 * 5);
        assert!(flight.closest > 0.1, "{mode}: {flight:?}");
        assert!(flight.blocks <= 2, "{mode}: {flight:?}");
        assert!(pos(&app, ship).x < -16.0, "{mode}: {}", pos(&app, ship));
        assert!(
            heading(&app, ship).angle_to(Vec2::NEG_X).abs() < 0.02,
            "{mode}"
        );
    }
}

/// Nothing changes in the open, to the last bit.
#[test]
fn a_turn_in_the_open_is_as_without_the_assist() {
    for (mode, steering) in SELF_TURNING {
        let [assisted, bare] = [TurnAssist::On, TurnAssist::Off].map(|assist| {
            // Far enough for the whole turn, near enough to be looked at.
            let (mut app, ship, _) = long_ship_beside_slab(7.0);
            set_turn_assist(&mut app, assist);
            steer(&mut app, ship, steering(Vec2::NEG_X));
            for _ in 0..64 {
                app.update();
            }
            (pos(&app, ship), heading(&app, ship))
        });
        assert_eq!(assisted, bare, "{mode}");
    }
}

/// A rock drifting off frees the turn, one drifting in holds it back.
#[test]
fn the_turn_assist_reckons_with_a_rocks_drift() {
    for (mode, steering) in SELF_TURNING {
        // Barely any thrust, so only the rock's motion counts.
        let push = steering(Vec2::NEG_X * 0.01);
        let blocked_beside = |gap: f32, drift: f32| {
            let (mut app, ship, slab) = long_ship_beside_slab(gap);
            set_velocity(&mut app, slab, Vec2::Y * drift);
            steer(&mut app, ship, push);
            app.update();
            is_turn_blocked(&app, ship)
        };
        assert!(blocked_beside(2.0, 0.0), "{mode}: too close");
        assert!(!blocked_beside(2.0, 5.0), "{mode}: drifts off in time");
        assert!(!blocked_beside(4.0, 0.0), "{mode}: far enough");
        assert!(blocked_beside(4.0, -5.0), "{mode}: drifts in");
    }
}

/// A ship that touches the rock with its bow may turn along it.
#[test]
fn a_ship_nose_to_a_rock_turns_along_it() {
    for (mode, steering) in SELF_TURNING {
        let (mut app, ship, slab) = ship_before_slab(StockFitting::Heavy.fitting(), 0.5);
        steer(&mut app, ship, steering(Vec2::X * 0.5));
        let mut closest = f32::INFINITY;
        run_until(&mut app, 64 * 2, |app| {
            closest = closest.min(hull_gap(app, ship, slab));
            heading(app, ship).angle_to(Vec2::X).abs() < 0.05
        });
        assert!(heading(&app, ship).angle_to(Vec2::X).abs() < 0.05, "{mode}");
        assert!(closest > 0.1, "{mode}: {closest}");
    }
}

/// Round a real rock, pushed any way: it turns or waits, but doesn't flicker between the two,
/// not even where the turn is only just free.
#[test]
fn the_turn_assist_does_not_flicker_round_a_rock() {
    for (mode, steering) in SELF_TURNING {
        for trial in 0..8 {
            let mut app = empty_app();
            let ship = spawn_test_ship_of(&mut app, long_fitting(), Vec2::ZERO);
            let to_rock = Vec2::from_angle(trial as f32 * 2.4);
            let rock = spawn_test_asteroid(&mut app, to_rock * 14.0, 6.0);
            app.update();
            let too_far = hull_gap(&app, ship, rock) - 0.9;
            teleport(&mut app, ship, to_rock * too_far);
            let push = Vec2::from_angle(trial as f32 * 1.13);
            steer(&mut app, ship, steering(push * 0.5));
            let flight = fly_past(&mut app, ship, rock, 64 * 4);
            assert!(flight.blocks <= 3, "{mode}, {trial}: {flight:?}");
        }
    }
}

/// The player's own turns, a held heading and AI pilots are left alone.
#[test]
fn the_turn_assist_is_for_players_hulls_that_turn_by_themselves() {
    let blocked = |steering: Steering, ai: bool| {
        let (mut app, ship, _) = long_ship_beside_slab(0.3);
        if ai {
            app.world_mut().entity_mut(ship).insert(AiPilot::default());
            app.update();
            let assist = app.world().get::<TurnAssist>(ship);
            assert_eq!(assist, Some(&TurnAssist::Off));
        }
        steer(&mut app, ship, steering);
        app.update();
        is_turn_blocked(&app, ship)
    };
    let thrust = Vec2::NEG_X;
    assert!(blocked(Steering::Absolute { thrust }, false));
    assert!(!blocked(Steering::Absolute { thrust }, true));
    assert!(!blocked(Steering::Relative { thrust, turn: 1.0 }, false));
    let heading = PointHeading::Hold;
    assert!(!blocked(Steering::Point { thrust, heading }, false));
}

// --- Ship parts ------------------------------------------------------------------------

fn part_conditions(app: &App, ship: Entity, wanted: impl Fn(Module) -> bool) -> Vec<Health> {
    let stats = app.world().get::<ShipStats>(ship).unwrap();
    let conditions = app.world().get::<PartConditions>(ship).unwrap();
    stats
        .breakable_parts
        .iter()
        .zip(conditions.iter())
        .filter(|(part, _)| wanted(part.module))
        .map(|(_, &condition)| condition)
        .collect()
}

/// Hits each part of `ship` that `wanted` picks, past its shield, with `share` of what
/// breaks it.
fn damage_parts(app: &mut App, ship: Entity, share: f32, wanted: impl Fn(Module) -> bool) {
    use avian2d::prelude::{Position, Rotation};
    app.world_mut().get_mut::<Shield>(ship).unwrap().charge = 0.0;
    let position = app.world().get::<Position>(ship).unwrap().0;
    let rotation = *app.world().get::<Rotation>(ship).unwrap();
    let parts = app.world().get::<ShipStats>(ship).unwrap();
    for part in parts.breakable_parts.clone() {
        if !wanted(part.module) {
            continue;
        }
        app.world_mut().write_message(kyper_sim::health::Damage {
            target: ship,
            amount: part.strength * share,
            point: position + rotation * part.centre,
            direction: Vec2::ZERO,
            area: HitArea::Point,
            source: None,
            kind: DamageKind::Force,
        });
    }
    app.update();
    app.update();
}

fn is_engine(module: Module) -> bool {
    matches!(module, Module::Engine(_))
}

fn is_jets(module: Module) -> bool {
    matches!(module, Module::Jets(_))
}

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

/// A `share` (%) of a part.
fn damaged_part(module: Module, percent: u8) -> DamagedPart {
    DamagedPart {
        module,
        condition: ConditionPercent::new(percent),
    }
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

// --- Rock families ---------------------------------------------------------------------

fn spawn_rock_of(
    app: &mut App,
    family: RockFamily,
    seed: u64,
    radius: f32,
    position: Vec2,
    rotation: f32,
) -> Entity {
    use kyper_sim::asteroid::{AsteroidFieldConfig, asteroid_bundle};
    let config = app.world().resource::<AsteroidFieldConfig>().clone();
    let shape = AsteroidShape::procedural(family, seed, radius);
    let rock = app
        .world_mut()
        .spawn(asteroid_bundle(shape, &config, position, rotation))
        .id();
    app.world_mut().flush();
    rock
}

/// The deepest place in a rock's bays: the point of its surface farthest inside its
/// outline, and the way out of there (both in its local frame), and how deep that is.
fn deepest_bay(app: &App, rock: Entity) -> (Vec2, Vec2, f32) {
    let outline = &app.world().get::<AsteroidShape>(rock).unwrap().vertices;
    let section = app.world().get::<CrossSection>(rock).unwrap();
    let depth = |point: Vec2| kyper_sim::geometry::polygon_distance(outline, point);
    let bottom = section
        .surface()
        .iter()
        .map(|&[start, end]| start.midpoint(end))
        .max_by(|a, b| depth(*a).total_cmp(&depth(*b)))
        .unwrap();
    let (mouth, outward) = kyper_sim::geometry::nearest_surface(outline, bottom).unwrap();
    (bottom, outward, mouth.distance(bottom))
}

/// Every family turned two ways, a quarter apart, each scene on a thread of its own.
fn on_every_family(scene: impl Fn(RockFamily, f32) + Sync) {
    std::thread::scope(|scope| {
        for family in RockFamily::ALL {
            let scene = &scene;
            std::thread::Builder::new()
                .name(format!("{family:?}"))
                .spawn_scoped(scope, move || {
                    for quarter in 0..2 {
                        scene(family, quarter as f32 * std::f32::consts::FRAC_PI_2 + 0.3);
                    }
                })
                .unwrap();
        }
    });
}

/// A bay is open space: a ship flies in, shots and sight reach its bottom, and it is lit
/// or dark like anywhere else.
#[test]
fn a_bay_lets_ships_shots_and_sight_in() {
    use avian2d::prelude::{Position, Rotation, SpatialQuery, SpatialQueryFilter};
    use bevy::ecs::system::RunSystemOnce;
    let mut app = empty_app();
    let rock = spawn_rock_of(&mut app, RockFamily::Bitten, 2, 9.0, Vec2::ZERO, 0.0);
    app.update();
    let (bottom, outward, depth) = deepest_bay(&app, rock);
    assert!(depth > 3.0, "{depth} m deep");
    let ship = spawn_test_ship(&mut app, bottom + outward * (depth + 8.0));
    app.world_mut()
        .entity_mut(ship)
        .insert(Rotation::radians(Vec2::Y.angle_to(-outward)));
    fit_weapon(&mut app, ship, WeaponKind::Cannon);
    app.update();
    let from = pos(&app, ship);
    let (sees_bottom, hit) = app
        .world_mut()
        .run_system_once(
            move |spatial: SpatialQuery, sections: Query<(), With<CrossSection>>| {
                let filter = SpatialQueryFilter::from_excluded_entities([ship]);
                let near_bottom = bottom + outward * 0.3;
                let blocked = kyper_sim::light::blocked_by_cross_section(
                    &spatial,
                    &sections,
                    from,
                    near_bottom,
                    &filter,
                );
                let direction = Dir2::new(-outward).unwrap();
                let hit = spatial.cast_ray(from, direction, 100.0, true, &filter);
                (!blocked, hit.unwrap().distance)
            },
        )
        .unwrap();
    assert!(sees_bottom);
    assert!((hit - from.distance(bottom)).abs() < 0.3, "{hit}");

    app.world_mut().entity_mut(ship).insert(ShipInput {
        steering: Steering::Absolute {
            thrust: -outward * 0.3,
        },
        ..default()
    });
    let mut nearest = f32::MAX;
    for _ in 0..64 * 6 {
        app.update();
        let rock_at = app.world().get::<Position>(rock).unwrap().0;
        nearest = nearest.min(pos(&app, ship).distance(rock_at + bottom));
    }
    assert!(
        nearest < depth - 0.5,
        "stopped {nearest} m off the bottom, {depth} m deep"
    );
}

/// Shot at until nothing is left, every family chips, splits and crumbles away without
/// making rock.
#[test]
fn every_family_can_be_shot_to_dust() {
    use kyper_sim::health::Damage;
    on_every_family(|family, turn| {
        let mut app = empty_app();
        spawn_rock_of(&mut app, family, 3, 5.0, Vec2::ZERO, turn);
        app.update();
        let (_, mut area) = total_asteroid_area(&mut app);
        let mut pieces = 1;
        for shot in 0..400 {
            let mut rocks = app
                .world_mut()
                .query_filtered::<(Entity, &avian2d::prelude::Position), With<Asteroid>>();
            let Some((target, at)) = rocks.iter(app.world()).next() else {
                assert!(pieces > 2, "{family:?}: split on the way");
                return;
            };
            let direction = Vec2::from_angle(turn + shot as f32 * 2.4);
            let point = at.0 - direction * 2.0;
            app.world_mut().write_message(Damage {
                target,
                amount: 30.0,
                point,
                direction,
                area: HitArea::Point,
                source: None,
                kind: DamageKind::Force,
            });
            app.update();
            app.update();
            let (count, left) = total_asteroid_area(&mut app);
            pieces = pieces.max(count);
            assert!(left <= area + 0.01, "{family:?}: {area} -> {left} m²");
            area = left;
        }
        panic!("{family:?}: {area} m² left");
    });
}

/// A ship clamps onto every family and drills, off a small one and off a big one, wherever
/// its beam happens to hold it.
#[test]
fn a_ship_clamps_onto_and_drills_every_family() {
    on_every_family(|family, turn| {
        for radius in [2.0, 10.0] {
            let mut app = empty_app();
            let rock = spawn_rock_of(&mut app, family, 1, radius, Vec2::ZERO, turn);
            let reach = app.world().get::<AsteroidShape>(rock).unwrap().reach();
            let ship = spawn_test_ship(&mut app, Vec2::new(0.0, -reach - 5.0));
            app.update();
            set_deposit(&mut app, rock, DepositKind::Brack);
            beam_and_press_drill(&mut app, ship, Steering::default());
            run_until(&mut app, 64 * 16, |app| {
                app.world().get::<Hold>(ship).unwrap().substances().units() >= 1
            });
            let drilled = app.world().get::<Hold>(ship).unwrap().substances().units();
            assert!(
                drilled >= 1,
                "{family:?} of radius {radius} turned {turn}: {:?} at {}",
                clamp(&app, ship),
                pos(&app, ship)
            );
        }
    });
}

/// Over a bay too narrow for it the ship clamps onto a shoulder, in a wide one onto the
/// bottom.
#[test]
fn a_ship_clamps_in_a_bay_it_fits_into() {
    for (radius, fits) in [(2.0, false), (11.0, true)] {
        let mut app = empty_app();
        let rock = spawn_rock_of(&mut app, RockFamily::Bitten, 1, radius, Vec2::ZERO, 0.0);
        app.update();
        let (bottom, outward, depth) = deepest_bay(&app, rock);
        // Turned so the bay opens towards the ship below.
        let turn = outward.angle_to(-Vec2::Y);
        let turned = Rot2::radians(turn);
        app.world_mut()
            .entity_mut(rock)
            .insert(avian2d::prelude::Rotation::radians(turn));
        let mouth = turned * bottom - Vec2::Y * depth;
        let ship = spawn_test_ship(&mut app, mouth - Vec2::Y * 7.0);
        app.update();
        beam_and_press_drill(&mut app, ship, Steering::default());
        run_until(&mut app, 64 * 12, |app| clamp(app, ship).is_welded());
        assert!(clamp(&app, ship).is_welded(), "radius {radius}");
        let is_inside = pos(&app, ship).y > mouth.y;
        assert_eq!(is_inside, fits, "radius {radius}: {}", pos(&app, ship));
    }
}

/// Rigs and sentries stand on the rock itself on every family, bays included, and stay on.
#[test]
fn rigs_and_sentries_hold_onto_every_family() {
    on_every_family(|family, turn| {
        let mut app = empty_app();
        let rock = spawn_rock_of(&mut app, family, 2, 6.0, Vec2::ZERO, turn);
        app.update();
        set_deposit(&mut app, rock, DepositKind::Brack);
        let sentry = spawn_test_sentry(&mut app, rock, Vec2::Y);
        let section = app.world().get::<CrossSection>(rock).unwrap();
        let foot = Rot2::radians(-turn) * pos(&app, sentry);
        let half_height = app.world().resource::<SentryConfig>().body.half_size.y;
        let gap = section.distance(foot) - half_height;
        assert!(gap.abs() < 0.2, "{family:?}: a sentry {gap} m off the rock");

        // From right below the rock's face, wherever that is.
        let below = (-1500..0)
            .map(|step| step as f32 * 0.01)
            .find(|&y| section.contains(Rot2::radians(-turn) * Vec2::new(0.0, y)))
            .unwrap();
        let ship = spawn_test_ship(&mut app, Vec2::new(0.0, below - 3.0));
        app.update();
        let rig = set_test_rig(&mut app, ship);
        for _ in 0..64 * 3 {
            app.update();
        }
        assert!(
            matches!(
                app.world().get::<Machine>(rig).unwrap().state,
                MachineState::OnRock { .. }
            ),
            "{family:?}: the rig came loose"
        );
        assert!(
            is_at_work(&app, sentry),
            "{family:?}: the sentry came loose"
        );
    });
}

/// A pilot after substances on the far side of a big rock finds its way round it, however
/// long it is and whether it has a bay facing the pilot.
#[test]
fn pilots_find_their_way_round_every_family() {
    on_every_family(|family, turn| {
        let mut app = empty_app();
        let ai = spawn_test_ai(&mut app, Vec2::new(0.0, -28.0));
        spawn_rock_of(&mut app, family, 4, 12.0, Vec2::ZERO, turn);
        let substances = spawn_test_asteroid(&mut app, Vec2::new(0.0, 28.0), 3.0);
        app.update();
        set_deposit(&mut app, substances, DepositKind::Brack);
        run_until(&mut app, 64 * 40, |app| clamp(app, ai).is_welded());
        assert!(
            clamp(&app, ai).is_welded(),
            "{family:?} turned {turn}: at {}",
            pos(&app, ai)
        );
        let health = app.world().get::<Health>(ai).unwrap();
        assert_eq!(health.current, health.max, "{family:?}: without a scratch");
    });
}

/// A pilot drills a rock of any family, small or big, whichever side it comes from.
#[test]
fn pilots_drill_every_family() {
    on_every_family(|family, turn| {
        for radius in [2.5, 9.0] {
            let mut app = empty_app();
            let ai = spawn_test_ai(&mut app, Vec2::new(0.0, -28.0));
            let rock = spawn_rock_of(&mut app, family, 6, radius, Vec2::ZERO, turn);
            app.update();
            set_deposit(&mut app, rock, DepositKind::Brack);
            run_until(&mut app, 64 * 40, |app| {
                app.world().get::<Hold>(ai).unwrap().substances().units() >= 1
            });
            assert!(
                app.world().get::<Hold>(ai).unwrap().substances().units() >= 1,
                "{family:?} of radius {radius} turned {turn}: at {}",
                pos(&app, ai)
            );
        }
    });
}

// --- How ships end -----------------------------------------------------------------------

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

/// How `ship` ended, if it is destroyed.
fn ship_end(app: &App, ship: Entity) -> Option<ShipEnd> {
    match app.world().get::<ShipInactive>(ship)? {
        ShipInactive::Destroyed { end, .. } => Some(*end),
        ShipInactive::Aboard | ShipInactive::Extracted { .. } => None,
    }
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

/// All the only derelict holds behind its sealed hatches.
fn sealed_stowage(app: &mut App) -> Vec<Stowage> {
    let mut loot = app.world_mut().query::<&kyper_sim::salvage::DerelictLoot>();
    loot.single(app.world()).unwrap().0.clone()
}

/// The same without the materials beside it.
fn sealed_loot(app: &mut App) -> Vec<kyper_sim::salvage::Loot> {
    sealed_stowage(app)
        .into_iter()
        .map(|stowage| stowage.loot)
        .collect()
}

/// Destroys `ship` with a weak hit on its core, so that it ends as a derelict.
fn bring_down(app: &mut App, ship: Entity) {
    let middle = pos(app, ship);
    let mut entity = app.world_mut().entity_mut(ship);
    entity.get_mut::<Shield>().unwrap().charge = 0.0;
    entity.get_mut::<Health>().unwrap().current = 0.05;
    hit_at(app, ship, 10.0, middle);
    app.update();
    assert_eq!(ship_end(app, ship), Some(ShipEnd::Derelict));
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

// --- How AI pilots finish a rival ---------------------------------------------------------

/// A pilot with `weapon`, a cannon as a spare and a rocket, 18 m from a rival without a
/// shield that flies `fitting` with `units` of Brack aboard.
fn finish_scene(weapon: WeaponKind, fitting: StockFitting, units: u32) -> (App, Entity, Entity) {
    let mut app = empty_app();
    let pilot = spawn_sharp_ai(&mut app, Vec2::ZERO);
    let rival = spawn_test_ship_of(&mut app, fitting.fitting(), Vec2::new(0.0, 18.0));
    app.update();
    fit_weapon(&mut app, pilot, weapon);
    give_items(&mut app, pilot, ItemKind::Rocket, 1);
    let config = app.world().resource::<HoldConfig>().clone();
    let mut hold = app.world_mut().get_mut::<Hold>(pilot).unwrap();
    assert!(hold.add(Thing::Weapon(WeaponKind::Cannon), &config));
    let mut rival_ship = app.world_mut().entity_mut(rival);
    rival_ship.get_mut::<Shield>().unwrap().charge = 0.0;
    rival_ship
        .get_mut::<Hold>()
        .unwrap()
        .set_substances(brack(units));
    (app, pilot, rival)
}

/// How the rival of a [`finish_scene`] ends.
fn finished(app: &mut App, rival: Entity) -> ShipEnd {
    run_until(app, 64 * 20, |app| ship_end(app, rival).is_some());
    ship_end(app, rival).expect("brought down")
}

/// A pilot brings a rival with full pods down with its spare cannon or weak charges, and an
/// empty one with all it has.
#[test]
fn ai_spares_the_loot_of_a_loaded_rival() {
    use WeaponKind::{Cannon, ChargeCannon, GrenadeLauncher};
    for (weapon, finishing_weapon) in [(GrenadeLauncher, Cannon), (ChargeCannon, ChargeCannon)] {
        let (mut app, pilot, rival) = finish_scene(weapon, StockFitting::Medium, 120);
        assert_eq!(finished(&mut app, rival), ShipEnd::Derelict, "{weapon:?}");
        assert_eq!(
            app.world().get::<Weapons>(pilot).unwrap().fitted(),
            finishing_weapon
        );
        assert_eq!(item_count(&app, pilot, ItemKind::Rocket), 1, "held back");

        let (mut app, _, rival) = finish_scene(weapon, StockFitting::Medium, 0);
        assert_eq!(finished(&mut app, rival), ShipEnd::Explosion, "{weapon:?}");
    }
}

/// With a rocket and a cannon only, a pilot launches the rocket at an empty rival whose shield
/// is nearly gone, and keeps it for a loaded one.
#[test]
fn ai_holds_its_rocket_back_from_a_loaded_rival() {
    for (units, launches) in [(0, true), (120, false)] {
        let (mut app, pilot, rival) = finish_scene(WeaponKind::Cannon, StockFitting::Medium, units);
        app.world_mut().get_mut::<Shield>(rival).unwrap().charge = 60.0;
        assert_eq!(
            uses_item(&mut app, pilot, ItemKind::Rocket, 64 * 2),
            launches,
            "{units} units aboard"
        );
    }
}

/// How the pilot of a [`finish_scene`] with a grenade launcher means to finish its rival.
fn finish_chosen(app: &mut App, pilot: Entity) -> Finish {
    run_until(app, 48, |app| {
        matches!(ai_goal(app, pilot), AiGoal::Engage { .. })
    });
    match ai_goal(app, pilot) {
        AiGoal::Engage { finish, .. } => finish,
        goal => panic!("should fight: {goal:?}"),
    }
}

/// It takes the sure kill if it wouldn't live through a longer fight, or has no room for the
/// loot.
#[test]
fn ai_takes_the_sure_kill_in_danger_or_with_nothing_to_gain() {
    let scene = || finish_scene(WeaponKind::GrenadeLauncher, StockFitting::Medium, 120);
    let careful = Finish::Careful {
        weapon: WeaponKind::Cannon,
    };
    let (mut app, pilot, _) = scene();
    assert_eq!(finish_chosen(&mut app, pilot), careful);

    let (mut app, pilot, _) = scene();
    app.world_mut().get_mut::<Shield>(pilot).unwrap().charge = 0.0;
    assert_eq!(finish_chosen(&mut app, pilot), Finish::Sure, "in danger");

    let (mut app, pilot, _) = scene();
    let config = app.world().resource::<HoldConfig>().clone();
    let mut hold = app.world_mut().get_mut::<Hold>(pilot).unwrap();
    let room = hold.room_for_substances(&config);
    hold.add_substances(brack(room), &config);
    assert_eq!(finish_chosen(&mut app, pilot), Finish::Sure, "no room");
}

/// It goes by what shows: a light ship has no pods to show its full hold, and nothing tells
/// that there is a relic in one.
#[test]
fn ai_judges_a_rival_by_what_shows() {
    let (mut app, pilot, _) = finish_scene(WeaponKind::GrenadeLauncher, StockFitting::Light, 100);
    assert_eq!(finish_chosen(&mut app, pilot), Finish::Sure, "no pods");

    let (mut app, pilot, rival) =
        finish_scene(WeaponKind::GrenadeLauncher, StockFitting::Medium, 0);
    let relic = Thing::Valuable(Valuable::Relic);
    let config = app.world().resource::<HoldConfig>().clone();
    let mut hold = app.world_mut().get_mut::<Hold>(rival).unwrap();
    assert!(hold.add(relic, &config));
    assert_eq!(finish_chosen(&mut app, pilot), Finish::Sure, "a relic");
}

/// The data core that shows on a Guard is worth bringing it down with care; without one it gets
/// all the pilot has.
#[test]
fn ai_spares_the_data_core_of_a_guard() {
    let careful = Finish::Careful {
        weapon: WeaponKind::Cannon,
    };
    for (has_core, expected) in [(true, careful), (false, Finish::Sure)] {
        let (mut app, pilot, rival) =
            finish_scene(WeaponKind::GrenadeLauncher, StockFitting::Medium, 0);
        app.world_mut().despawn(rival);
        let slot = [Vec2::new(0.0, 18.0)];
        let guard = spawn_test_squad(&mut app, GuardAlert::Patrol, &slot, Vec2::NEG_Y)[0];
        if has_core {
            give_data_core(&mut app, guard, Rarity::Rare);
        }
        assert_eq!(finish_chosen(&mut app, pilot), expected, "{has_core}");
    }
}

/// A pilot goes for a lone Guard that shows a data core, but not for one without, nor for one
/// with its squad about it.
#[test]
fn ai_stalks_a_guard_for_its_data_core_but_not_in_a_squad() {
    for (has_core, size, stalks) in [(true, 1, true), (false, 1, false), (true, 4, false)] {
        let (mut app, pilot, rival) = ambush_scene();
        app.world_mut().despawn(rival);
        let slots: Vec<Vec2> = (0..size)
            .map(|index| Vec2::new(3.0 + 4.0 * index as f32, 50.0))
            .collect();
        let guards = spawn_test_squad(&mut app, GuardAlert::Lockdown, &slots, Vec2::NEG_Y);
        for &guard in &guards {
            give_data_core(&mut app, guard, Rarity::Exotic);
            if !has_core {
                let core = Thing::Valuable(Valuable::DataCore(Rarity::Exotic));
                let mut hold = app.world_mut().get_mut::<Hold>(guard).unwrap();
                hold.take(core, 1);
            }
        }
        let is_stalking = |app: &mut App| matches!(ai_goal(app, pilot), AiGoal::Ambush { .. });
        let stalked = happens_within(&mut app, 64, is_stalking);
        assert_eq!(stalked, stalks, "{has_core}, {size} Guards");
    }
}

/// Full pods or a full canister on a mount make a rival worth an ambush from farther off.
#[test]
fn ai_goes_farther_to_ambush_a_rival_that_shows_its_load() {
    for (in_hold, on_mount, ambushes) in [(0, 0, false), (120, 0, true), (0, 60, true)] {
        let (mut app, pilot, rival) = ambush_scene();
        teleport(&mut app, rival, Vec2::new(3.0, 60.0));
        app.world_mut()
            .get_mut::<Hold>(rival)
            .unwrap()
            .set_substances(brack(in_hold));
        if on_mount > 0 {
            mount_canister(&mut app, rival, 0, on_mount);
        }
        // Weak enough to go out of its way for, and coming closer.
        app.world_mut().get_mut::<Shield>(rival).unwrap().charge = 50.0;
        set_velocity(&mut app, rival, Vec2::new(0.0, -5.0));
        let stalks = |app: &mut App| matches!(ai_goal(app, pilot), AiGoal::Ambush { .. });
        let stalked = happens_within(&mut app, 64, stalks);
        assert_eq!(stalked, ambushes, "{in_hold} and {on_mount} units");
    }
}

// --- The hunting tools --------------------------------------------------------------------

fn ionization(app: &App, ship: Entity) -> Ionization {
    *app.world().get::<Ionization>(ship).unwrap()
}

/// Every part's condition added up, the main ones too.
fn hull_left(app: &App, ship: Entity) -> f32 {
    let parts = app.world().get::<PartConditions>(ship).unwrap();
    health(app, ship) + parts.iter().map(|part| part.current).sum::<f32>()
}

/// The ion cannon breaks a full shield with its third hit, and the next one slows the engines
/// but hardly hurts the parts.
#[test]
fn an_ion_cannon_breaks_a_shield_and_then_slows_the_engines() {
    let mut app = empty_app();
    let shooter = spawn_test_ship(&mut app, Vec2::ZERO);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, 14.0));
    fit_weapon(&mut app, shooter, WeaponKind::IonCannon);
    app.update();
    let config = app.world().resource::<IonCannonConfig>().clone();
    let whole = hull_left(&app, target);
    let fire = |app: &mut App| {
        app.world_mut().entity_mut(shooter).insert(ShipInput {
            aim: Vec2::Y,
            fire: true,
            brake: true,
            ..default()
        });
        app.update();
    };
    let mut ticks = 0;
    while shield(&app, target) > 0.0 {
        assert_eq!(ionization(&app, target), Ionization::Clear);
        fire(&mut app);
        ticks += 1;
        assert!(ticks < 64 * 4, "shield: {}", shield(&app, target));
    }
    assert!(
        ticks > 2 * config.cooldown_ticks,
        "takes more than two hits: {ticks} ticks"
    );
    assert_eq!(hull_left(&app, target), whole, "none carried over");
    while ionization(&app, target) == Ionization::Clear {
        fire(&mut app);
        ticks += 1;
        assert!(ticks < 64 * 8, "never reached the hull");
    }
    assert!((hull_left(&app, target) - (whole - config.hull_damage)).abs() < 1e-3);
}

/// Hits a ship whose shield is down with an ion shot in every one of `ticks` and has it thrust
/// ahead; returns how fast it got.
fn speed_under_ion_fire(app: &mut App, ship: Entity, ticks: u32, hits: bool) -> f32 {
    for _ in 0..ticks {
        app.world_mut().get_mut::<Shield>(ship).unwrap().charge = 0.0;
        if hits {
            let point = pos(app, ship);
            app.world_mut().write_message(kyper_sim::health::Damage {
                target: ship,
                amount: 34.0,
                point,
                direction: Vec2::X,
                area: HitArea::Point,
                source: None,
                // Only what it does to the engines.
                kind: DamageKind::Ion { hull_damage: 0.0 },
            });
        }
        app.world_mut().entity_mut(ship).insert(ShipInput {
            steering: Steering::Absolute { thrust: Vec2::Y },
            ..default()
        });
        app.update();
    }
    app.world()
        .get::<avian2d::prelude::LinearVelocity>(ship)
        .unwrap()
        .0
        .length()
}

/// Hit all the time, a ship is slowed only for a moment, then flies in full for longer than
/// that before it can be slowed again.
#[test]
fn ion_shots_slow_a_ship_but_never_lock_it() {
    let mut app = empty_app();
    let config = app.world().resource::<IonizationConfig>().clone();
    let slowed = spawn_test_ship(&mut app, Vec2::new(-20.0, 0.0));
    let slowed_speed = speed_under_ion_fire(&mut app, slowed, 48, true);
    let Ionization::Slowed { until_tick } = ionization(&app, slowed) else {
        panic!("slowed: {:?}", ionization(&app, slowed))
    };
    let mut slowed_ticks = 48;
    while let Ionization::Slowed { until_tick: until } = ionization(&app, slowed) {
        assert_eq!(until, until_tick, "further hits don't make it longer");
        speed_under_ion_fire(&mut app, slowed, 1, true);
        slowed_ticks += 1;
    }
    assert!(slowed_ticks <= config.slowed_ticks + 3, "{slowed_ticks}");
    let mut immune_ticks = 0;
    while let Ionization::Immune { .. } = ionization(&app, slowed) {
        speed_under_ion_fire(&mut app, slowed, 1, true);
        immune_ticks += 1;
    }
    assert!(immune_ticks > slowed_ticks, "{immune_ticks}");

    let unharmed = spawn_test_ship(&mut app, Vec2::new(20.0, 0.0));
    let full_speed = speed_under_ion_fire(&mut app, unharmed, 48, false);
    assert!(
        slowed_speed > 0.2 * full_speed && slowed_speed < 0.7 * full_speed,
        "{slowed_speed} of {full_speed} m/s"
    );
}

/// What an ion shot finishes off goes dead, however much there is aboard that explodes.
#[test]
fn an_ion_shot_leaves_a_derelict_ship() {
    for kind in [DamageKind::Force, DamageKind::Ion { hull_damage: 500.0 }] {
        let mut app = empty_app();
        let ship = spawn_test_ship(&mut app, Vec2::ZERO);
        app.update();
        give_items(&mut app, ship, ItemKind::Rocket, 4);
        app.world_mut().get_mut::<Shield>(ship).unwrap().charge = 0.0;
        app.world_mut().write_message(kyper_sim::health::Damage {
            target: ship,
            amount: 500.0,
            point: Vec2::ZERO,
            direction: Vec2::X,
            area: HitArea::Point,
            source: None,
            kind,
        });
        app.update();
        app.update();
        let Some(&ShipInactive::Destroyed { end, .. }) = app.world().get::<ShipInactive>(ship)
        else {
            panic!("destroyed by {kind:?}")
        };
        match kind {
            DamageKind::Force | DamageKind::Collision { .. } => {
                assert!(matches!(end, ShipEnd::Explosion))
            }
            DamageKind::Ion { .. } => assert!(matches!(end, ShipEnd::Derelict)),
        }
    }
}

fn cargo_scan(app: &App, ship: Entity) -> CargoScan {
    *app.world().get::<CargoScan>(ship).unwrap()
}

fn last_scanned(app: &App, ship: Entity) -> LastScanned {
    *app.world().get::<LastScanned>(ship).unwrap()
}

/// A ship with `bow` and one `distance` (m) ahead of it with a warp beacon in its hold.
fn scan_scene(bow: Bow, distance: f32) -> (App, Entity, Entity) {
    let mut app = empty_app();
    let scanner = spawn_test_ship_of(&mut app, medium_with(bow), Vec2::ZERO);
    let target = spawn_test_ship(&mut app, Vec2::new(0.0, distance));
    app.update();
    give_items(&mut app, target, ItemKind::RepairKit, 1);
    give_items(&mut app, target, ItemKind::WarpBeacon, 1);
    (app, scanner, target)
}

/// Turns the turret of `ship` to `aim` for `ticks`.
fn point_turret(app: &mut App, ship: Entity, aim: Vec2, ticks: u32) {
    for _ in 0..ticks {
        app.world_mut()
            .entity_mut(ship)
            .insert(ShipInput { aim, ..default() });
        app.update();
    }
}

/// The scan takes a moment with the turret on the ship, tells the rarest thing aboard and the
/// scanned ship that it happened, and stays while the ship is in sight.
#[test]
fn a_scanner_bow_reads_the_cargo_of_the_ship_the_turret_is_on() {
    let (mut app, scanner, target) = scan_scene(Bow::Scanner, 20.0);
    let scan_ticks = app.world().resource::<ScanConfig>().scan_ticks;
    point_turret(&mut app, scanner, Vec2::Y, scan_ticks / 2);
    assert!(matches!(
        cargo_scan(&app, scanner),
        CargoScan::Scanning { target: on, .. } if on == target
    ));
    assert_eq!(last_scanned(&app, target), LastScanned(None));

    // Off it, it starts over.
    point_turret(&mut app, scanner, Vec2::X, 48);
    assert_eq!(cargo_scan(&app, scanner), CargoScan::Idle);
    point_turret(&mut app, scanner, Vec2::Y, scan_ticks / 2);
    assert!(matches!(
        cargo_scan(&app, scanner),
        CargoScan::Scanning { .. }
    ));
    point_turret(&mut app, scanner, Vec2::Y, scan_ticks);
    let CargoScan::Done {
        target: scanned,
        report: CargoReport::Carries {
            rarest,
            rough_worth,
        },
    } = cargo_scan(&app, scanner)
    else {
        panic!("done: {:?}", cargo_scan(&app, scanner))
    };
    assert_eq!(scanned, target);
    assert_eq!(rarest, Thing::Item(ItemKind::WarpBeacon));
    assert!(rough_worth > 0);
    assert!(
        last_scanned(&app, target).0.is_some(),
        "its pilot learns it"
    );
    assert_eq!(last_scanned(&app, scanner), LastScanned(None));

    point_turret(&mut app, scanner, Vec2::X, 48);
    assert!(
        matches!(cargo_scan(&app, scanner), CargoScan::Done { .. }),
        "still known while it is in sight"
    );
}

#[test]
fn a_scan_needs_the_scanner_bow_range_and_sight() {
    let range = ScanConfig::default().range;
    for (bow, distance, scans) in [
        (Bow::Scanner, range - 5.0, true),
        (Bow::Scanner, range + 5.0, false),
        (Bow::Basic, 20.0, false),
        (Bow::Salvage, 20.0, false),
    ] {
        let (mut app, scanner, _) = scan_scene(bow, distance);
        point_turret(&mut app, scanner, Vec2::Y, 32);
        assert_eq!(
            cargo_scan(&app, scanner) != CargoScan::Idle,
            scans,
            "{bow:?} at {distance} m"
        );
    }
    let (mut app, scanner, target) = scan_scene(Bow::Scanner, 24.0);
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 5.0);
    point_turret(&mut app, scanner, Vec2::Y, 32);
    assert!(!sees(&app, scanner, target), "a rock in between");
    assert_eq!(cargo_scan(&app, scanner), CargoScan::Idle);
}

/// How long a ship with `bow` takes to open a satellite's hatch.
fn ticks_to_open_a_hatch(bow: Bow) -> u32 {
    use kyper_sim::salvage::Loot;
    let mut app = empty_app();
    let satellite = spawn_test_derelict(
        &mut app,
        DerelictKind::Satellite,
        Vec2::new(0.0, 12.0),
        Loot::Nothing,
    );
    let ship = spawn_test_ship_of(&mut app, medium_with(bow), Vec2::ZERO);
    app.update();
    hold_beam(&mut app, ship, Vec2::Y, true);
    run_until(&mut app, 64, |app| {
        matches!(salvage_state(app, ship), Salvage::Working { .. })
    });
    let mut ticks = 0;
    run_until(&mut app, 64 * 30, |app| {
        ticks += 1;
        spot_state(app, satellite) == SpotState::Open
    });
    assert_eq!(spot_state(&app, satellite), SpotState::Open);
    ticks
}

#[test]
fn a_salvage_bow_opens_hatches_twice_as_fast() {
    let (basic, salvage) = (
        ticks_to_open_a_hatch(Bow::Basic),
        ticks_to_open_a_hatch(Bow::Salvage),
    );
    assert!(
        (basic as i32 - 2 * salvage as i32).abs() <= 3,
        "{salvage} ticks, {basic} with a basic bow"
    );
}

/// An AI pilot takes the ion cannon to an enemy's shield, and its other weapon to the hull.
#[test]
fn ai_swaps_the_ion_cannon_out_once_the_shield_is_down() {
    let mut app = empty_app();
    let ai = spawn_test_ai(&mut app, Vec2::ZERO);
    fit_weapon(&mut app, ai, WeaponKind::Cannon);
    let config = app.world().resource::<HoldConfig>().clone();
    app.update();
    let mut hold = app.world_mut().get_mut::<Hold>(ai).unwrap();
    assert!(hold.add(Thing::Weapon(WeaponKind::IonCannon), &config));
    let enemy = spawn_test_ship(&mut app, Vec2::new(5.0, 18.0));
    let fitted = |app: &App| app.world().get::<Weapons>(ai).unwrap().fitted();
    let set_shield = |app: &mut App, share: f32| {
        let mut shield = app.world_mut().get_mut::<Shield>(enemy).unwrap();
        shield.charge = shield.max * share;
    };
    run_until(&mut app, 64 * 2, |app| {
        set_shield(app, 1.0);
        fitted(app) == WeaponKind::IonCannon
    });
    assert_eq!(fitted(&app), WeaponKind::IonCannon, "against the shield");
    run_until(&mut app, 64 * 4, |app| {
        set_shield(app, 0.0);
        fitted(app) == WeaponKind::Cannon
    });
    assert_eq!(fitted(&app), WeaponKind::Cannon, "against the hull");
}

// --- Collector drones ------------------------------------------------------------------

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
        });
    app.world_mut().get_mut::<Tug>(drone).unwrap().kind = TugKind::ShipCollector { return_tick: 0 };
    run_ticks(&mut app, 64 * 3);
    assert_eq!(pickups(&mut app), [Pickup::Item(ItemKind::CollectorDrone)]);
}

/// 8 pilots that choose their goals every 16 ticks do so on 8 different ones.
#[test]
fn pilots_think_on_different_ticks() {
    let mut app = match_app(MatchSettings {
        ai_count: 8,
        seed: Some(1),
        ..default()
    });
    app.update();
    let interval = app.world().resource::<AiConfig>().think_interval_ticks as u64;
    let mut pilots = app.world_mut().query::<&AiPilot>();
    let turns: std::collections::HashSet<u64> = pilots
        .iter(app.world())
        .map(|pilot| pilot.next_think_tick % interval)
        .collect();
    assert_eq!(turns.len(), 8, "{turns:?}");
}

/// How long the ticks of a match with 8 AI ships take, above all the slowest, which an average
/// hides: the whole tick, and [`SimSet::Input`] by itself, which without Guards is next to only
/// the pilots. Plays the first `KYPER_TICK_COST_SECS` (60) of the matches of 3 seeds, each 3
/// times over, and counts for each tick the shortest time it took: the simulation repeats
/// exactly, what else the machine does meanwhile doesn't. The digest tells whether a change
/// left the matches as they were. Run with `--release -- --ignored --nocapture`.
#[test]
#[ignore]
fn slowest_ticks() {
    const REPEATS: u32 = 3;
    let secs: u32 = std::env::var("KYPER_TICK_COST_SECS")
        .ok()
        .and_then(|secs| secs.parse().ok())
        .unwrap_or(60);
    println!(
        "{:<8}{:<8}{:>10}{:>10}{:>10}{:>10}  (ms)",
        "seed", "", "mean", "99 %", "99.9 %", "slowest"
    );
    for seed in 1..=3 {
        let (mut costs, digest) = time_ticks(seed, secs * 64);
        for _ in 1..REPEATS {
            let (again, digest_again) = time_ticks(seed, secs * 64);
            assert_eq!(digest, digest_again, "seed {seed} plays out the same");
            for (cost, again) in costs.iter_mut().zip(again) {
                cost.whole = cost.whole.min(again.whole);
                cost.pilots = cost.pilots.min(again.pilots);
            }
        }
        let row = |label: &str, mut times: Vec<Duration>| {
            times.sort();
            let mean = times.iter().sum::<Duration>() / times.len() as u32;
            let quantile = |share: f64| times[((times.len() - 1) as f64 * share) as usize];
            let ms = |time: Duration| format!("{:.2}", time.as_secs_f64() * 1e3);
            println!(
                "{seed:<8}{label:<8}{:>10}{:>10}{:>10}{:>10}",
                ms(mean),
                ms(quantile(0.99)),
                ms(quantile(0.999)),
                ms(quantile(1.0))
            );
        };
        row("tick", costs.iter().map(|cost| cost.whole).collect());
        row("pilots", costs.iter().map(|cost| cost.pilots).collect());
        println!("{seed:<8}digest {digest:016x}");
    }
}

struct TickCost {
    whole: Duration,
    pilots: Duration,
}

/// Plays `ticks` of a match with 8 AI ships and returns what each took, and a digest of where
/// the ships were all along. Leaves out the first second, in which the world is built.
fn time_ticks(seed: u64, ticks: u32) -> (Vec<TickCost>, u64) {
    use std::hash::{DefaultHasher, Hash, Hasher};
    use std::time::Instant;

    #[derive(Resource)]
    struct PilotTimer {
        started: Instant,
        took: Duration,
    }

    let mut app = match_app(MatchSettings {
        ai_count: 8,
        seed: Some(seed),
        ..default()
    });
    app.insert_resource(MegastructureConfig::default())
        .insert_resource(PilotTimer {
            started: Instant::now(),
            took: Duration::ZERO,
        })
        .add_systems(
            FixedUpdate,
            (
                (|mut timer: ResMut<PilotTimer>| timer.started = Instant::now())
                    .before(SimSet::Input),
                (|mut timer: ResMut<PilotTimer>| timer.took = timer.started.elapsed())
                    .after(SimSet::Input)
                    .before(SimSet::Control),
            ),
        );
    for _ in 0..64 {
        app.update();
    }
    let mut digest = DefaultHasher::new();
    let mut ships = app
        .world_mut()
        .query_filtered::<&avian2d::prelude::Position, With<AiPilot>>();
    let mut costs = Vec::new();
    for _ in 0..ticks {
        let started = Instant::now();
        app.update();
        let whole = started.elapsed();
        if match_state(&app) != MatchState::Running {
            break;
        }
        costs.push(TickCost {
            whole,
            pilots: app.world().resource::<PilotTimer>().took,
        });
        for position in ships.iter(app.world()) {
            position.0.to_array().map(f32::to_bits).hash(&mut digest);
        }
    }
    (costs, digest.finish())
}
