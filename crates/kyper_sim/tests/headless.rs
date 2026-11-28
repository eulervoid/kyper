//! The simulation must run without any rendering or windowing (future dedicated server).

use std::time::Duration;

use bevy::{prelude::*, time::TimeUpdateStrategy};
use kyper_sim::prelude::*;

fn headless_app() -> App {
    let mut app = App::new();
    app.add_plugins((MinimalPlugins, TransformPlugin, SimPlugin::default()))
        .insert_resource(TimeUpdateStrategy::ManualDuration(Duration::from_secs_f64(
            1.0 / kyper_sim::TICK_HZ,
        )));
    app.finish();
    app.cleanup();
    app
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

    // Thrust right, aim right.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        thrust: Vec2::X,
        aim: Vec2::X,
        ..default()
    });
    for _ in 0..64 {
        app.update();
    }

    let tf = app.world().get::<Transform>(ship).unwrap();
    assert!(tf.translation.x > 0.5, "ship should have moved right: {:?}", tf.translation);
    let heading = (tf.rotation * Vec3::Y).truncate();
    assert!(heading.angle_to(Vec2::X).abs() < 0.2, "ship should face right: {heading:?}");

    let asteroids = app.world_mut().query::<&Asteroid>().iter(app.world()).count();
    assert!(asteroids > 20, "asteroid field should spawn, got {asteroids}");
}

#[test]
fn same_seed_same_world() {
    let positions = |seed| {
        let mut app = App::new();
        app.add_plugins((MinimalPlugins, TransformPlugin, SimPlugin { seed, ..default() }));
        app.update();
        let mut q = app.world_mut().query_filtered::<&Transform, With<Asteroid>>();
        let mut v: Vec<_> = q.iter(app.world()).map(|t| t.translation.truncate()).collect();
        v.sort_by(|a, b| a.x.total_cmp(&b.x));
        v
    };
    assert_eq!(positions(1), positions(1));
    assert_ne!(positions(1), positions(2));
}

/// App with no random asteroid field, for controlled scenarios.
fn empty_app() -> App {
    let mut app = headless_app();
    app.update(); // run Startup, which spawns the random field
    let asteroids: Vec<Entity> = app
        .world_mut()
        .query_filtered::<Entity, With<Asteroid>>()
        .iter(app.world())
        .collect();
    for e in asteroids {
        app.world_mut().despawn(e);
    }
    let holes: Vec<Entity> = app
        .world_mut()
        .query_filtered::<Entity, With<BlackHole>>()
        .iter(app.world())
        .collect();
    for e in holes {
        app.world_mut().despawn(e);
    }
    app
}

fn spawn_test_asteroid(app: &mut App, position: Vec2, radius: f32) -> Entity {
    use kyper_sim::asteroid::{AsteroidFieldConfig, asteroid_bundle};
    let config = app.world().resource::<AsteroidFieldConfig>().clone();
    let outline: Vec<Vec2> = (0..12)
        .map(|i| Vec2::from_angle(i as f32 / 12.0 * std::f32::consts::TAU) * radius)
        .collect();
    app.world_mut().spawn(asteroid_bundle(outline, &config, position, 0.0)).id()
}

fn total_asteroid_area(app: &mut App) -> (usize, f32) {
    let mut q = app.world_mut().query::<&AsteroidShape>();
    let shapes: Vec<_> = q.iter(app.world()).collect();
    let area = shapes.iter().map(|s| kyper_sim::geometry::polygon_area(&s.vertices)).sum();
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
    app.world_mut().entity_mut(ship).insert(ShipInput { fire: true, ..default() });
    for _ in 0..30 {
        app.update();
    }
    let hp_now = app.world().get::<Health>(rock).map(|h| h.current);
    assert!(hp_now.is_none_or(|hp| hp < hp_before), "rock should take damage");

    // Keep firing until the rock is destroyed.
    for _ in 0..600 {
        app.update();
        if app.world().get_entity(rock).is_err() {
            break;
        }
    }
    assert!(app.world().get_entity(rock).is_err(), "rock should be destroyed");
    app.update();
    let (count, area_after) = total_asteroid_area(&mut app);
    assert!(count >= 1, "rock should leave fragments, got {count}");
    assert!(area_after <= area_before + 1e-3 && area_after > area_before * 0.5,
        "fragments should keep most of the area: {area_before} -> {area_after}");
}

