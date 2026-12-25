//! Who plays the next local match: one local player, or two sharing the screen, and AI ships
//! filling the remaining slots.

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

/// The players on this machine and their devices.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LocalPlayers {
    /// One player, on whichever device they used last (`device_takeover`).
    One(InputDevice),
    /// Still one player, who asked for a second: the next other device used is the second
    /// player's.
    AddingSecond { first: InputDevice },
    /// Split-screen: each player keeps their own device.
    Two {
        first: InputDevice,
        second: InputDevice,
    },
}

/// One ship in the next match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RosterSlot {
    Local { device: InputDevice },
    Ai,
}

/// The ships of the next match: the local players first, then AI. Kept between matches.
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Roster {
    local_players: LocalPlayers,
    /// How many ships are to fly. The AI flies those without a local player; a second player
    /// beyond them flies along until they leave.
    chosen_ship_count: usize,
}

impl Default for Roster {
    fn default() -> Self {
        Self {
            local_players: LocalPlayers::One(InputDevice::KeyboardMouse),
            chosen_ship_count: 4,
        }
    }
}

impl Roster {
    pub fn local_players(&self) -> LocalPlayers {
        self.local_players
    }

    pub fn slots(&self) -> impl Iterator<Item = RosterSlot> {
        self.local_devices()
            .map(|device| RosterSlot::Local { device })
            .chain(std::iter::repeat_n(RosterSlot::Ai, self.ai_count()))
    }

    pub fn local_devices(&self) -> impl Iterator<Item = InputDevice> + use<> {
        let (first, second) = match self.local_players {
            LocalPlayers::One(first) | LocalPlayers::AddingSecond { first } => (first, None),
            LocalPlayers::Two { first, second } => (first, Some(second)),
        };
        std::iter::once(first).chain(second)
    }

    /// The first local player's device: the one who plays when this game joined a server.
    pub fn first_device(&self) -> InputDevice {
        match self.local_players {
            LocalPlayers::One(first)
            | LocalPlayers::AddingSecond { first }
            | LocalPlayers::Two { first, .. } => first,
        }
    }

    pub fn local_count(&self) -> usize {
        self.local_devices().count()
    }

    pub fn ai_count(&self) -> usize {
        self.chosen_ship_count.saturating_sub(self.local_count())
    }

    pub fn ship_count(&self) -> usize {
        self.local_count() + self.ai_count()
    }

    /// Adds or removes AI ships to reach `count` ships, as far as the players and
    /// [`MAX_SHIPS`] allow.
    pub fn set_ship_count(&mut self, count: usize) {
        self.chosen_ship_count = count.min(MAX_SHIPS);
    }

    /// A player who is alone goes on with `device`. With two, each keeps their own.
    pub fn take_over(&mut self, device: InputDevice) {
        if let LocalPlayers::One(current) = &mut self.local_players {
            *current = device;
        }
    }

    /// The player whose gamepad `lost` is gone goes on with `replacement`.
    pub fn replace_device(&mut self, lost: InputDevice, replacement: InputDevice) {
        match &mut self.local_players {
            LocalPlayers::One(first) | LocalPlayers::AddingSecond { first } => {
                if *first == lost {
                    *first = replacement;
                }
            }
            LocalPlayers::Two { first, second } => {
                if *first == lost {
                    *first = replacement;
                } else if *second == lost {
                    *second = replacement;
                }
            }
        }
    }

    /// The next other device used is a second player's.
    pub fn start_adding_second(&mut self) {
        if let LocalPlayers::One(first) = self.local_players {
            self.local_players = LocalPlayers::AddingSecond { first };
        }
    }

    /// Adds a second local player, unless there is one or `device` is the first player's. They
    /// take an AI ship's place; without one, the match grows by a ship.
    pub fn add_second(&mut self, device: InputDevice) {
        let first = match self.local_players {
            LocalPlayers::One(first) | LocalPlayers::AddingSecond { first } => first,
            LocalPlayers::Two { .. } => return,
        };
        if first != device {
            self.local_players = LocalPlayers::Two {
                first,
                second: device,
            };
        }
    }

    /// The first player goes on alone; the AI gets the ship it had before the second
    /// one came. While a second
    /// player is only being added, stops that.
    pub fn remove_second(&mut self) {
        match self.local_players {
            LocalPlayers::One(_) => {}
            LocalPlayers::AddingSecond { first } => self.local_players = LocalPlayers::One(first),
            LocalPlayers::Two { first, .. } => self.local_players = LocalPlayers::One(first),
        }
    }

    /// `device` is gone. A player who is alone goes on with keyboard and mouse; of two, only
    /// the other one stays.
    pub fn lose_device(&mut self, device: InputDevice) {
        match &mut self.local_players {
            LocalPlayers::One(first) | LocalPlayers::AddingSecond { first } => {
                if *first == device {
                    *first = InputDevice::KeyboardMouse;
                }
            }
            &mut LocalPlayers::Two { first, second } => {
                if first == device {
                    self.local_players = LocalPlayers::One(second);
                } else if second == device {
                    self.local_players = LocalPlayers::One(first);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEYBOARD: InputDevice = InputDevice::KeyboardMouse;
    const PAD: InputDevice = InputDevice::Gamepad(Entity::PLACEHOLDER);

    fn split_screen() -> Roster {
        let mut roster = Roster::default();
        roster.add_second(PAD);
        roster
    }

    #[test]
    fn a_second_player_replaces_an_ai_ship_and_hands_it_back() {
        let mut roster = split_screen();
        assert_eq!((roster.ship_count(), roster.ai_count()), (4, 2));
        assert_eq!(
            roster.slots().nth(1),
            Some(RosterSlot::Local { device: PAD })
        );
        roster.remove_second();
        assert_eq!(roster, Roster::default());
    }

    #[test]
    fn a_device_plays_once() {
        let mut roster = Roster::default();
        roster.start_adding_second();
        roster.add_second(KEYBOARD);
        assert_eq!(
            roster.local_players(),
            LocalPlayers::AddingSecond { first: KEYBOARD }
        );
    }

    #[test]
    fn a_second_player_joins_without_ai_to_replace_and_leaves_none() {
        let mut roster = Roster::default();
        roster.set_ship_count(1);
        roster.add_second(PAD);
        assert_eq!((roster.ship_count(), roster.ai_count()), (2, 0));
        roster.remove_second();
        assert_eq!((roster.ship_count(), roster.ai_count()), (1, 0));
    }

    #[test]
    fn only_a_player_who_is_alone_changes_device() {
        let mut roster = Roster::default();
        roster.take_over(PAD);
        assert_eq!(roster.local_players(), LocalPlayers::One(PAD));
        let mut roster = split_screen();
        roster.take_over(InputDevice::Gamepad(Entity::from_raw_u32(7).unwrap()));
        assert_eq!(roster, split_screen());
    }

    #[test]
    fn who_loses_their_gamepad_goes_on_alone_with_the_keyboard() {
        let mut roster = Roster::default();
        roster.take_over(PAD);
        roster.lose_device(PAD);
        assert_eq!(roster, Roster::default());
        let mut roster = split_screen();
        roster.lose_device(PAD);
        assert_eq!(roster, Roster::default());
    }

    #[test]
    fn ship_count_never_drops_below_the_local_players() {
        let mut roster = split_screen();
        roster.set_ship_count(0);
        assert_eq!(roster.ship_count(), 2);
        roster.set_ship_count(99);
        assert_eq!(roster.ship_count(), MAX_SHIPS);
    }
}
