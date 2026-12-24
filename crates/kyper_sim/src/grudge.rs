//! Grudges (`docs/PLAN.md` §6.6): which ship did harm to which, for the sentries ships set up
//! ([`crate::sentry`]), which fire at no other ship without one.
//!
//! A ship earns one from another by harming it or one of its machines, by tearing a machine off
//! its rock, packing it up or taking substances out of it, and by taking a canister of its with the
//! beam ([`Custody`](crate::canister::Custody)). A machine's collectors count as the machine.
//! It lasts [`SentryConfig::grudge_ticks`] from the last time. Ships that run into each other
//! have only the one that closed in to blame, so ramming a neighbour doesn't turn one's
//! sentries on it. Peaceful AI pilots go by them too, as far as they see the offender at it
//! (`ai/foes.rs`). Only the authority keeps them; what everyone may know is [`HostileTo`].

use bevy::prelude::*;

use crate::beam::TractorBeam;
use crate::canister::{Canister, CanisterTransfer, canister_transfer};
use crate::canister_mount::CanisterMounts;
use crate::health::{ClosedIn, Damage, DamageKind};
use crate::input::{CarriedCanister, ShipInput};
use crate::machine::{Machine, MachineState, Packing};
use crate::match_loop::MatchState;
use crate::sentry::{HostileTo, Sentry, SentryConfig};
use crate::ship::Ship;
use crate::tug::{Tug, TugKind};
use crate::{SimSet, SimTick, is_authoritative};

#[derive(Debug, Clone, PartialEq)]
struct Grudge {
    holder: Name,
    against: Name,
    /// When `against` last did it harm.
    last_tick: u64,
}

/// The grudges ships hold, by `Name` like the owners of machines, oldest first.
#[derive(Resource, Debug, Default)]
pub(crate) struct Grudges(Vec<Grudge>);

impl Grudges {
    /// `against` did `holder` harm at `tick`.
    fn hold(&mut self, holder: &Name, against: &Name, tick: SimTick) {
        if holder == against {
            return;
        }
        let known = self
            .0
            .iter_mut()
            .find(|grudge| grudge.holder == *holder && grudge.against == *against);
        match known {
            Some(grudge) => grudge.last_tick = tick.0,
            None => self.0.push(Grudge {
                holder: holder.clone(),
                against: against.clone(),
                last_tick: tick.0,
            }),
        }
    }

    /// Whether `against` did `holder` harm at `tick` or later.
    pub(crate) fn was_harmed_since(&self, holder: &Name, against: &Name, tick: u64) -> bool {
        self.0.iter().any(|grudge| {
            grudge.holder == *holder && grudge.against == *against && grudge.last_tick >= tick
        })
    }
}

pub(crate) fn plugin(app: &mut App) {
    app.init_resource::<Grudges>()
        .add_systems(
            FixedUpdate,
            (hold_grudges, turn_sentries_hostile)
                .chain()
                .in_set(SimSet::Destruction)
                // While what was destroyed still says whose it was.
                .before(crate::machine::warn_owners)
                .run_if(is_authoritative),
        )
        // Ticks restart with every match.
        .add_systems(
            OnExit(MatchState::Running),
            |mut grudges: ResMut<Grudges>| grudges.0.clear(),
        );
}

#[allow(clippy::too_many_arguments)]
fn hold_grudges(
    tick: Res<SimTick>,
    config: Res<SentryConfig>,
    mut grudges: ResMut<Grudges>,
    mut damage: MessageReader<Damage>,
    ships: Query<(&Name, &TractorBeam, &Packing, &ShipInput, &CanisterMounts), With<Ship>>,
    machines: Query<&Machine>,
    tugs: Query<&Tug>,
    canisters: Query<&Canister>,
) {
    grudges
        .0
        .retain(|grudge| tick.0 < grudge.last_tick + u64::from(config.grudge_ticks));
    for hit in damage.read() {
        let is_to_blame = match hit.kind {
            DamageKind::Force
            | DamageKind::Ion { .. }
            | DamageKind::Collision {
                closed_in: ClosedIn::Source,
            } => true,
            DamageKind::Collision {
                closed_in: ClosedIn::Target,
            } => false,
        };
        let Some((offender, ..)) = hit
            .source
            .filter(|_| is_to_blame)
            .and_then(|source| ships.get(source).ok())
        else {
            continue;
        };
        // A ship's collector drone counts as the ship.
        let target = tugs
            .get(hit.target)
            .ok()
            .filter(|tug| tug.is_collector_of(tug.home))
            .map_or(hit.target, |tug| tug.home);
        let harmed = ships.get(target).map(|(name, ..)| name).ok().or_else(|| {
            let machine = match tugs.get(hit.target).map(|tug| (tug.kind, tug.home)) {
                Ok((TugKind::MachineCollector { .. }, home)) => home,
                Ok((TugKind::Scavenger | TugKind::ShipCollector { .. }, _)) | Err(_) => hit.target,
            };
            machines.get(machine).ok()?.owner.ship()
        });
        if let Some(harmed) = harmed {
            grudges.hold(harmed, offender, *tick);
        }
    }
    for (offender, beam, packing, input, mounts) in &ships {
        let packed = match *packing {
            Packing::Working { machine, .. } => machines.get(machine).ok(),
            Packing::Idle => None,
        };
        let held = beam.target();
        let torn_off = held
            .and_then(|target| machines.get(target).ok())
            .filter(|machine| match machine.state {
                MachineState::OnRock { strain_ticks, .. } => strain_ticks > 0,
                MachineState::Floating | MachineState::Loose => false,
            });
        // By hand, out of a synthesizer's store.
        let emptied = match canister_transfer(input, beam, mounts) {
            Some((CarriedCanister::Towed(target), CanisterTransfer::Empty, _)) => {
                machines.get(target).ok()
            }
            Some(_) | None => None,
        };
        // Later this tick it becomes nobody's (`mooring::let_canisters_go`).
        let taken = held
            .and_then(|target| canisters.get(target).ok())
            .and_then(|canister| canister.custody.owner());
        let owners = packed
            .into_iter()
            .chain(torn_off)
            .chain(emptied)
            .filter_map(|machine| machine.owner.ship())
            .chain(taken);
        for owner in owners {
            grudges.hold(owner, offender, *tick);
        }
    }
}

/// Each ship's sentries are hostile to those it holds a grudge against.
fn turn_sentries_hostile(
    grudges: Res<Grudges>,
    mut sentries: Query<(&Machine, &mut HostileTo), With<Sentry>>,
) {
    for (machine, mut hostile_to) in &mut sentries {
        let Some(owner) = machine.owner.ship() else {
            continue;
        };
        let against = grudges
            .0
            .iter()
            .filter(|grudge| grudge.holder == *owner)
            .map(|grudge| grudge.against.clone())
            .collect();
        hostile_to.set_if_neq(HostileTo(against));
    }
}
