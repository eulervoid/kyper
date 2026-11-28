//! Headless game simulation shared by the client and (later) the server.
//!
//! Rules (see `docs/PLAN.md` §2.2):
//! - All gameplay runs in `FixedUpdate`; nothing here knows about rendering or devices.
//! - Ships are driven only through the [`input::ShipInput`] component.
//! - Randomness comes from [`rng::SimRng`].

use avian2d::prelude::*;
use bevy::prelude::*;

pub mod arena;
pub mod asteroid;
pub mod geometry;
pub mod input;
pub mod rng;
pub mod ship;

pub mod prelude {
    pub use crate::SimPlugin;
    pub use crate::SimSet;
    pub use crate::asteroid::{Asteroid, AsteroidShape};
    pub use crate::input::ShipInput;
    pub use crate::rng::SimRng;
    pub use crate::ship::{Ship, ShipConfig, spawn_ship};
}

/// Simulation tick rate.
pub const TICK_HZ: f64 = 64.0;

/// Ordering of gameplay systems inside `FixedUpdate`. Physics itself runs afterwards in
/// `FixedPostUpdate` (Avian's default).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum SimSet {
    /// Validate and prepare per-tick inputs.
    Input,
    /// Turn inputs into forces (flight, beam, ...).
    Control,
    /// Everything else (damage, resources, spawning, ...).
    Gameplay,
}

pub struct SimPlugin {
    /// Match seed. Everything procedural derives from it.
    pub seed: u64,
}

impl Default for SimPlugin {
    fn default() -> Self {
        Self { seed: 0x6b79_7065_72 }
    }
}

impl Plugin for SimPlugin {
    fn build(&self, app: &mut App) {
        app.add_plugins(
            PhysicsPlugins::default().set(PhysicsInterpolationPlugin::interpolate_all()),
        )
        .insert_resource(Gravity(Vec2::ZERO))
        .insert_resource(Time::<Fixed>::from_hz(TICK_HZ))
        .insert_resource(rng::SimRng::from_seed(self.seed))
        .configure_sets(
            FixedUpdate,
            (SimSet::Input, SimSet::Control, SimSet::Gameplay).chain(),
        )
        .add_plugins((input::plugin, ship::plugin, asteroid::plugin, arena::plugin));
    }
}
