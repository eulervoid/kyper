//! Rocks with gas: their puffs, finding them, and venting.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

/// The units of gas in the plumes there are.
fn plumes(app: &mut App) -> Vec<u32> {
    let mut plumes = app.world_mut().query::<(&GasPlume, &FogCloud)>();
    let plumes = plumes.iter(app.world());
    plumes
        .map(|(plume, cloud)| {
            assert_eq!(cloud.kind(), FogKind::Gas);
            plume.units
        })
        .collect()
}

/// A rock at `position` that holds 90 units of gas.
fn gas_rock(app: &mut App, position: Vec2) -> Entity {
    let rock = spawn_test_asteroid(app, position, 6.0);
    app.world_mut()
        .entity_mut(rock)
        .insert(GasPocket { units: 90 });
    rock
}

/// A gas rock lets out a small puff now and then, which is gone before the next and leaves the
/// pocket as full as it was.
#[test]
fn a_gas_rock_puffs_now_and_then() {
    let mut app = empty_app();
    let rock = gas_rock(&mut app, Vec2::new(0.0, 20.0));
    let config = app.world().resource::<GasConfig>().clone();
    let mut starts = Vec::new();
    let mut was_puffing = false;
    for tick in 0..64 * 130 {
        app.update();
        let puffs = plumes(&mut app);
        assert!(puffs.is_empty() || puffs == [config.puff_units]);
        if !puffs.is_empty() && !was_puffing {
            starts.push(tick);
        }
        was_puffing = !puffs.is_empty();
    }
    assert!(starts.len() >= 3, "{starts:?}");
    for pair in starts.windows(2) {
        let gap = (pair[1] - pair[0]) as f32 / 64.0;
        assert!((19.9..=40.1).contains(&gap), "{gap} s");
    }
    assert_eq!(
        app.world().get::<GasPocket>(rock),
        Some(&GasPocket { units: 90 })
    );
}

/// A bump too soft to chip leaves the gas in. A chip or a break lets all of it out at once, only
/// once, and it is gone within seconds; no piece holds any.
#[test]
fn a_gas_rock_that_is_cut_open_vents_all_its_gas() {
    for damage in [10.0, 10_000.0] {
        let mut app = empty_app();
        let rock = gas_rock(&mut app, Vec2::new(0.0, 20.0));
        app.update();
        hit_surface(&mut app, rock, 0.01);
        run_ticks(&mut app, 2);
        assert!(app.world().get::<GasPocket>(rock).is_some());

        hit_surface(&mut app, rock, damage);
        run_ticks(&mut app, 2);
        assert_eq!(plumes(&mut app), [90], "{damage}");
        let mut pockets = app.world_mut().query::<&GasPocket>();
        assert_eq!(pockets.iter(app.world()).count(), 0);
        assert_eq!(loose_units(&mut app), 0);
        if app.world().get_entity(rock).is_ok() {
            hit_surface(&mut app, rock, damage);
            run_ticks(&mut app, 2);
            assert_eq!(plumes(&mut app), [90]);
        }
        run_ticks(&mut app, 64 * 20);
        assert!(plumes(&mut app).is_empty());
    }
}

/// A prospector finds gas for its owner, who forgets it once it is out.
#[test]
fn a_prospector_finds_gas_until_it_is_vented() {
    let mut app = empty_app();
    let ship = spawn_test_ship(&mut app, Vec2::ZERO);
    let rock = gas_rock(&mut app, Vec2::new(0.0, 25.0));
    app.update();
    give_items(&mut app, ship, ItemKind::Prospector, 1);
    launch_item(&mut app, ship, ItemKind::Prospector, Vec2::Y);
    let finding = |app: &App| {
        let survey = app.world().get::<Survey>(ship).unwrap();
        survey.finding_in(rock).copied()
    };
    run_until(&mut app, 64 * 20, |app| finding(app).is_some());
    assert_eq!(finding(&app), Some(Finding::Gas(GasPocket { units: 90 })));
    hit_surface(&mut app, rock, 10.0);
    run_ticks(&mut app, 2);
    assert_eq!(finding(&app), None);
}

/// A ship clamped onto a rock with gas drills nothing, and learns why.
#[test]
fn a_ship_clamped_onto_a_gas_rock_learns_of_the_gas() {
    let (mut app, ship, rock) = drilling_setup(DepositKind::Brack);
    app.world_mut()
        .entity_mut(rock)
        .remove::<SubstanceDeposit>()
        .insert(GasPocket { units: 90 });
    beam_and_press_drill(&mut app, ship, Steering::default());
    run_until(&mut app, 64 * 10, |app| {
        is_clamped_without_drilling(app, ship)
    });
    run_ticks(&mut app, 64 * 3);
    assert!(is_clamped_without_drilling(&app, ship));
    assert!(
        app.world()
            .get::<Hold>(ship)
            .unwrap()
            .substances()
            .is_empty()
    );
    let survey = app.world().get::<Survey>(ship).unwrap();
    assert_eq!(
        survey.finding_in(rock),
        Some(&Finding::Gas(GasPocket { units: 90 }))
    );
    assert!(app.world().get::<GasPocket>(rock).is_some());
}
