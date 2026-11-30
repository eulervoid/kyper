use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::SimSet;
use crate::item::ItemKind;

/// Per-tick control state of a ship. Written by the local device, an AI, or (later)
/// the network; read by the simulation. Everything is in world space.
///
/// Buttons are stored as "held" state; systems that need edges compare against
/// [`PreviousShipInput`], so this works the same when inputs arrive over the network.
#[derive(Component, Reflect, Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct ShipInput {
    /// Desired thrust direction and strength, length `<= 1`.
    pub thrust: Vec2,
    /// Desired facing direction. `Vec2::ZERO` means "keep current heading".
    pub aim: Vec2,
    pub fire: bool,
    pub beam: bool,
    /// Reel the tractor beam: `+1` in, `-1` out.
    pub reel: f32,
    pub brake: bool,
    pub deploy: bool,
    /// Move crystals between the hold and the canister the beam holds, while held.
    pub canister: CanisterTransfer,
    /// Ship lights on. Lights let you see into shadows but make you visible.
    pub lights: bool,
    /// Hold to call the evac transport.
    pub beacon: bool,
    /// Press to use an item from the inventory.
    pub use_item: Option<ItemKind>,
    /// Press to ping the radar.
    pub ping: bool,
}

/// Which way crystals move between a ship's hold and the canister its beam holds.
#[derive(Reflect, Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum CanisterTransfer {
    #[default]
    None,
    /// From the hold into the canister.
    Fill,
    /// From the canister into the hold.
    Empty,
}

/// Inputs contain no entities (needed by the netcode input plugin).
impl MapEntities for ShipInput {
    fn map_entities<M: EntityMapper>(&mut self, _mapper: &mut M) {}
}

/// Input from the previous tick, for edge detection (`just pressed`).
#[derive(Component, Reflect, Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
pub struct PreviousShipInput(pub ShipInput);

impl ShipInput {
    /// Clamp values into their valid ranges. Never trust input from a device or client.
    pub fn sanitized(mut self) -> Self {
        let finite = |v: Vec2| if v.is_finite() { v } else { Vec2::ZERO };
        self.thrust = finite(self.thrust).clamp_length_max(1.0);
        self.aim = finite(self.aim).normalize_or_zero();
        self.reel = if self.reel.is_finite() {
            self.reel.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        self
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<ShipInput>()
        .register_type::<PreviousShipInput>()
        .add_systems(FixedUpdate, sanitize_inputs.in_set(SimSet::Input))
        .add_systems(FixedLast, store_previous_inputs);
}

pub(crate) fn sanitize_inputs(mut inputs: Query<&mut ShipInput>) {
    for mut input in &mut inputs {
        let clean = input.sanitized();
        // Avoid triggering change detection when nothing changed.
        input.set_if_neq(clean);
    }
}

fn store_previous_inputs(mut q: Query<(&ShipInput, &mut PreviousShipInput)>) {
    for (input, mut prev) in &mut q {
        prev.0 = *input;
    }
}
