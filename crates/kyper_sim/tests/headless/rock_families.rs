//! The families of rock shapes.

use bevy::prelude::*;
use kyper_sim::health::DamageKind;
use kyper_sim::prelude::*;

use crate::common::*;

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
