//! Guard ships and their squads.

use bevy::prelude::*;
use kyper_sim::arena::{ArenaConfig, ArenaPart};
use kyper_sim::fitting::{Core, Engine, Jets, Spine, Stern};
use kyper_sim::prelude::*;

use crate::common::*;

fn guard_ships(app: &mut App) -> Vec<Entity> {
    app.world_mut()
        .query_filtered::<Entity, With<GuardShip>>()
        .iter(app.world())
        .collect()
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
