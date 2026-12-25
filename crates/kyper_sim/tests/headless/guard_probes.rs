//! Guard probes.

use bevy::prelude::*;
use kyper_sim::arena::{ArenaConfig, ArenaPart};
use kyper_sim::prelude::*;

use crate::common::*;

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
