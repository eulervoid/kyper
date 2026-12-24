use std::f32::consts::TAU;

use bevy::{ecs::entity::MapEntities, prelude::*};
use serde::{Deserialize, Serialize};

use crate::SimSet;
use crate::hold::Thing;
use crate::item::ItemKind;
use crate::salvage::HatchPart;
use crate::substance::SubstanceKind;
use crate::weapon::WeaponKind;

/// Per-tick control state of a ship. Written by the local device, an AI, or (later)
/// the network; read by the simulation. Everything is in world space, except a
/// [`Steering::Relative`] thrust.
///
/// Buttons are stored as "held" state; systems that need edges compare against
/// [`PreviousShipInput`], so this works the same when inputs arrive over the network.
///
/// Serialized compactly ([`WireShipInput`]): inputs are sent every tick, and the server
/// forwards each ship's to every client that sees it. [`ShipInput::sanitized`] rounds to
/// the same steps, so every side simulates exactly what the network carries.
#[derive(Component, Reflect, Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
#[serde(into = "WireShipInput", from = "WireShipInput")]
pub struct ShipInput {
    /// Thrust and turning.
    pub steering: Steering,
    /// Desired facing direction. `Vec2::ZERO` means "keep current heading".
    pub aim: Vec2,
    pub fire: bool,
    pub beam: bool,
    /// Reel the tractor beam: `+1` in, `-1` out.
    pub reel: f32,
    pub brake: bool,
    /// A press attaches the ship to what its beam holds: it clamps onto a rock and drills it
    /// (`crate::clamp`), or docks with its transport (`crate::docking`). Held, it packs up a
    /// machine (`crate::machine`).
    pub attach: bool,
    /// A press lets go of the rock or transport the ship is attached to, or on its way to.
    pub let_go: bool,
    /// Ship lights on. Lights let you see into shadows but make you visible.
    pub lights: bool,
    /// Hold to call the evac transport.
    pub beacon: bool,
    /// Press to use an item from the hold.
    pub use_item: Option<ItemKind>,
    /// Take, drop, equip or move something (`docs/PLAN.md` §6.9, [`crate::inventory`]).
    pub inventory: Option<InventoryAction>,
}

/// How the pilot steers the hull (`docs/PLAN.md` §11.6).
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Steering {
    /// Twin-stick: `thrust` in world space, length `<= 1`, at full force in every
    /// direction; the hull turns towards it.
    Absolute { thrust: Vec2 },
    /// Rotate-and-thrust: `thrust` in the hull's frame (`+Y` forward, `+X` right), length
    /// `<= 1`, weaker backwards and sideways; `turn` in `-1..=1` (counter-clockwise
    /// positive) sets the turn rate.
    Relative { thrust: Vec2, turn: f32 },
    /// Point-and-burn: `thrust` in world space, length `<= 1`, but pushed by the hull's
    /// engines: each pushes by how far the thrust lines up with it, so the ship burns
    /// forwards once it faces the thrust, and weaker backwards and sideways meanwhile (as
    /// [`Steering::Relative`]). `heading` says whether the hull turns towards the thrust.
    Point { thrust: Vec2, heading: PointHeading },
}

/// Whether a [`Steering::Point`] hull turns towards the thrust.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PointHeading {
    /// The hull turns towards the thrust, as with [`Steering::Absolute`].
    FollowThrust,
    /// The hull keeps its heading: the thrust only translates, on the retros and side jets
    /// (and the main engine, for thrust ahead).
    Hold,
}

impl Default for Steering {
    fn default() -> Self {
        Steering::Absolute { thrust: Vec2::ZERO }
    }
}

impl Steering {
    /// How hard the pilot thrusts, `0..=1`, whichever way.
    pub fn thrust_strength(&self) -> f32 {
        match *self {
            Steering::Absolute { thrust }
            | Steering::Relative { thrust, .. }
            | Steering::Point { thrust, .. } => thrust.length(),
        }
    }

