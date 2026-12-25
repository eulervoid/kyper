//! Towing.

use bevy::prelude::*;
use kyper_sim::prelude::*;

use crate::common::*;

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