#[test]
fn destroyed_ship_respawns() {
    use kyper_sim::health::Damage;
    let mut app = empty_app();
    let config = app.world().resource::<ShipConfig>().clone();
    let ship = {
        let mut commands = app.world_mut().commands();
        spawn_ship(&mut commands, &config, Vec2::ZERO)
    };
    app.world_mut().flush();
    app.update();
    app.world_mut().write_message(Damage {
        target: ship,
        amount: 1000.0,
        point: Vec2::ZERO,
        direction: Vec2::X,
        source: None,
    });
    for _ in 0..3 {
        app.update();
    }
    assert!(app.world().get::<ShipInactive>(ship).is_some(), "ship should be destroyed");
    for _ in 0..(config.respawn_ticks + 5) {
        app.update();
    }
    assert!(app.world().get::<ShipInactive>(ship).is_none(), "ship should respawn");
    assert_eq!(app.world().get::<Health>(ship).unwrap().current, config.max_health);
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
    app.world().get::<Transform>(e).unwrap().translation.truncate()
}

#[test]
fn beam_reels_in_small_rock() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 0.6);
    app.update();

    app.world_mut().entity_mut(ship).insert(ShipInput { beam: true, aim: Vec2::Y, reel: 1.0, ..default() });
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
    assert!(pos(&app, rock).distance(rock_start) > 3.0, "light rock should move a lot");
}

#[test]
fn beam_pulls_ship_to_big_rock() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 25.0), 10.0);
    app.update();
    let rock_start = pos(&app, rock);

    app.world_mut().entity_mut(ship).insert(ShipInput { beam: true, aim: Vec2::Y, reel: 1.0, ..default() });
    for _ in 0..128 {
        app.update();
    }
    assert!(pos(&app, ship).y > 5.0, "ship should be pulled towards the rock: {:?}", pos(&app, ship));
    let rock_moved = pos(&app, rock).distance(rock_start);
    assert!(rock_moved < 0.5, "heavy rock should barely move, moved {rock_moved}");
}

#[test]
fn beam_snaps_under_overload() {
    let mut app = empty_app();
    app.world_mut().resource_mut::<BeamConfig>().max_force = 10.0;
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 20.0), 8.0);
    app.update();

    // Latch, then thrust away at full power (60 N > 10 N max rope force).
    app.world_mut().entity_mut(ship).insert(ShipInput { beam: true, aim: Vec2::Y, ..default() });
    app.update();
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput { beam: true, aim: Vec2::Y, thrust: -Vec2::Y, ..default() });
    let mut states = Vec::new();
    for _ in 0..256 {
        app.update();
        let state = *app.world().get::<TractorBeam>(ship).unwrap();
        let tag = format!("{:?}", std::mem::discriminant(&state));
        if states.last().map(|(t, _): &(String, TractorBeam)| t != &tag).unwrap_or(true) {
            states.push((tag, state));
        }
    }
    assert_eq!(app.world().get::<TractorBeam>(ship), Some(&TractorBeam::Broken), "transitions: {states:?}, destroyed: {:?}", app.world().get::<ShipInactive>(ship));
}

