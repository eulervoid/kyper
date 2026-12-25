//! AI pilots: fighting, hiding, raiding, mining and getting out.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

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
        let mut app = match_app(MatchSettings {
            ai_count: 4,
            seed: Some(seed),
            ..default()
        });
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
