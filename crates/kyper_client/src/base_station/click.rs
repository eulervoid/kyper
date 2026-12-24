//! Mouse clicks for the tests of the menus.

use std::time::Duration;

use bevy::camera::NormalizedRenderTarget;
use bevy::picking::backend::HitData;
use bevy::picking::pointer::{Location, PointerButton, PointerId};
use bevy::prelude::*;

/// Presses, clicks and releases the mouse on `target`, in the order a real click does.
pub(crate) fn click(app: &mut App, target: Entity) {
    let location = Location {
        target: NormalizedRenderTarget::None {
            width: 1,
            height: 1,
        },
        position: Vec2::ZERO,
    };
    let pointer = Pointer::new(PointerId::Mouse, location);
    let hit = HitData::new(Entity::PLACEHOLDER, 0.0, None, None);
    let world = app.world_mut();
    world.trigger(PointerPress {
        entity: target,
        pointer: pointer.clone(),
        button: PointerButton::Primary,
        hit: hit.clone(),
        count: 1,
    });
    world.flush();
    world.trigger(PointerClick {
        entity: target,
        pointer: pointer.clone(),
        button: PointerButton::Primary,
        hit: hit.clone(),
        duration: Duration::ZERO,
        count: 1,
    });
    world.trigger(PointerRelease {
        entity: target,
        pointer,
        button: PointerButton::Primary,
        hit,
    });
    world.flush();
}