#[test]
fn ramming_a_rock_hurts_but_touching_does_not() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    spawn_test_asteroid(&mut app, Vec2::new(0.0, 12.0), 6.0);
    app.update();

    // Fly into it slowly: no damage.
    app.world_mut().entity_mut(ship).insert(avian2d::prelude::LinearVelocity(Vec2::new(0.0, 2.0)));
    for _ in 0..256 {
        app.update();
    }
    let hp = app.world().get::<Health>(ship).unwrap().current;
    assert_eq!(hp, 100.0, "slow contact should not hurt");

    // Back off, then ram it fast.
    app.world_mut().entity_mut(ship).insert((
        avian2d::prelude::Position(Vec2::new(0.0, -10.0)),
        avian2d::prelude::LinearVelocity(Vec2::new(0.0, 25.0)),
    ));
    for _ in 0..128 {
        app.update();
    }
    let hp = app.world().get::<Health>(ship).map(|h| h.current).unwrap();
    let destroyed = app.world().get::<ShipInactive>(ship).is_some();
    assert!(destroyed || hp < 100.0, "fast impact should hurt (hp {hp})");
}

// --- Resources -------------------------------------------------------------------------

use kyper_sim::crystal::CrystalSlot;

fn set_deposit(app: &mut App, rock: Entity, slots: &[(Vec2, f32)], reserve: f32) {
    let slots = slots
        .iter()
        .map(|&(local_position, amount)| CrystalSlot { local_position, amount })
        .collect();
    app.world_mut().entity_mut(rock).insert(CrystalDeposit { slots, reserve });
}

fn loose_units(app: &mut App) -> u32 {
    let mut q = app.world_mut().query::<&CrystalPickup>();
    q.iter(app.world()).map(|p| p.units).sum()
}

#[test]
fn shot_crystal_flies_off_and_is_collected() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 10.0), 2.0);
    // One full crystal on the side facing the ship.
    set_deposit(&mut app, rock, &[(Vec2::new(0.0, -2.0), 5.0)], 0.0);
    app.update();

    app.world_mut().entity_mut(ship).insert(ShipInput { fire: true, ..default() });
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput::default());
    // The shot needs ~7 ticks to travel 8 m.
    for _ in 0..12 {
        app.update();
    }
    assert_eq!(loose_units(&mut app), 5, "the crystal should be knocked off");

    // Fly to it.
    for _ in 0..600 {
        let target = app
            .world_mut()
            .query_filtered::<&Transform, With<CrystalPickup>>()
            .iter(app.world())
            .next()
            .map(|tf| tf.translation.truncate());
        let Some(target) = target else { break };
        let to_target = target - pos(&app, ship);
        let thrust = (to_target.normalize_or_zero() * 0.4).clamp_length_max(to_target.length() * 0.2);
        app.world_mut().entity_mut(ship).insert(ShipInput { thrust, brake: to_target.length() < 3.0, ..default() });
        app.update();
    }
    assert_eq!(app.world().get::<Cargo>(ship).unwrap().units, 5);
    assert_eq!(loose_units(&mut app), 0);
}

#[test]
fn breaking_an_asteroid_spills_surface_and_inside() {
    use kyper_sim::health::Damage;
    let mut app = empty_app();
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 10.0), 2.0);
    set_deposit(&mut app, rock, &[(Vec2::new(2.0, 0.0), 5.0), (Vec2::new(-2.0, 0.0), 5.0)], 20.0);
    app.update();
    app.world_mut().write_message(Damage {
        target: rock,
        amount: 1000.0,
        point: Vec2::new(0.0, 8.0),
        direction: Vec2::Y,
        source: None,
    });
    for _ in 0..3 {
        app.update();
    }
    // 10 on the surface + 30% of the 20 inside.
    assert_eq!(loose_units(&mut app), 16);
    let mut q = app.world_mut().query::<&CrystalDeposit>();
    let kept: f32 = q.iter(app.world()).map(|d| d.reserve + d.surface_total()).sum();
    assert!((kept - 14.0).abs() < 0.5, "fragments keep the rest of the reserve, got {kept}");
}

