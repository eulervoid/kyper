//! What a ship's prospectors ([`crate::probe`]) found out (`docs/PLAN.md` §3.4, §6.2): the
//! rocks with substances among those they scanned, [`HiddenVein`]s included, and those with gas
//! ([`crate::gas`]), which a ship also finds by clamping on; for that ship only.
//! It can drill a hidden vein it knows of and set a rig on it, which lays the vein bare for all.
//!
//! The authority keeps it. A network client is sent the finds of its own ships only.

use bevy::prelude::*;
use serde::{Deserialize, Serialize};

use crate::asteroid::Asteroid;
use crate::gas::GasPocket;
use crate::substance::{HiddenVein, RockContents, SubstanceDeposit};
use crate::{SimSet, is_authoritative};

/// A rock with something in it that a ship knows of.
#[derive(Reflect, Debug, Clone, Copy, PartialEq)]
pub struct Find {
    pub rock: Entity,
    pub finding: Finding,
}

/// What a ship found in a rock.
#[derive(Reflect, Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum Finding {
    /// Substances, which may show for all to see.
    Substances(SubstanceDeposit),
    /// Ethrine, which never shows.
    Gas(GasPocket),
}

/// The rocks a ship's prospectors scanned, one after the other's and drone after drone's, so
/// none is scanned twice.
#[derive(Component, Reflect, Debug, Default, Clone, PartialEq)]
#[reflect(Component)]
pub struct Survey {
    /// In the order they were found.
    pub finds: Vec<Find>,
    /// Those with nothing in them, and those no drone could get to. Clients don't know them.
    barren: Vec<Entity>,
}

impl Survey {
    /// What was found in `rock`.
    pub fn finding_in(&self, rock: Entity) -> Option<&Finding> {
        self.finds
            .iter()
            .find(|find| find.rock == rock)
            .map(|find| &find.finding)
    }

    /// The deposit found in `rock`.
    pub fn deposit_in(&self, rock: Entity) -> Option<&SubstanceDeposit> {
        match self.finding_in(rock)? {
            Finding::Substances(deposit) => Some(deposit),
            Finding::Gas(_) => None,
        }
    }

    pub(crate) fn covers(&self, rock: Entity) -> bool {
        self.barren.contains(&rock) || self.finding_in(rock).is_some()
    }

    /// Notes what was found in `rock`, if anything. A rock that counted as barren because no drone
    /// could get to it can still turn out to hold something.
    pub(crate) fn record(&mut self, rock: Entity, finding: Option<Finding>) {
        match finding {
            Some(finding) if self.finding_in(rock).is_none() => {
                self.barren.retain(|&barren| barren != rock);
                self.finds.push(Find { rock, finding });
            }
            None if !self.covers(rock) => self.barren.push(rock),
            Some(_) | None => {}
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

/// Finds go with their rocks: gone when one breaks up or its gas is out, poorer when it is shot at.
///
/// Bevy keeps removals for two frames only, and at a high frame rate the next tick comes later.
/// This sees them all because rocks only break up and vent in [`SimSet::Destruction`], earlier in the
/// same tick.
fn follow_finds(
    rocks: Query<RockContents, With<Asteroid>>,
    changed: Query<(), Or<(Changed<SubstanceDeposit>, Changed<HiddenVein>)>>,
    mut broken: RemovedComponents<Asteroid>,
    mut vented: RemovedComponents<GasPocket>,
    mut surveys: Query<&mut Survey>,
) {
    let any_broken = broken.read().count() > 0;
    let any_vented = vented.read().count() > 0;
    if !any_broken && !any_vented && changed.is_empty() {
        return;
    }
    for mut survey in &mut surveys {
        let mut current = survey.clone();
        current.barren.retain(|&rock| rocks.contains(rock));
        current.finds.retain_mut(|find| {
            let Ok(contents) = rocks.get(find.rock) else {
                return false;
            };
            match contents.finding() {
                Some(finding) => {
                    find.finding = finding;
                    true
                }
                None => {
                    current.barren.push(find.rock);
                    false
                }
            }
        });
        survey.set_if_neq(current);
    }
}
