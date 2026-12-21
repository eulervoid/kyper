//! The Guards' shared picture (PLAN §9.4): unlike every other observer, they pool what
//! they find. Authoritative only and never replicated, like noise.

use bevy::prelude::*;

/// A ship some Guard found, at its last known place.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct GuardContact {
    pub ship: Entity,
    pub position: Vec2,
    pub velocity: Vec2,
    /// When it was there.
    pub tick: u64,
    pub source: IntelSource,
}

/// How the Guards came to know of a ship. Scouts (later) report here too.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntelSource {
    /// A GuardShip saw it.
    Sighted { by: Entity },
    /// A GuardProbe's scan found it.
    Probed { by: Entity },
    /// A scout saw it and finished signalling, or shadows it.
    Scouted { by: Entity },
    /// A GuardShip heard a noise it made, where it made it.
    Heard { by: Entity },
}

/// Every ship the Guards know of, at most one contact per ship, the newest. Forgotten after
/// [`GuardConfig::intel_memory_ticks`](super::GuardConfig), or once the ship is out.
#[derive(Resource, Reflect, Debug, Default, Clone)]
#[reflect(Resource)]
pub struct GuardIntel {
    contacts: Vec<GuardContact>,
}

impl GuardIntel {
    pub fn contacts(&self) -> &[GuardContact] {
        &self.contacts
    }

    pub fn contact(&self, ship: Entity) -> Option<&GuardContact> {
        self.contacts.iter().find(|contact| contact.ship == ship)
    }

    /// Records `report` unless a newer one of the ship is known; a sighting or a probe's
    /// find wins over a noise of the same tick.
    pub fn report(&mut self, report: GuardContact) {
        match self
            .contacts
            .iter_mut()
            .find(|contact| contact.ship == report.ship)
        {
            Some(known) => {
                let sighted = |contact: &GuardContact| match contact.source {
                    IntelSource::Sighted { .. }
                    | IntelSource::Probed { .. }
                    | IntelSource::Scouted { .. } => 1,
                    IntelSource::Heard { .. } => 0,
                };
                if (report.tick, sighted(&report)) >= (known.tick, sighted(known)) {
                    *known = report;
                }
            }
            None => self.contacts.push(report),
        }
    }

    /// The most recent contact (ties: the first reported).
    pub fn freshest(&self) -> Option<&GuardContact> {
        self.contacts.iter().reduce(|best, contact| {
            if contact.tick > best.tick {
                contact
            } else {
                best
            }
        })
    }

    /// Forgets contacts older than `memory_ticks` and those `keep` rejects.
    pub fn forget(&mut self, tick: u64, memory_ticks: u64, keep: impl Fn(Entity) -> bool) {
        self.contacts.retain(|contact| {
            tick.saturating_sub(contact.tick) <= memory_ticks && keep(contact.ship)
        });
    }

    pub fn clear(&mut self) {
        self.contacts.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contact(ship: Entity, tick: u64, source: IntelSource) -> GuardContact {
        GuardContact {
            ship,
            position: Vec2::splat(tick as f32),
            velocity: Vec2::ZERO,
            tick,
            source,
        }
    }

    #[test]
    fn keeps_the_newest_contact_per_ship() {
        let (ship, other, guard) = (
            Entity::from_raw_u32(1).unwrap(),
            Entity::from_raw_u32(2).unwrap(),
            Entity::from_raw_u32(3).unwrap(),
        );
        let mut intel = GuardIntel::default();
        intel.report(contact(ship, 10, IntelSource::Heard { by: guard }));
        intel.report(contact(ship, 10, IntelSource::Sighted { by: guard }));
        intel.report(contact(ship, 9, IntelSource::Sighted { by: guard }));
        intel.report(contact(other, 5, IntelSource::Sighted { by: guard }));
        assert_eq!(intel.contacts().len(), 2);
        let known = intel.contact(ship).unwrap();
        assert_eq!(known.tick, 10);
        assert_eq!(known.source, IntelSource::Sighted { by: guard });
        assert_eq!(intel.freshest().unwrap().ship, ship);
        intel.forget(20, 10, |_| true);
        assert_eq!(intel.contacts().len(), 1);
        intel.forget(20, 10, |e| e != ship);
        assert!(intel.freshest().is_none());
    }
}
