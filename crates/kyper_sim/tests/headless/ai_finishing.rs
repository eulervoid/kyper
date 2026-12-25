//! How AI pilots finish a rival.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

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