    fn sanitized(self) -> Self {
        let thrust = |thrust: Vec2| {
            if thrust.is_finite() {
                thrust.clamp_length_max(1.0)
            } else {
                Vec2::ZERO
            }
        };
        match self {
            Steering::Absolute { thrust: raw } => Steering::Absolute {
                thrust: thrust(raw),
            },
            Steering::Relative { thrust: raw, turn } => Steering::Relative {
                thrust: thrust(raw),
                turn: if turn.is_finite() {
                    turn.clamp(-1.0, 1.0)
                } else {
                    0.0
                },
            },
            Steering::Point {
                thrust: raw,
                heading,
            } => Steering::Point {
                thrust: thrust(raw),
                heading,
            },
        }
    }
}

/// Something a ship does with its hold (`docs/PLAN.md` §6.9). It names what it acts on, a
/// pickup, a derelict or a canister, by its entity, which the netcode maps between server
/// and client like any other. Most act once, on the tick they are pressed (see
/// [`ShipInput::pressed_inventory`]); moving substances to or from a canister goes on while
/// held.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum InventoryAction {
    /// Take the loose item, weapon or module pickup that the ship's beam holds into the hold, if
    /// it fits.
    Take(Entity),
    /// Take `part` of what the open hatch `spot` of the derelict the beam holds keeps, as much
    /// as fits.
    TakeFromHatch {
        derelict: Entity,
        spot: usize,
        part: HatchPart,
    },
    /// Throw up to `count` of `thing` out of the back: substances in as many canisters as they
    /// fill, anything else as a pickup each.
    Drop { thing: Thing, count: u32 },
    /// Fit the spare weapon `kind` from the hold; the fitted one goes into the hold.
    Equip(WeaponKind),
    /// While held: move substances of `kind` from the hold into the canister.
    FillCanister {
        canister: CarriedCanister,
        kind: SubstanceKind,
    },
    /// While held: move substances of `kind` from the canister into the hold.
    EmptyCanister {
        canister: CarriedCanister,
        kind: SubstanceKind,
    },
    /// Release the canister on mount `mount` (`ShipStats::canister_mounts`) out of the back.
    DropCanister { mount: usize },
}

/// A canister a ship fills or empties: the one its beam holds, or one on its hull. A synthesizer
/// on the beam counts as one, for its store.
#[derive(Reflect, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum CarriedCanister {
    Towed(Entity),
    /// On this mount (`ShipStats::canister_mounts`).
    Mounted(usize),
}

impl MapEntities for InventoryAction {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        match self {
            InventoryAction::Take(entity)
            | InventoryAction::TakeFromHatch {
                derelict: entity, ..
            }
            | InventoryAction::FillCanister {
                canister: CarriedCanister::Towed(entity),
                ..
            }
            | InventoryAction::EmptyCanister {
                canister: CarriedCanister::Towed(entity),
                ..
            } => *entity = mapper.get_mapped(*entity),
            InventoryAction::FillCanister {
                canister: CarriedCanister::Mounted(_),
                ..
            }
            | InventoryAction::EmptyCanister {
                canister: CarriedCanister::Mounted(_),
                ..
            }
            | InventoryAction::Drop { .. }
            | InventoryAction::DropCanister { .. }
            | InventoryAction::Equip(_) => {}
        }
    }
}

impl MapEntities for ShipInput {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        if let Some(action) = &mut self.inventory {
            action.map_entities(mapper);
        }
    }
}

/// Input from the previous tick, for edge detection (`just pressed`).
#[derive(Component, Reflect, Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[reflect(Component)]
#[component(map_entities)]
pub struct PreviousShipInput(pub ShipInput);

impl MapEntities for PreviousShipInput {
    fn map_entities<M: EntityMapper>(&mut self, mapper: &mut M) {
        self.0.map_entities(mapper);
    }
}

impl ShipInput {
    /// Clamp values into their valid ranges and round them to the steps the network carries.
    /// Never trust input from a device or client.
    pub fn sanitized(mut self) -> Self {
        let finite = |v: Vec2| if v.is_finite() { v } else { Vec2::ZERO };
        self.steering = self.steering.sanitized();
        self.aim = finite(self.aim).normalize_or_zero();
        self.reel = if self.reel.is_finite() {
            self.reel.clamp(-1.0, 1.0)
        } else {
            0.0
        };
        WireShipInput::encode(self).into()
    }

    /// The inventory action newly pressed this tick: one that differs from the last tick's.
    pub fn pressed_inventory(&self, previous: &PreviousShipInput) -> Option<InventoryAction> {
        self.inventory
            .filter(|action| previous.0.inventory != Some(*action))
    }
}