#[test]
fn ship_death_drops_cargo() {
    use kyper_sim::health::Damage;
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    app.update();
    app.world_mut().get_mut::<Cargo>(ship).unwrap().units = 12;
    app.world_mut().write_message(Damage {
        target: ship,
        amount: 1000.0,
        point: Vec2::ZERO,
        direction: Vec2::X,
        source: None,
    });
    for _ in 0..3 {
        app.update();
    }
    assert_eq!(app.world().get::<Cargo>(ship).unwrap().units, 0);
    assert_eq!(loose_units(&mut app), 12);
}

#[test]
fn canister_extracts_and_can_be_towed_off() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = spawn_test_asteroid(&mut app, Vec2::new(0.0, 8.0), 4.0);
    set_deposit(&mut app, rock, &[], 100.0);
    app.update();

    app.world_mut().entity_mut(ship).insert(ShipInput { deploy: true, ..default() });
    app.update();
    app.world_mut().entity_mut(ship).insert(ShipInput::default());
    app.update();
    let canister = app
        .world_mut()
        .query_filtered::<Entity, With<Canister>>()
        .single(app.world())
        .expect("a canister should be deployed");

    for _ in 0..256 {
        app.update();
    }
    let filled = app.world().get::<Canister>(canister).unwrap().clone();
    assert!(matches!(filled.state, CanisterState::Extracting { .. }));
    assert!((filled.units - 2.0).abs() < 0.2, "4 s at 0.5/s, got {}", filled.units);
    let reserve = app.world().get::<CrystalDeposit>(rock).unwrap().reserve;
    assert!((reserve + filled.units - 100.0).abs() < 0.01, "extraction drains the reserve");
    let welded_at = pos(&app, canister);
    assert!(pos(&app, canister).distance(welded_at) < 0.1);

    // Beam onto the canister, reel in and pull away: the weld snaps.
    app.world_mut().entity_mut(ship).insert(ShipInput {
        beam: true,
        reel: 1.0,
        thrust: Vec2::NEG_Y,
        aim: Vec2::Y,
        ..default()
    });
    let mut released = false;
    for _ in 0..400 {
        app.update();
        if app.world().get::<Canister>(canister).unwrap().state == CanisterState::Loose {
            released = true;
            break;
        }
    }
    assert!(released, "pulling hard should break the canister free");
    assert!(app.world().get::<Canister>(canister).unwrap().units >= filled.units);
}

// --- Black holes -----------------------------------------------------------------------

fn spawn_open_hole(app: &mut App, center: Vec2) -> Entity {
    use kyper_sim::black_hole::black_hole_bundle;
    app.world_mut()
        .spawn(black_hole_bundle(center, BlackHoleState::Open { closes_tick: u64::MAX }))
        .id()
}

fn spawn_test_pickup(app: &mut App, position: Vec2, units: u32) -> Entity {
    use avian2d::prelude::Position;
    use kyper_sim::crystal::pickup_physics;
    let config = app.world().resource::<CrystalConfig>().clone();
    app.world_mut()
        .spawn((
            CrystalPickup { units },
            pickup_physics(&config),
            Position(position),
            Transform::from_translation(position.extend(0.0)),
        ))
        .id()
}

#[test]
fn black_holes_open_and_close_on_schedule() {
    use kyper_sim::black_hole::black_hole_bundle;
    let mut app = empty_app();
    {
        let mut config = app.world_mut().resource_mut::<BlackHoleConfig>();
        config.open_ticks = 10;
        config.closed_ticks = 20;
    }
    let now = app.world().resource::<SimTick>().0;
    let hole = app
        .world_mut()
        .spawn(black_hole_bundle(Vec2::ZERO, BlackHoleState::Closed { opens_tick: now + 5 }))
        .id();
    let state = |app: &App| app.world().get::<BlackHole>(hole).unwrap().state;
    for _ in 0..3 {
        app.update();
    }
    assert!(matches!(state(&app), BlackHoleState::Closed { .. }));
    for _ in 0..5 {
        app.update();
    }
    assert!(matches!(state(&app), BlackHoleState::Open { .. }));
    for _ in 0..12 {
        app.update();
    }
    assert!(matches!(state(&app), BlackHoleState::Closed { .. }));
}

