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
pub mod beam;
pub mod geometry;
pub mod health;
pub mod input;
pub mod rng;
pub mod ship;
pub mod weapon;

pub mod prelude {
    pub use crate::SimPlugin;
    pub use crate::SimSet;
    pub use crate::SimTick;
    pub use crate::asteroid::{Asteroid, AsteroidShape};
    pub use crate::beam::{BeamConfig, TractorBeam};
    pub use crate::health::Health;
    pub use crate::weapon::{Projectile, WeaponConfig};
    pub use crate::input::ShipInput;
    pub use crate::rng::SimRng;
    pub use crate::ship::{Ship, ShipConfig, ShipDestroyed, spawn_ship};
}

/// Simulation tick rate.
pub const TICK_HZ: f64 = 64.0;

/// Ordering of gameplay systems inside `FixedUpdate`. Physics itself runs afterwards in
/// `FixedPostUpdate` (Avian's default).
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub enum SimSet {
    /// Validate and prepare per-tick inputs.
    Input,
    /// Turn inputs into forces and actions (flight, firing, beam, ...).
    Control,
    /// Move projectiles and detect their hits.
    Projectiles,
    /// Apply damage, emit `Destroyed`.
    Damage,
    /// React to destruction (splitting, ship death, respawn).
    Destruction,
    /// Everything else (arena, resources, ...).
    Gameplay,
}

/// Simulation tick counter. Timers are expressed in ticks, not seconds, so they line up
/// exactly between server and clients.
#[derive(Resource, Reflect, Debug, Default, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
#[reflect(Resource)]
pub struct SimTick(pub u64);

pub struct SimPlugin {
    /// Match seed. Everything procedural derives from it.
    pub seed: u64,
    /// Networked mode: the netcode layer owns Position<->Transform syncing, visual
    /// interpolation and the tick counter ([`SimTick`] must then be driven externally).
    pub networked: bool,
    /// Authoritative instance (single player or server): spawns the world and makes
    /// decisions clients must not predict (e.g. respawn locations). False on network clients.
    pub spawn_world: bool,
}

impl Default for SimPlugin {
    fn default() -> Self {
        Self {
            seed: 0x6b79_7065_72,
            networked: false,
            spawn_world: true,
        }
    }
}

/// Copy of the [`SimPlugin`] options, readable by systems.
#[derive(Resource, Debug, Clone, Copy)]
pub struct SimMode {
    pub networked: bool,
    pub spawn_world: bool,
}

impl Plugin for SimPlugin {
    fn build(&self, app: &mut App) {
        if self.networked {
            app.add_plugins(
                PhysicsPlugins::default()
                    .build()
                    .disable::<PhysicsTransformPlugin>()
                    .disable::<PhysicsInterpolationPlugin>(),
            );
        } else {
            app.add_plugins(
                PhysicsPlugins::default().set(PhysicsInterpolationPlugin::interpolate_all()),
            )
            .add_systems(FixedFirst, |mut tick: ResMut<SimTick>| tick.0 += 1);
        }
        app.insert_resource(SimMode {
            networked: self.networked,
            spawn_world: self.spawn_world,
        })
        .insert_resource(Gravity(Vec2::ZERO))
        .insert_resource(Time::<Fixed>::from_hz(TICK_HZ))
        .insert_resource(rng::SimRng::from_seed(self.seed))
        .configure_sets(
            FixedUpdate,
            (
                SimSet::Input,
                SimSet::Control,
                SimSet::Projectiles,
                SimSet::Damage,
                SimSet::Destruction,
                SimSet::Gameplay,
            )
                .chain(),
        )
        .init_resource::<SimTick>()
        .register_type::<SimTick>()
        .add_plugins((
            input::plugin,
            health::plugin,
            ship::plugin,
            weapon::plugin,
            beam::plugin,
            asteroid::plugin,
            arena::plugin,
        ));
    }
}
