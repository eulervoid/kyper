//! Light, shadow, fog and what ships see.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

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
    use kyper_sim::salvage::Loot;
    let bodies: [(&str, SpawnAt); 2] = [
        ("plain box", spawn_test_solid),
        ("wreck", |app, at| {
            spawn_test_derelict(app, DerelictKind::Wreck, at, Loot::Nothing)
        }),
    ];
    for (body, spawn) in bodies {
        let mut app = empty_app();
        // Star towards +X; the body's long side faces it.
        app.world_mut().resource_mut::<LightConfig>().star_azimuth = 0.0;
        spawn(&mut app, Vec2::new(10.0, 0.0));
        let a = spawn_test_ship(&mut app, Vec2::new(4.0, 20.0));
        let b = spawn_test_ship(&mut app, Vec2::new(5.0, 0.0));
        app.update();
        app.update();
        assert!(!sees(&app, a, b), "B is in the shadow of the {body}");
        teleport(&mut app, b, Vec2::new(4.0, -12.0));
        assert!(sees(&app, a, b), "B is lit and in line of sight ({body})");
        // B lit, on the star side; A on the far side, the body in between.
        teleport(&mut app, b, Vec2::new(18.0, 0.0));
        teleport(&mut app, a, Vec2::new(-12.0, 0.0));
        assert!(!sees(&app, a, b), "the {body} blocks the view");
    }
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

/// In open, starlit space: seen within `ship_sight_range` and not found beyond it; one that
/// flies out of it is glimpsed, then hidden.
#[test]
fn sight_ends_at_the_sight_range() {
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
    teleport(&mut app, b, Vec2::new(range * 1.2, 0.0));
    assert!(glimpsed(&app, a, b));
    teleport(&mut app, b, Vec2::new(range * 1.6, 0.0));
    assert_eq!(clarity(&app, a, b), 0.0);
}

/// A ship on the threshold doesn't flicker: once seen, it is kept a little beyond the
/// reach it is found at, and found again only within that reach.
#[test]
fn sight_holds_a_ship_on_the_threshold() {
    let (mut app, a, b) = visibility_scene();
    let config = app.world().resource::<ConcealmentConfig>().clone();
    let in_shadow = Cover {
        light: 0.0,
        fog: 0.0,
        exposed: false,
    };
    let optics = app.world().get::<Optics>(a).unwrap();
    let reach = optics.reach(config.concealment(&in_shadow, 0.0));
    let past_reach = reach * (1.0 + config.hysteresis / 2.0);
    teleport(&mut app, a, Vec2::new(4.0, reach - 1.0));
    assert!(sees(&app, a, b));
    teleport(&mut app, a, Vec2::new(4.0, past_reach));
    assert!(sees(&app, a, b), "kept just past the reach");
    let past_margin = reach * (1.0 + config.hysteresis) + 0.5;
    teleport(&mut app, a, Vec2::new(4.0, past_margin));
    assert!(!sees(&app, a, b), "lost past the margin");
    teleport(&mut app, a, Vec2::new(4.0, past_reach));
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

/// Balance (PLAN §7.3): fog in between blinds the observer: a ship it looks at through a
/// cloud is about as hidden as one in it.
#[test]
fn a_cloud_hides_the_ship_behind_it() {
    let (mut app, _) = fog_scene();
    let observer = spawn_test_ship(&mut app, Vec2::new(12.0, 0.0));
    let behind = spawn_test_ship(&mut app, Vec2::new(-12.0, 0.0));
    app.update();
    app.update();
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

/// What shines by itself, here a tractor beam without lights, is in view if any part of it is
/// within range and past the rock, however dark it is there.
#[test]
fn a_glow_shows_where_no_cross_section_hides_it() {
    use bevy::ecs::system::RunSystemOnce;
    let mut app = empty_app();
    spawn_test_asteroid(&mut app, Vec2::ZERO, 8.0);
    app.update();
    let mut shows = |from: Vec2, to: Vec2, range: f32| {
        app.world_mut()
            .run_system_once(move |surroundings: Surroundings| {
                let beam = Glow {
                    from,
                    to,
                    reach: 0.0,
                };
                surroundings.glow_shows(beam, Vec2::new(-30.0, 0.0), range)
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

/// A flame behind the rock shows by what it lights beside the rock, but not through the rock.
#[test]
fn a_glow_shows_by_what_it_lights() {
    use bevy::ecs::system::RunSystemOnce;
    let mut app = empty_app();
    spawn_test_asteroid(&mut app, Vec2::ZERO, 8.0);
    app.update();
    let mut shows = |glow: Glow| {
        app.world_mut()
            .run_system_once(move |surroundings: Surroundings| {
                surroundings.glow_shows(glow, Vec2::new(-60.0, 0.0), 100.0)
            })
            .unwrap()
    };
    // The rock's cross-section, about 5.5 m big, hides what lies within 6.6 m of the axis there.
    let close_to_the_edge = Vec2::new(12.0, 5.0);
    assert!(!shows(Glow::at(close_to_the_edge, 0.0)), "itself hidden");
    assert!(shows(Glow::at(close_to_the_edge, 8.0)));
    assert!(!shows(Glow::at(Vec2::new(12.0, 0.0), 5.0)), "too weak");
}

/// A client draws the parts of a beam its ship has in line of sight: up to where the rock hides
/// it, and from where it comes out again.
#[test]
fn a_beam_is_in_view_up_to_the_rocks_edges() {
    use bevy::ecs::system::RunSystemOnce;
    let mut app = empty_app();
    spawn_test_asteroid(&mut app, Vec2::ZERO, 8.0);
    app.update();
    let mut parts = |from: Vec2, to: Vec2, range: f32| {
        app.world_mut()
            .run_system_once(move |surroundings: Surroundings| {
                surroundings.beam_in_view(from, to, Vec2::new(-30.0, 0.0), range)
            })
            .unwrap()
    };
    let [above, below] = [40.0, -40.0].map(|y| Vec2::new(15.0, y));
    let across = parts(above, below, 100.0);
    let [first, second] = &across[..] else {
        panic!("a part on either side of the rock, not {across:?}");
    };
    assert_eq!((first.start, second.end), (0.0, 1.0));
    // The rock's cross-section is about 5.5 m big, which hides some 8.3 m to either side.
    let hidden = [first.end, second.start].map(|share| above.lerp(below, share).y);
    assert!((hidden[0] - 8.3).abs() < 0.8, "{hidden:?}");
    assert!((hidden[1] + 8.3).abs() < 0.8, "{hidden:?}");
    assert_eq!(parts(above, Vec2::new(15.0, 20.0), 100.0), [0.0..1.0]);
    assert_eq!(
        parts(Vec2::new(15.0, 3.0), Vec2::new(15.0, -3.0), 100.0),
        []
    );
    assert_eq!(parts(above, below, 20.0), [], "out of range");
    let onto_the_rock = parts(Vec2::new(-20.0, 0.0), Vec2::new(-8.0, 0.0), 100.0);
    assert_eq!(onto_the_rock, [0.0..1.0], "held onto its near side");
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
            at_tick: 0,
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
