//! What a ship's prospectors ([`crate::probe`]) found out (`docs/PLAN.md` §3.4, §6.2): the
//! rocks with substances among those they scanned, [`HiddenVein`]s included, for that ship only.
//! It can drill a hidden vein it knows of and set a rig on it, which lays the vein bare for all.
//!
//! The authority keeps it. A network client is sent the finds of its own ships only.

use bevy::prelude::*;

use crate::asteroid::Asteroid;
use crate::substance::{HiddenVein, RockContents, SubstanceDeposit};
use crate::{SimSet, is_authoritative};

/// A rock with substances that a prospector scanned.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Find {
    pub rock: Entity,
    pub deposit: SubstanceDeposit,
}

/// The rocks a ship's prospectors scanned, one after the other's and drone after drone's, so
/// none is scanned twice.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq)]
#[reflect(Component)]
pub struct Survey {
    /// In the order they were found.
    pub finds: Vec<Find>,
    /// Those without substances, and those no drone could get to. Clients don't know them.
    barren: Vec<Entity>,
}

impl Survey {
    /// The deposit found in `rock`.
    pub fn deposit_in(&self, rock: Entity) -> Option<&SubstanceDeposit> {
        self.finds
            .iter()
            .find(|find| find.rock == rock)
            .map(|find| &find.deposit)
    }

    pub(crate) fn covers(&self, rock: Entity) -> bool {
        self.barren.contains(&rock) || self.deposit_in(rock).is_some()
    }

    /// Notes what a scan of `rock` found.
    pub(crate) fn record(&mut self, rock: Entity, deposit: Option<&SubstanceDeposit>) {
        if self.covers(rock) {
            return;
        }
        match deposit {
            Some(&deposit) => self.finds.push(Find { rock, deposit }),
            None => self.barren.push(rock),
        }
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.register_type::<Survey>().add_systems(
        FixedUpdate,
        follow_finds
            .in_set(SimSet::Gameplay)
            .run_if(is_authoritative),
    );
}

/// Finds go with their rocks: gone when one breaks up, poorer when it is shot at.
///
/// Bevy keeps removals for two frames only, and at a high frame rate the next tick comes later.
/// This sees them all because rocks only break up in [`SimSet::Destruction`], earlier in the
/// same tick.
fn follow_finds(
    rocks: Query<RockContents, With<Asteroid>>,
    changed: Query<(), Or<(Changed<SubstanceDeposit>, Changed<HiddenVein>)>>,
    mut broken: RemovedComponents<Asteroid>,
    mut surveys: Query<&mut Survey>,
) {
    let any_broken = broken.read().count() > 0;
    if !any_broken && changed.is_empty() {
        return;
    }
    for mut survey in &mut surveys {
        let mut current = survey.clone();
        current.barren.retain(|&rock| rocks.contains(rock));
        current.finds.retain_mut(|find| {
            let Ok(contents) = rocks.get(find.rock) else {
                return false;
            };
            if let Some(&deposit) = contents.deposit() {
                find.deposit = deposit;
            }
            true
        });
        survey.set_if_neq(current);
    }
}