#[test]
fn open_black_hole_pulls_and_swallows_loose_bodies() {
    let mut app = empty_app();
    spawn_open_hole(&mut app, Vec2::ZERO);
    let pickup = spawn_test_pickup(&mut app, Vec2::new(8.0, 0.0), 3);
    app.update();
    for _ in 0..64 {
        app.update();
    }
    let x = pos(&app, pickup).x;
    assert!(x < 7.5, "pickup should be pulled in, x = {x}");
    for _ in 0..64 * 10 {
        app.update();
        if app.world().get_entity(pickup).is_err() {
            break;
        }
    }
    assert!(app.world().get_entity(pickup).is_err(), "pickup should be swallowed");
}

#[test]
fn flying_into_open_black_hole_extracts_cargo_and_tow() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    spawn_open_hole(&mut app, Vec2::new(0.0, 12.0));
    let pickup = spawn_test_pickup(&mut app, Vec2::new(0.0, -4.0), 4);
    app.update();
    app.world_mut().get_mut::<Cargo>(ship).unwrap().units = 7;
    // Towing a crystal behind the ship.
    app.world_mut().entity_mut(ship).insert((
        TractorBeam::Attached { target: pickup, local_anchor: Vec2::ZERO, length: 4.0, tension: 0.0 },
        ShipInput { thrust: Vec2::Y, beam: true, ..default() },
    ));
    for _ in 0..64 * 5 {
        app.update();
        if app.world().get::<ShipInactive>(ship).is_some() {
            break;
        }
    }
    let inactive = app.world().get::<ShipInactive>(ship).expect("ship should extract");
    assert_eq!(inactive.reason, InactiveReason::Extracted { banked: 11 });
    assert_eq!(app.world().get::<Banked>(ship).unwrap().units, 11);
    assert_eq!(app.world().get::<Cargo>(ship).unwrap().units, 0);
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
    app.world().get::<Sight>(observer).unwrap().visible.contains(&target)
}

fn teleport(app: &mut App, entity: Entity, to: Vec2) {
    use avian2d::prelude::Position;
    app.world_mut().entity_mut(entity).insert((Position(to), Transform::from_translation(to.extend(0.0))));
    app.update();
    app.update();
}

#[test]
fn ships_hide_in_asteroid_shadows() {
    let (mut app, a, b) = visibility_scene();
    assert!(!sees(&app, a, b), "B is in the rock's shadow");
    // Lit, open space.
    teleport(&mut app, b, Vec2::new(-4.0, 0.0));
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

#[test]
fn sensors_see_through_shadow() {
    let (mut app, a, b) = visibility_scene();
    teleport(&mut app, a, Vec2::new(4.0, 6.0));
    assert!(sees(&app, a, b), "B is within sensor range");
}

#[test]
fn headlight_reveals_shadowed_ships_and_firing_exposes() {
    let (mut app, a, b) = visibility_scene();
    // A turns towards B with lights on.
    app.world_mut().entity_mut(a).insert(ShipInput { aim: Vec2::NEG_Y, lights: true, ..default() });
    for _ in 0..64 {
        app.update();
    }
    assert!(sees(&app, a, b), "A's headlight lights B");

    app.world_mut().entity_mut(a).insert(ShipInput { aim: Vec2::NEG_Y, ..default() });
    app.update();
    assert!(!sees(&app, a, b), "lights off: B is back in the dark");

    // Firing exposes B, even in the shadow (it fires away from A).
    app.world_mut().entity_mut(b).insert(ShipInput { fire: true, ..default() });
    app.update();
    app.update();
    assert!(sees(&app, a, b), "firing reveals B");
}
