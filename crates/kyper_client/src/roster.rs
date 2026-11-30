//! Who plays the next match: up to two local players, each on their own device, the players
//! who joined this game from other machines, and AI ships filling the remaining slots.

use bevy::prelude::*;
use lightyear::prelude::PeerId;

/// At most two local players (split-screen).
pub const MAX_LOCAL_PLAYERS: usize = 2;
/// Most ships in a match, players and AI together.
pub const MAX_SHIPS: usize = 8;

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
    Local {
        device: InputDevice,
    },
    /// A player who joined this game from another machine: `client` is their link on the
    /// server, `peer` their ID.
    Remote {
        client: Entity,
        peer: PeerId,
    },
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

/// The name of the player in roster slot `index`, which their ship takes in the match.
pub fn player_name(index: usize) -> String {
    format!("P{}", index + 1)
}

impl Roster {
    pub fn slots(&self) -> &[RosterSlot] {
        &self.slots
    }

    pub fn local_devices(&self) -> impl Iterator<Item = InputDevice> + '_ {
        self.slots.iter().filter_map(|slot| match *slot {
            RosterSlot::Local { device } => Some(device),
            RosterSlot::Remote { .. } | RosterSlot::Ai => None,
        })
    }

    pub fn local_count(&self) -> usize {
        self.local_devices().count()
    }

    /// Local and remote players.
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
        self.add_player(RosterSlot::Local { device })
    }

    /// Adds a player who joined from another machine in place of an AI ship. Returns whether
    /// there was room.
    pub fn join_remote(&mut self, client: Entity, peer: PeerId) -> bool {
        self.add_player(RosterSlot::Remote { client, peer })
    }

    /// Hands the device's ship back to the AI. Returns whether the device was in.
    pub fn leave(&mut self, device: InputDevice) -> bool {
        self.remove_player(RosterSlot::Local { device })
    }

    /// Hands the ship of the remote player linked through `client` back to the AI. Returns
    /// whether they were in.
    pub fn leave_remote(&mut self, client: Entity) -> bool {
        let Some(slot) = self.slots.iter().copied().find(
            |slot| matches!(*slot, RosterSlot::Remote { client: remote, .. } if remote == client),
        ) else {
            return false;
        };
        self.remove_player(slot)
    }

    fn add_player(&mut self, slot: RosterSlot) -> bool {
        let players = self.player_count();
        if players >= MAX_SHIPS {
            return false;
        }
        self.slots.insert(players, slot);
        // AI ships come last; without one to replace, the match grows by a ship.
        if self.ai_count() > 0 {
            self.slots.pop();
        }
        true
    }

    fn remove_player(&mut self, slot: RosterSlot) -> bool {
        let Some(index) = self.slots.iter().position(|taken| *taken == slot) else {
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
    fn remote_players_join_in_turn_and_leave_to_the_ai() {
        let mut roster = Roster::default();
        let client = Entity::from_raw_u32(9).unwrap();
        roster.join(InputDevice::KeyboardMouse);
        assert!(roster.join_remote(client, PeerId::Entity(9)));
        roster.join(PAD);
        assert_eq!(
            roster.slots()[1],
            RosterSlot::Remote {
                client,
                peer: PeerId::Entity(9)
            }
        );
        assert_eq!(roster.slots()[2], RosterSlot::Local { device: PAD });
        assert_eq!((roster.ship_count(), roster.ai_count()), (4, 1));
        assert!(roster.leave_remote(client));
        assert!(!roster.leave_remote(client));
        assert_eq!(roster.player_count(), 2);
        assert_eq!(roster.ship_count(), 4);
    }

    #[test]
    fn no_more_players_than_ships() {
        let mut roster = Roster::default();
        for number in 0..MAX_SHIPS as u32 {
            let client = Entity::from_raw_u32(number + 1).unwrap();
            assert!(roster.join_remote(client, PeerId::Entity(number.into())));
        }
        assert!(!roster.join(InputDevice::KeyboardMouse));
        assert_eq!(roster.ship_count(), MAX_SHIPS);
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