/// Steps per unit of the analog values (thrust, turn, reel) on the wire: one signed byte each.
const ANALOG_STEPS: f32 = 127.0;
/// Steps per turn of the aim on the wire: two bytes.
const AIM_STEPS: f32 = 65536.0;

/// How [`ShipInput`] goes over the network: analog values in steps, the aim as an angle,
/// the buttons as bits. About 10 bytes (12 at most, and an inventory action) instead of 32.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
struct WireShipInput {
    steering: WireSteering,
    /// `None` keeps the current heading.
    aim: Option<u16>,
    reel: i8,
    buttons: u8,
    use_item: Option<ItemKind>,
    inventory: Option<InventoryAction>,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
enum WireSteering {
    Absolute {
        thrust: [i8; 2],
    },
    Relative {
        thrust: [i8; 2],
        turn: i8,
    },
    Point {
        thrust: [i8; 2],
        heading: PointHeading,
    },
}

/// The order of the buttons in [`WireShipInput::buttons`].
const FIRE: u8 = 1;
const BEAM: u8 = 1 << 1;
const BRAKE: u8 = 1 << 2;
const ATTACH: u8 = 1 << 3;
const LIGHTS: u8 = 1 << 4;
const BEACON: u8 = 1 << 5;
const LET_GO: u8 = 1 << 6;

impl WireShipInput {
    /// Rounds an input that is already in range (sanitized but for the rounding).
    fn encode(input: ShipInput) -> Self {
        let steering = match input.steering {
            Steering::Absolute { thrust } => WireSteering::Absolute {
                thrust: encode_thrust(thrust),
            },
            Steering::Relative { thrust, turn } => WireSteering::Relative {
                thrust: encode_thrust(thrust),
                turn: steps(turn),
            },
            Steering::Point { thrust, heading } => WireSteering::Point {
                thrust: encode_thrust(thrust),
                heading,
            },
        };
        let aim = (input.aim != Vec2::ZERO).then(|| {
            let turns = input.aim.to_angle().rem_euclid(TAU) / TAU;
            ((turns * AIM_STEPS).round() as u32 % AIM_STEPS as u32) as u16
        });
        let button = |held: bool, bit: u8| if held { bit } else { 0 };
        Self {
            steering,
            aim,
            reel: steps(input.reel),
            buttons: button(input.fire, FIRE)
                | button(input.beam, BEAM)
                | button(input.brake, BRAKE)
                | button(input.attach, ATTACH)
                | button(input.let_go, LET_GO)
                | button(input.lights, LIGHTS)
                | button(input.beacon, BEACON),
            use_item: input.use_item,
            inventory: input.inventory,
        }
    }
}

fn steps(value: f32) -> i8 {
    (value * ANALOG_STEPS).round() as i8
}

/// A thrust of length `<= 1` in steps, still no longer than 1.
fn encode_thrust(thrust: Vec2) -> [i8; 2] {
    let mut thrust = [steps(thrust.x), steps(thrust.y)];
    // Rounding may push the length past 1: shorten the longer axis until it isn't.
    while analog(thrust[0]).hypot(analog(thrust[1])) > 1.0 {
        let longer = if thrust[0].abs() >= thrust[1].abs() {
            0
        } else {
            1
        };
        thrust[longer] -= thrust[longer].signum();
    }
    thrust
}

fn analog(steps: i8) -> f32 {
    steps as f32 / ANALOG_STEPS
}

fn decode_thrust(thrust: [i8; 2]) -> Vec2 {
    Vec2::new(analog(thrust[0]), analog(thrust[1]))
}

impl From<ShipInput> for WireShipInput {
    fn from(input: ShipInput) -> Self {
        Self::encode(input.sanitized())
    }
}

impl From<WireShipInput> for ShipInput {
    fn from(wire: WireShipInput) -> Self {
        let held = |bit: u8| wire.buttons & bit != 0;
        Self {
            steering: match wire.steering {
                WireSteering::Absolute { thrust } => Steering::Absolute {
                    thrust: decode_thrust(thrust),
                },
                WireSteering::Relative { thrust, turn } => Steering::Relative {
                    thrust: decode_thrust(thrust),
                    turn: analog(turn),
                },
                WireSteering::Point { thrust, heading } => Steering::Point {
                    thrust: decode_thrust(thrust),
                    heading,
                },
            },
            aim: wire.aim.map_or(Vec2::ZERO, |steps| {
                Vec2::from_angle(steps as f32 / AIM_STEPS * TAU)
            }),
            fire: held(FIRE),
            beam: held(BEAM),
            reel: analog(wire.reel),
            brake: held(BRAKE),
            attach: held(ATTACH),
            let_go: held(LET_GO),
            lights: held(LIGHTS),
            beacon: held(BEACON),
            use_item: wire.use_item,
            inventory: wire.inventory,
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs() -> impl Iterator<Item = ShipInput> {
        (0..2000).map(|i| {
            let f = i as f32;
            let thrust =
                Vec2::new((f * 0.37).sin(), (f * 0.91).cos()) * (1.0 + (f * 0.13).sin() * 0.3);
            ShipInput {
                steering: match i % 4 {
                    0 => Steering::Absolute { thrust },
                    1 => Steering::Point {
                        thrust,
                        heading: PointHeading::FollowThrust,
                    },
                    2 => Steering::Point {
                        thrust,
                        heading: PointHeading::Hold,
                    },
                    _ => Steering::Relative {
                        thrust,
                        turn: (f * 0.53).sin() * 1.2,
                    },
                },
                aim: if i % 7 == 0 {
                    Vec2::ZERO
                } else {
                    Vec2::new((f * 1.3).cos(), (f * 0.7).sin()) * 3.0
                },
                fire: i % 2 == 0,
                beam: i % 3 == 0,
                reel: (f * 0.21).sin() * 1.2,
                brake: i % 5 == 0,
                attach: i % 11 == 0,
                let_go: i % 13 == 0,
                lights: i % 13 == 0,
                beacon: i % 17 == 0,
                use_item: None,
                inventory: None,
            }
        })
    }

    /// The sim runs `sanitized` every tick on whatever arrived: it must not move a value
    /// that already went through it, or own and remote predictions would part.
    #[test]
    fn sanitized_is_idempotent() {
        for input in inputs() {
            let once = input.sanitized();
            assert_eq!(once.sanitized(), once, "{input:?}");
            assert!(once.steering.thrust_strength() <= 1.0);
        }
    }

    /// What arrives over the network is exactly what the sender simulates.
    #[test]
    fn the_wire_carries_the_sanitized_input() {
        for input in inputs() {
            let bytes = postcard::to_allocvec(&input).unwrap();
            assert!(bytes.len() <= 12, "{} bytes", bytes.len());
            let received: ShipInput = postcard::from_bytes(&bytes).unwrap();
            assert_eq!(received, input.sanitized(), "{input:?}");
        }
    }

    /// An inventory action names entities; they arrive as sent.
    #[test]
    fn the_wire_carries_inventory_actions() {
        let entity = Entity::from_raw_u32(4711).unwrap();
        for action in [
            InventoryAction::Take(entity),
            InventoryAction::TakeFromHatch {
                derelict: entity,
                spot: 3,
                part: HatchPart::Loot,
            },
            InventoryAction::Drop {
                thing: Thing::Weapon(WeaponKind::ChargeCannon),
                count: 1,
            },
            InventoryAction::Drop {
                thing: Thing::Substance(SubstanceKind::Halcene),
                count: 150,
            },
            InventoryAction::Equip(WeaponKind::MiningLaser),
            InventoryAction::FillCanister {
                canister: CarriedCanister::Towed(entity),
                kind: SubstanceKind::Morvane,
            },
            InventoryAction::EmptyCanister {
                canister: CarriedCanister::Mounted(1),
                kind: SubstanceKind::Brack,
            },
            InventoryAction::DropCanister { mount: 5 },
        ] {
            let input = ShipInput {
                inventory: Some(action),
                ..default()
            };
            let bytes = postcard::to_allocvec(&input).unwrap();
            assert!(bytes.len() <= 24, "{} bytes", bytes.len());
            let received: ShipInput = postcard::from_bytes(&bytes).unwrap();
            assert_eq!(received.inventory, Some(action));
        }
    }
}
