//! What collides with what. Everything does, but for the canisters that depots and
//! synthesizers handle ([`crate::mooring`]), and ships' collector drones.

use avian2d::prelude::*;

#[derive(PhysicsLayer, Default)]
pub(crate) enum CollisionLayer {
    #[default]
    Other,
    Ship,
    Haul,
    Pickup,
}

impl CollisionLayer {
    pub fn ship() -> CollisionLayers {
        CollisionLayers::new(CollisionLayer::Ship, LayerMask::ALL)
    }

    /// Machines with moorings, their collectors and what those tow pass each other by, and
    /// collide with everything else: in the crowd before a depot they would ram each other to pieces.
    pub fn haul() -> CollisionLayers {
        CollisionLayers::new(
            CollisionLayer::Haul,
            LayerMask::ALL & !LayerMask::from(CollisionLayer::Haul),
        )
    }

    pub fn pickup() -> CollisionLayers {
        CollisionLayers::new(CollisionLayer::Pickup, LayerMask::ALL)
    }

    /// A ship's collector drone passes ships by, as it flies close about its own, which would ram
    /// it at every turn, and pickups, as it would shove a heap of them along instead of picking
    /// one out.
    pub fn ship_collector() -> CollisionLayers {
        CollisionLayers::new(
            CollisionLayer::Other,
            LayerMask::ALL & !LayerMask::from([CollisionLayer::Ship, CollisionLayer::Pickup]),
        )
    }

    /// The canisters in a machine's berths, or on their way in, collide with ships only. The
    /// machine moves them without being pushed back, so whatever they pressed against it or its
    /// rock would send both flying.
    pub fn berthed_canister() -> CollisionLayers {
        CollisionLayers::new(CollisionLayer::Haul, CollisionLayer::Ship)
    }
}
