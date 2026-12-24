//! What collides with what. Everything does, but for the canisters a depot handles
//! ([`crate::depot`]).

use avian2d::prelude::*;

#[derive(PhysicsLayer, Default)]
pub(crate) enum CollisionLayer {
    #[default]
    Other,
    Ship,
    DepotHaul,
}

impl CollisionLayer {
    pub fn ship() -> CollisionLayers {
        CollisionLayers::new(CollisionLayer::Ship, LayerMask::ALL)
    }

    /// Depots, their collectors and what those tow pass each other by, and collide with
    /// everything else: in the crowd before a depot they would ram each other to pieces.
    pub fn depot_haul() -> CollisionLayers {
        CollisionLayers::new(
            CollisionLayer::DepotHaul,
            LayerMask::ALL & !LayerMask::from(CollisionLayer::DepotHaul),
        )
    }

    /// The canisters in a depot's berths, or on their way in, collide with ships only. The
    /// depot moves them without being pushed back, so whatever they pressed against it or its
    /// rock would send both flying.
    pub fn berthed_canister() -> CollisionLayers {
        CollisionLayers::new(CollisionLayer::DepotHaul, CollisionLayer::Ship)
    }
}
