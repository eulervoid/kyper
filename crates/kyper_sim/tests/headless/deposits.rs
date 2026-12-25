//! What rocks yield, and how they wear down.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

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
    let shot_out: f32 = outcomes.iter().map(|(shot_out, _)| shot_out).sum();
    let drilled: f32 = outcomes.iter().map(|(_, drilled)| drilled).sum();
    assert!(shot_out > 0.0);
    assert!(
        shot_out < 0.7 * drilled,
        "{shot_out} shot out, {drilled} drilled"
    );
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
