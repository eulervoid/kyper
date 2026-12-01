//! Who plays the next local match: up to two local players, each on their own device, and
//! AI ships filling the remaining slots.

use bevy::prelude::*;
use kyper_sim::prelude::MAX_SHIPS;

/// At most two local players (split-screen).
pub const MAX_LOCAL_PLAYERS: usize = 2;

/// The device a local player plays with. Each device drives at most one player.
#[derive(Component, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum InputDevice {
    KeyboardMouse,
    /// The gamepad's entity.
    Gamepad(Entity),
}

/// One ship in the next match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RosterSlot {
    Local { device: InputDevice },
    Ai,
}

/// The ships of the next match: players first, in the order they joined, then AI. Kept
/// between matches.
#[derive(Resource, Debug, Clone, PartialEq, Eq)]
pub struct Roster {
    slots: Vec<RosterSlot>,
}

impl Default for Roster {
    fn default() -> Self {
        Self {
            slots: vec![RosterSlot::Ai; 4],
        }
    }
}

impl Roster {
    pub fn slots(&self) -> &[RosterSlot] {
        &self.slots
    }

    pub fn local_devices(&self) -> impl Iterator<Item = InputDevice> + '_ {
        self.slots.iter().filter_map(|slot| match *slot {
            RosterSlot::Local { device } => Some(device),
            RosterSlot::Ai => None,
        })
    }

    pub fn local_count(&self) -> usize {
        self.local_devices().count()
    }

    pub fn player_count(&self) -> usize {
        self.slots.len() - self.ai_count()
    }

    pub fn ai_count(&self) -> usize {
        self.slots
            .iter()
            .filter(|slot| **slot == RosterSlot::Ai)
            .count()
    }

    pub fn contains(&self, device: InputDevice) -> bool {
        self.local_devices().any(|local| local == device)
    }

    /// Adds a local player in place of an AI ship. Returns whether the device joined.
    pub fn join(&mut self, device: InputDevice) -> bool {
        if self.contains(device) || self.local_count() >= MAX_LOCAL_PLAYERS {
            return false;
        }
        self.slots
            .insert(self.player_count(), RosterSlot::Local { device });
        // AI ships come last; without one to replace, the match grows by a ship.
        if self.ai_count() > 0 {
            self.slots.pop();
        }
        true
    }

    /// Hands the device's ship back to the AI. Returns whether the device was in.
    pub fn leave(&mut self, device: InputDevice) -> bool {
        let Some(index) = self
            .slots
            .iter()
            .position(|slot| *slot == RosterSlot::Local { device })
        else {
            return false;
        };
        self.slots.remove(index);
        self.slots.push(RosterSlot::Ai);
        true
    }

    pub fn ship_count(&self) -> usize {
        self.slots.len()
    }

    /// Adds or removes AI ships to reach `count` ships, as far as the players and
    /// [`MAX_SHIPS`] allow.
    pub fn set_ship_count(&mut self, count: usize) {
        let count = count.clamp(self.player_count().max(1), MAX_SHIPS);
        self.slots.resize(count, RosterSlot::Ai);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAD: InputDevice = InputDevice::Gamepad(Entity::PLACEHOLDER);

    #[test]
    fn joining_replaces_ai_and_keeps_the_ship_count() {
        let mut roster = Roster::default();
        assert!(roster.join(InputDevice::KeyboardMouse));
        assert!(
            !roster.join(InputDevice::KeyboardMouse),
            "a device joins once"
        );
        assert!(roster.join(PAD));
        assert_eq!(roster.ship_count(), 4);
        assert_eq!(roster.ai_count(), 2);
        assert_eq!(roster.slots()[1], RosterSlot::Local { device: PAD });
    }

    #[test]
    fn at_most_two_local_players() {
        let mut roster = Roster::default();
        roster.join(InputDevice::KeyboardMouse);
        roster.join(PAD);
        assert!(!roster.join(InputDevice::Gamepad(Entity::from_raw_u32(7).unwrap())));
    }

    #[test]
    fn locals_join_even_without_ai_to_replace() {
        let mut roster = Roster::default();
        roster.set_ship_count(1);
        roster.join(InputDevice::KeyboardMouse);
        roster.join(PAD);
        assert_eq!(roster.ship_count(), 2);
        assert_eq!(roster.ai_count(), 0);
    }

    #[test]
    fn leaving_hands_the_ship_to_the_ai() {
        let mut roster = Roster::default();
        roster.join(InputDevice::KeyboardMouse);
        roster.join(PAD);
        assert!(roster.leave(InputDevice::KeyboardMouse));
        assert_eq!(roster.slots()[0], RosterSlot::Local { device: PAD });
        assert_eq!(roster.ai_count(), 3);
    }

    #[test]
    fn ship_count_never_drops_below_the_local_players() {
        let mut roster = Roster::default();
        roster.join(InputDevice::KeyboardMouse);
        roster.join(PAD);
        roster.set_ship_count(0);
        assert_eq!(roster.ship_count(), 2);
        roster.set_ship_count(99);
        assert_eq!(roster.ship_count(), MAX_SHIPS);
    }
}
